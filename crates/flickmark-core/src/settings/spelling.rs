use toml::value::Array;

use super::{Reader, SettingsProblem};

pub(super) const KEY: &str = "ignored_spellings";

const MAX_WORDS: usize = 128;

/// The longest word kept, in UTF-8 bytes, measured once lower-cased.
const MAX_WORD_BYTES: usize = 64;

/// The most the list takes in the settings file: each word quoted, then a comma and a space.
/// A kept word needs no escaping.
pub(super) const MAX_LIST_BYTES: usize = MAX_WORDS * (MAX_WORD_BYTES + 4);

/// The words spell checking leaves unflagged, lower-cased, each once, in the order they were
/// added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IgnoredWords(Vec<String>);

/// Why a word cannot be added to the ignored words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IgnoreRefusal {
    /// Empty, too long once lower-cased, or holding something other than letters, apostrophes
    /// and hyphens.
    NotAWord,
    /// The list already holds as many words as it can.
    Full,
}

impl IgnoredWords {
    /// How many words the list holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the list holds no words.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `word` is in the list, in any case.
    #[must_use]
    pub fn contains(&self, word: &str) -> bool {
        self.0.contains(&word.to_lowercase())
    }

    /// The list with `word` added, lower-cased, after the words already in it; the same list if
    /// `word` is already in it in any case.
    ///
    /// # Errors
    ///
    /// [`IgnoreRefusal::NotAWord`] for a word the list cannot keep, and [`IgnoreRefusal::Full`]
    /// for a new word once the list is full.
    pub fn with(&self, word: &str) -> Result<Self, IgnoreRefusal> {
        let word = entry(word).ok_or(IgnoreRefusal::NotAWord)?;
        if self.0.contains(&word) {
            return Ok(self.clone());
        }
        if self.0.len() == MAX_WORDS {
            return Err(IgnoreRefusal::Full);
        }
        let mut words = self.0.clone();
        words.push(word);
        Ok(Self(words))
    }
}

/// `word` as the list keeps it: lower-cased, if it is then non-empty, at most
/// [`MAX_WORD_BYTES`], and only letters, apostrophes and hyphens.
fn entry(word: &str) -> Option<String> {
    let word = word.to_lowercase();
    let allowed =
        |character: char| character.is_alphabetic() || matches!(character, '\'' | '\u{2019}' | '-');
    (!word.is_empty() && word.len() <= MAX_WORD_BYTES && word.chars().all(allowed)).then_some(word)
}

/// `words` as the settings file's list.
pub(super) fn array(words: &IgnoredWords) -> Array {
    words.0.iter().map(|word| word.as_str().into()).collect()
}

impl Reader<'_> {
    /// The list of ignored words. A word that is unusable or past the list's limit is left out,
    /// and a value that is not a list leaves the list empty; either is reported once.
    pub(super) fn ignored_words(&mut self) -> IgnoredWords {
        let Some(values) = self.read(KEY, |value| value.as_array().cloned()) else {
            return IgnoredWords::default();
        };
        let mut words = Vec::new();
        let mut refused = false;
        for value in &values {
            match value.as_str().and_then(entry) {
                Some(word) if words.contains(&word) => {}
                Some(word) if words.len() < MAX_WORDS => words.push(word),
                Some(_) | None => refused = true,
            }
        }
        if refused {
            self.problems
                .push(SettingsProblem::InvalidValue { key: KEY.into() });
        }
        IgnoredWords(words)
    }
}

#[cfg(test)]
pub(in crate::settings) mod tests {
    use super::*;
    use crate::Settings;

    /// A full list of the longest words, each using letters toml could escape.
    pub(in crate::settings) fn full() -> IgnoredWords {
        let letters = 'a'..='z';
        IgnoredWords(
            letters
                .clone()
                .flat_map(|first| letters.clone().map(move |second| (first, second)))
                .take(MAX_WORDS)
                .map(|(first, second)| format!("{}\u{DF}{first}{second}", "\u{1D51E}".repeat(15)))
                .collect(),
        )
    }

    fn read(list: &str) -> (IgnoredWords, Vec<SettingsProblem>) {
        let (settings, problems) = Settings::from_toml(format!("{KEY} = {list}\n").as_bytes());
        (settings.ignored_words, problems)
    }

    fn invalid() -> Vec<SettingsProblem> {
        vec![SettingsProblem::InvalidValue { key: KEY.into() }]
    }

    #[test]
    fn ignored_words_are_kept_lower_cased_once_each_and_match_in_any_case() {
        let (words, problems) = read("['Teh', 'teh', 'don\u{2019}t', \"re-do's\", 'Straße']");
        assert_eq!(problems, []);
        assert_eq!(words.0, ["teh", "don\u{2019}t", "re-do's", "straße"]);
        assert!(words.contains("TEH"));
        assert!(!words.contains("the"));
    }

    #[test]
    fn a_word_with_other_characters_or_too_long_once_lower_cased_is_left_out_and_reported() {
        let longest = "\u{E9}".repeat(32);
        let lengthened = "\u{23A}".repeat(32);
        let too_long = "x".repeat(MAX_WORD_BYTES + 1);
        let list =
            format!("['{longest}', '{lengthened}', '{too_long}', 'abc1', 'a b', '', 'ok', 7]");
        let (words, problems) = read(&list);
        assert_eq!(words.0, [longest.as_str(), "ok"]);
        assert_eq!(problems, invalid());
    }

    #[test]
    fn words_past_the_limit_are_left_out_and_reported() {
        let list: Vec<_> = full().0.iter().map(|word| format!("'{word}'")).collect();
        let list = format!("[{}, 'more']", list.join(", "));
        let (words, problems) = read(&list);
        assert_eq!((words, problems), (full(), invalid()));
    }

    #[test]
    fn ignoring_a_word_adds_it_lower_cased_once_and_refuses_a_non_word_or_a_new_word_when_full() {
        assert!(IgnoredWords::default().is_empty());
        let words = IgnoredWords::default().with("Teh").unwrap();
        assert_eq!(words.0, ["teh"]);
        assert_eq!((words.len(), words.is_empty()), (1, false));
        assert_eq!(words.with("TEH"), Ok(words.clone()));
        assert_eq!(
            words.with("don\u{2019}t").unwrap().0,
            ["teh", "don\u{2019}t"]
        );
        assert_eq!(words.with("abc1"), Err(IgnoreRefusal::NotAWord));
        let full = full();
        assert_eq!(full.with("more"), Err(IgnoreRefusal::Full));
        assert_eq!(full.with(&full.0[0].to_ascii_uppercase()), Ok(full.clone()));
    }

    #[test]
    fn a_value_that_is_not_a_list_leaves_no_ignored_words() {
        assert_eq!(read("'teh'"), (IgnoredWords::default(), invalid()));
    }
}
