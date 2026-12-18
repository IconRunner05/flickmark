use std::ops::Range;

use flickmark_core::{Fix, Misspelling};
use windows::Win32::Foundation::S_FALSE;
use windows::Win32::Globalization::{
    CORRECTIVE_ACTION, CORRECTIVE_ACTION_DELETE, CORRECTIVE_ACTION_GET_SUGGESTIONS,
    CORRECTIVE_ACTION_NONE, CORRECTIVE_ACTION_REPLACE, ISpellChecker, ISpellCheckerFactory,
    SpellCheckerFactory,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::core::{HSTRING, PWSTR};

use crate::Error;
use crate::text::user_locale;

mod worker;

pub use worker::{Answer, SpellingThread};

/// The longest word, in UTF-16 units, the speller takes back from Windows. Our limit: the
/// same number as the one the spelling API's documentation names and its headers leave
/// undefined.
const LONGEST_WORD: usize = 128;

const MOST_SUGGESTIONS: usize = 5;

/// Windows' spell checker for the user's default language, usable only on the COM apartment
/// thread that made it.
pub(crate) struct Speller {
    checker: ISpellChecker,
}

impl Speller {
    /// The spell checker for the user's default language, or None when Windows has no
    /// dictionary for it. Call it on a thread whose COM apartment is initialised.
    ///
    /// # Errors
    ///
    /// [`Error::Spelling`] if the language cannot be read or Windows will not make the checker.
    pub fn for_user_language() -> Result<Option<Self>, Error> {
        Self::for_language(&user_locale().map_err(Error::Spelling)?)
    }

    fn for_language(language: &HSTRING) -> Result<Option<Self>, Error> {
        // SAFETY: SpellCheckerFactory is the system class for ISpellCheckerFactory.
        let factory: ISpellCheckerFactory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(Error::Spelling)?;
        // SAFETY: calls on a live factory; `language` outlives them.
        let supported = unsafe { factory.IsSupported(language) }.map_err(Error::Spelling)?;
        if !supported.as_bool() {
            return Ok(None);
        }
        // SAFETY: as above.
        let checker = unsafe { factory.CreateSpellChecker(language) }.map_err(Error::Spelling)?;
        Ok(Some(Self { checker }))
    }

    /// The words Windows flags in `text`, with what it offers for each.
    ///
    /// # Errors
    ///
    /// [`Error::Spelling`] if the checker fails, as it may when its provider runs in another
    /// process.
    pub fn check(&self, text: &str) -> Result<Checked, Error> {
        let mut checked = Checked {
            misspelled: Vec::new(),
            refused: 0,
        };
        if text.is_empty() {
            return Ok(checked);
        }
        // SAFETY: a call on a live checker; the text outlives it.
        let errors =
            unsafe { self.checker.Check(&HSTRING::from(text)) }.map_err(Error::Spelling)?;
        loop {
            let mut error = None;
            // SAFETY: a call on a live enumerator into a writable local.
            let next = unsafe { errors.Next(&raw mut error) };
            next.ok().map_err(Error::Spelling)?;
            let Some(error) = error.filter(|_| next != S_FALSE) else {
                return Ok(checked);
            };
            // SAFETY: reads of a live spelling error.
            let (start, length, action) =
                unsafe { (error.StartIndex(), error.Length(), error.CorrectiveAction()) };
            let start = start.map_err(Error::Spelling)? as usize;
            let range = start..start + length.map_err(Error::Spelling)? as usize;
            let replacement = || {
                // SAFETY: Replacement gives a string the caller owns.
                unsafe { error.Replacement().map(|text| taken(text)) }.map_err(Error::Spelling)
            };
            let fix = offered(action.map_err(Error::Spelling)?, replacement)?;
            match fix.and_then(|fix| misspelling(text, range, fix)) {
                Some(misspelled) => checked.misspelled.push(misspelled),
                None => checked.refused += 1,
            }
        }
    }

    /// Up to five spellings Windows suggests for `word`, best first, none of them `word`
    /// itself. An empty word gets none.
    ///
    /// # Errors
    ///
    /// [`Error::Spelling`] if the checker fails, as it may when its provider runs in another
    /// process.
    pub fn suggest(&self, word: &str) -> Result<Vec<String>, Error> {
        let asked = HSTRING::from(word);
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        // SAFETY: a call on a live checker; `asked` outlives it.
        let found = unsafe { self.checker.Suggest(&asked) }.map_err(Error::Spelling)?;
        let mut suggestions = Vec::new();
        while suggestions.len() < MOST_SUGGESTIONS {
            let mut next = [PWSTR::null()];
            // SAFETY: a call on a live enumerator, into a one-entry array it may fill.
            let fetched = unsafe { found.Next(&mut next, None) };
            fetched.ok().map_err(Error::Spelling)?;
            if fetched == S_FALSE {
                break;
            }
            let [text] = next;
            // SAFETY: Next returned S_OK, so it filled the entry with a string the caller owns.
            let units = unsafe { taken(text) };
            suggestions.extend(suggestion(&units, &asked));
        }
        Ok(suggestions)
    }
}

/// The words of one check: those Windows flagged and could be shown, and how many more it
/// flagged that cannot be.
#[derive(Debug)]
pub struct Checked {
    pub misspelled: Vec<Misspelling>,
    /// Flagged words dropped because the checker's answer for them was unusable: a range that is
    /// empty, past the end of the text or inside a character, a replacement that is not valid
    /// UTF-16 or longer than the speller takes, or an action that offers nothing or that Windows
    /// does not document.
    pub refused: usize,
}

/// What the checker's `action` offers for a flagged word, reading its `replacement` only when
/// the action is one; None when it offers nothing usable.
fn offered(
    action: CORRECTIVE_ACTION,
    replacement: impl FnOnce() -> Result<Vec<u16>, Error>,
) -> Result<Option<Fix>, Error> {
    Ok(match action {
        CORRECTIVE_ACTION_GET_SUGGESTIONS => Some(Fix::Suggest),
        CORRECTIVE_ACTION_DELETE => Some(Fix::Delete),
        CORRECTIVE_ACTION_REPLACE => String::from_utf16(&replacement()?).ok().map(Fix::Replace),
        CORRECTIVE_ACTION_NONE | CORRECTIVE_ACTION(_) => None,
    })
}

/// The word at `range` of `text` with `fix`, unless the range is not a whole word of the text
/// or the fix replaces it with a word longer than the speller takes.
fn misspelling(text: &str, range: Range<usize>, fix: Fix) -> Option<Misspelling> {
    if let Fix::Replace(word) = &fix
        && word.encode_utf16().count() > LONGEST_WORD
    {
        return None;
    }
    Misspelling::new(text, range, fix)
}

/// The NUL-terminated string at `text`, which the caller owns, freed once read.
///
/// # Safety
///
/// `text` is a live string COM allocated and handed to the caller, used nowhere after.
unsafe fn taken(text: PWSTR) -> Vec<u16> {
    // SAFETY: by this function's contract.
    unsafe {
        let units = text.as_wide().to_vec();
        CoTaskMemFree(Some(text.0.cast()));
        units
    }
}

/// The checker's suggestion `units` for the word `asked`, unless it is that word or longer than
/// the speller takes.
fn suggestion(units: &[u16], asked: &[u16]) -> Option<String> {
    (units.len() <= LONGEST_WORD && units != asked).then(|| String::from_utf16_lossy(units))
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::h;

    use super::*;

    /// Runs `test` with the en-US speller on a thread of its own in a single-threaded COM
    /// apartment, as GPUI's UI thread is, or prints why it cannot.
    fn with_english(test: impl FnOnce(&Speller) + Send + 'static) {
        std::thread::spawn(|| {
            // SAFETY: balanced below, after the speller is dropped.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
                .ok()
                .unwrap();
            match Speller::for_language(h!("en-US")).unwrap() {
                Some(speller) => test(&speller),
                None => println!("skipped: Windows has no en-US dictionary here"),
            }
            // SAFETY: balances the CoInitializeEx above.
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_misspelling_gets_the_likely_word_among_at_most_five_suggestions() {
        with_english(|speller| {
            let suggestions = speller.suggest("ther").unwrap();
            assert!(
                suggestions.iter().any(|word| word == "there"),
                "{suggestions:?}"
            );
            assert!(suggestions.len() <= 5, "{suggestions:?}");
        });
    }

    #[test]
    fn the_word_itself_is_never_suggested_back() {
        let word: Vec<u16> = "house".encode_utf16().collect();
        assert_eq!(suggestion(&word, &word), None);
    }

    #[test]
    fn an_empty_word_gets_no_suggestions() {
        with_english(|speller| assert_eq!(speller.suggest("").unwrap(), Vec::<String>::new()));
    }

    #[test]
    fn a_suggestion_longer_than_the_speller_takes_is_dropped() {
        let word: Vec<u16> = "teh".encode_utf16().collect();
        let longest = vec![u16::from(b'a'); LONGEST_WORD];
        assert_eq!(
            suggestion(&longest, &word).map(|text| text.len()),
            Some(LONGEST_WORD)
        );
        assert_eq!(
            suggestion(&[longest, vec![u16::from(b'a')]].concat(), &word),
            None
        );
    }

    #[test]
    fn a_check_flags_only_the_misspelled_word() {
        with_english(|speller| {
            let checked = speller.check("teh quick").unwrap();
            let ranges: Vec<_> = checked.misspelled.iter().map(Misspelling::range).collect();
            assert_eq!(ranges, vec![(0..3)]);
            assert_eq!(checked.refused, 0);
        });
    }

    #[test]
    fn a_repeated_word_is_offered_for_deletion() {
        with_english(|speller| {
            let checked = speller.check("over the the hill").unwrap();
            let fixes: Vec<_> = checked
                .misspelled
                .iter()
                .map(|word| (word.range(), word.fix().clone()))
                .collect();
            assert_eq!(fixes, [(9..12, Fix::Delete)]);
        });
    }

    #[test]
    fn an_empty_text_has_nothing_to_flag() {
        with_english(|speller| {
            let checked = speller.check("").unwrap();
            assert_eq!(checked.misspelled, Vec::new());
            assert_eq!(checked.refused, 0);
        });
    }

    #[test]
    fn a_replacement_longer_than_the_speller_takes_is_refused() {
        let text = "teh";
        let replace = |length| Fix::Replace("a".repeat(length));
        assert!(misspelling(text, 0..3, replace(LONGEST_WORD)).is_some());
        assert!(misspelling(text, 0..3, replace(LONGEST_WORD + 1)).is_none());
    }

    #[test]
    fn a_replacement_that_is_not_utf16_text_is_refused() {
        let lone_surrogate = || Ok(vec![0xD83D]);
        assert_eq!(
            offered(CORRECTIVE_ACTION_REPLACE, lone_surrogate).unwrap(),
            None
        );
        let the = || Ok("the".encode_utf16().collect());
        assert_eq!(
            offered(CORRECTIVE_ACTION_REPLACE, the).unwrap(),
            Some(Fix::Replace("the".to_owned()))
        );
    }

    #[test]
    fn an_action_that_offers_nothing_or_is_undocumented_is_refused() {
        let unread = || panic!("only a replacement is read");
        assert_eq!(offered(CORRECTIVE_ACTION_NONE, unread).unwrap(), None);
        assert_eq!(offered(CORRECTIVE_ACTION(7), unread).unwrap(), None);
    }
}
