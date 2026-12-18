use std::ops::Range;

use crate::IgnoredWords;
use crate::text_edit::{TextEdit, snap};

/// A word the spell checker flagged in a text box's text, and what it offers to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Misspelling {
    range: Range<usize>,
    fix: Fix,
}

/// What the spell checker offers for a flagged word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Ask the checker for suggested spellings when the user opens the menu.
    Suggest,
    /// The one word the checker would put in its place.
    Replace(String),
    /// Remove the word: it repeats the word before it.
    Delete,
}

impl Misspelling {
    /// The word at `range` of `text`, in UTF-16 code units as `TextEdit` counts offsets; `None`
    /// unless the range is non-empty, lies within the text and starts and ends on whole
    /// characters.
    #[must_use]
    pub fn new(text: &str, range: Range<usize>, fix: Fix) -> Option<Self> {
        let on_character = |offset| snap(text, offset) == offset;
        (range.start < range.end && on_character(range.start) && on_character(range.end))
            .then_some(Self { range, fix })
    }

    /// The flagged word's place in the checked text, in UTF-16 code units.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    #[must_use]
    pub fn fix(&self) -> &Fix {
        &self.fix
    }
}

/// What the spell checker last found in a text box, and the revision of its text last asked
/// about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flagged {
    asked: Option<u64>,
    answered: Option<u64>,
    found: Vec<Misspelling>,
}

impl Flagged {
    /// The revision of `edit`'s text to send to the checker: `None` while a composition is marked
    /// or when that revision was already sent. A revision returned is recorded as sent.
    pub fn ask(&mut self, edit: &TextEdit) -> Option<u64> {
        let revision = edit.revision();
        if edit.marked().is_some() || self.asked == Some(revision) {
            return None;
        }
        self.asked = Some(revision);
        Some(revision)
    }

    /// Takes what the checker `found` in the text at `revision`, less the words `ignored` holds,
    /// unless `edit`'s text has changed since.
    pub fn answer(
        &mut self,
        revision: u64,
        found: Vec<Misspelling>,
        edit: &TextEdit,
        ignored: &IgnoredWords,
    ) {
        if revision != edit.revision() {
            return;
        }
        self.found = found;
        self.answered = Some(revision);
        self.ignore(ignored, edit);
    }

    /// Leaves out at once every flagged word `ignored` now holds.
    pub fn ignore(&mut self, ignored: &IgnoredWords, edit: &TextEdit) {
        self.found
            .retain(|flagged| !ignored.contains(&edit.text_for_range(flagged.range()).0));
    }

    /// The ranges to underline, from the last answer even if the text has changed since and a
    /// newer answer is awaited, less any that overlap the composition.
    #[must_use]
    pub fn underlined(&self, edit: &TextEdit) -> Vec<Range<usize>> {
        self.found
            .iter()
            .map(Misspelling::range)
            .filter(|range| !overlaps_composition(range, edit))
            .collect()
    }

    /// The flagged word at `offset`, or touching it at either end, if the last answer is for the
    /// text as it is now: a fix is only offered on ranges that still fit the text.
    #[must_use]
    pub fn at(&self, offset: usize, edit: &TextEdit) -> Option<&Misspelling> {
        if self.answered != Some(edit.revision()) {
            return None;
        }
        self.found
            .iter()
            .find(|flagged| flagged.range.contains(&offset) || flagged.range.end == offset)
    }
}

fn overlaps_composition(range: &Range<usize>, edit: &TextEdit) -> bool {
    edit.marked()
        .is_some_and(|marked| range.start < marked.end && marked.start < range.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CaretMove;

    #[test]
    fn a_flagged_range_must_be_a_whole_word_inside_the_text() {
        let text = "a \u{1F600}teh";
        let flagged = |range| Misspelling::new(text, range, Fix::Suggest).map(|m| m.range());
        assert_eq!(flagged(4..7), Some(4..7));
        assert_eq!(flagged(2..7), Some(2..7));
        assert_eq!(flagged(4..8), None, "past the end");
        assert_eq!(flagged(3..7), None, "starts inside a surrogate pair");
        assert_eq!(flagged(0..3), None, "ends inside a surrogate pair");
        assert_eq!(flagged(Range { start: 7, end: 4 }), None, "reversed");
        assert_eq!(flagged(4..4), None, "empty");
    }

    /// Ranges from `(start, end)` pairs.
    fn spans(pairs: &[(usize, usize)]) -> Vec<Range<usize>> {
        pairs.iter().map(|&(start, end)| start..end).collect()
    }

    fn found(edit: &TextEdit, words: &[(usize, usize)]) -> Vec<Misspelling> {
        spans(words)
            .into_iter()
            .map(|range| Misspelling::new(edit.text(), range, Fix::Suggest).unwrap())
            .collect()
    }

    #[test]
    fn each_change_to_the_text_is_asked_about_once_and_never_mid_composition() {
        let mut flagged = Flagged::default();
        let mut edit = TextEdit::new("teh".into());
        assert_eq!(flagged.ask(&edit), Some(edit.revision()));
        assert_eq!(flagged.ask(&edit), None);
        edit.move_caret(CaretMove::Left, false);
        assert_eq!(flagged.ask(&edit), None, "a caret move");
        edit.delete_backward();
        assert_eq!(flagged.ask(&edit), Some(edit.revision()), "Backspace");
        edit.select_all();
        edit.cut();
        assert_eq!(flagged.ask(&edit), Some(edit.revision()), "Cut");
        edit.replace_and_mark(None, "ni", None).unwrap();
        assert_eq!(flagged.ask(&edit), None, "composing");
        edit.unmark();
        assert_eq!(flagged.ask(&edit), Some(edit.revision()), "committed");
    }

    #[test]
    fn an_answer_for_text_that_has_since_changed_is_dropped_and_a_fix_waits_for_a_new_one() {
        let mut flagged = Flagged::default();
        let mut edit = TextEdit::new("teh cat".into());
        let asked = flagged.ask(&edit).unwrap();
        let first = found(&edit, &[(0, 3)]);
        flagged.answer(asked, first, &edit, &IgnoredWords::default());
        assert_eq!(flagged.at(1, &edit).map(Misspelling::range), Some(0..3));

        edit.replace(None, "z").unwrap();
        let asked = flagged.ask(&edit).unwrap();
        assert_eq!(
            flagged.underlined(&edit),
            spans(&[(0, 3)]),
            "kept on screen meanwhile"
        );
        assert_eq!(flagged.at(1, &edit), None, "no fix on shifted ranges");
        edit.replace(None, "z").unwrap();
        flagged.answer(
            asked,
            found(&edit, &[(4, 9)]),
            &edit,
            &IgnoredWords::default(),
        );
        assert_eq!(
            flagged.underlined(&edit),
            spans(&[(0, 3)]),
            "stale answer dropped"
        );
    }

    #[test]
    fn ignored_words_and_the_composition_are_never_underlined() {
        let ignored = IgnoredWords::default().with("teh").unwrap();
        let mut flagged = Flagged::default();
        let mut edit = TextEdit::new("TEH wrod xyzzy".into());
        let asked = flagged.ask(&edit).unwrap();
        let words = found(&edit, &[(0, 3), (4, 8), (9, 14)]);
        flagged.answer(asked, words, &edit, &ignored);
        assert_eq!(flagged.underlined(&edit), spans(&[(4, 8), (9, 14)]));
        flagged.ignore(&ignored.with("Wrod").unwrap(), &edit);
        assert_eq!(flagged.underlined(&edit), spans(&[(9, 14)]));
        edit.move_to(14, false);
        edit.replace_and_mark(None, "x", None).unwrap();
        edit.move_to(12, false);
        edit.replace_and_mark(Some(12..14), "zz", None).unwrap();
        assert_eq!(flagged.underlined(&edit), Vec::<Range<usize>>::new());
    }

    #[test]
    fn a_flagged_word_after_an_emoji_and_an_accent_is_found_at_its_utf16_place() {
        let mut flagged = Flagged::default();
        let edit = TextEdit::new("caf\u{E9} \u{1F600} teh".into());
        let asked = flagged.ask(&edit).unwrap();
        flagged.answer(
            asked,
            found(&edit, &[(8, 11)]),
            &edit,
            &IgnoredWords::default(),
        );
        let word = flagged.at(11, &edit).expect("touching its end");
        assert_eq!(edit.text_for_range(word.range()).0, "teh");
        assert_eq!(flagged.at(8, &edit).map(Misspelling::range), Some(8..11));
        assert_eq!(flagged.at(7, &edit), None);
    }
}
