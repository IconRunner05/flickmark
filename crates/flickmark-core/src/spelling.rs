use std::ops::Range;

use crate::text_edit::snap;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
