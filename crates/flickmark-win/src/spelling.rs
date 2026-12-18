use windows::Win32::Foundation::S_FALSE;
use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::core::{HSTRING, PWSTR};

use crate::Error;
use crate::text::user_locale;

/// The longest word, in UTF-16 units, the speller takes back from Windows. Our limit: the
/// same number as the one the spelling API's documentation names and its headers leave
/// undefined.
const LONGEST_WORD: usize = 128;

const MOST_SUGGESTIONS: usize = 5;

/// Windows' spell checker for the user's default language, usable only on the COM apartment
/// thread that made it.
pub struct Speller {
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
            // SAFETY: Next returned S_OK, so it filled the entry with a NUL-terminated string the
            // caller owns, read once here and then freed with the allocator COM used.
            let units = unsafe {
                let units = text.as_wide().to_vec();
                CoTaskMemFree(Some(text.0.cast()));
                units
            };
            suggestions.extend(suggestion(&units, &asked));
        }
        Ok(suggestions)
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
}
