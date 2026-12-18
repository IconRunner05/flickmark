use flickmark_core::{Fix, IgnoreRefusal, IgnoredWords, Misspelling};
use gpui::{App, IntoElement, ParentElement, Pixels, Point, Window, anchored, deferred};

use crate::menu::{MenuFocus, MenuRow, RowState};
use crate::theme::Theme;

/// The most suggestions the menu offers for one word.
const MOST_SUGGESTIONS: usize = 5;

/// What picking a row of the spelling menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpellPick {
    /// The word becomes this text.
    Replace(String),
    /// The word is taken out.
    Delete,
    /// The word joins the ignored words.
    Ignore,
}

/// One row: its name, and what it does, or `None` for a row shown dimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    name: String,
    pick: Option<SpellPick>,
}

/// The rows for a word flagged with `fix`, whose text is `word`: up to five `suggestions` when
/// the checker has spellings to offer, then Ignore when the word could join `ignored`.
pub(crate) fn choices(
    fix: &Fix,
    word: &str,
    suggestions: &[String],
    ignored: &IgnoredWords,
) -> Vec<Choice> {
    let offered = |name: &str| Choice {
        name: name.to_owned(),
        pick: Some(SpellPick::Replace(name.to_owned())),
    };
    let mut choices: Vec<_> = match fix {
        Fix::Suggest if suggestions.is_empty() => vec![Choice {
            name: "No suggestions".to_owned(),
            pick: None,
        }],
        Fix::Suggest => suggestions
            .iter()
            .take(MOST_SUGGESTIONS)
            .map(|suggestion| offered(suggestion))
            .collect(),
        Fix::Replace(with) => vec![offered(with)],
        Fix::Delete => vec![Choice {
            name: "Delete repeated word".to_owned(),
            pick: Some(SpellPick::Delete),
        }],
    };
    match ignored.with(word) {
        Ok(_) | Err(IgnoreRefusal::Full) => choices.push(Choice {
            name: "Ignore".to_owned(),
            pick: Some(SpellPick::Ignore),
        }),
        Err(IgnoreRefusal::NotAWord) => {}
    }
    choices
}

/// The menu on a misspelled word in the open text box, open at `at` in the window.
pub(crate) struct SpellMenu {
    pub word: Misspelling,
    /// The revision of the text the word was found in: a pick on any other is dropped.
    pub revision: u64,
    choices: Vec<Choice>,
    at: Point<Pixels>,
    focus: MenuFocus,
}

impl SpellMenu {
    /// The menu of `choices` on `word`, found in the text at `revision`, with the keyboard on
    /// its first row that can be picked.
    pub(crate) fn open(
        word: Misspelling,
        revision: u64,
        choices: Vec<Choice>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let focus = MenuFocus::open(&rows(&choices), window, cx);
        Self {
            word,
            revision,
            choices,
            at,
            focus,
        }
    }

    /// The menu over everything else. `on_pick` gets what the picked row does, or `None` when
    /// Esc or a press outside the menu closes it.
    pub(crate) fn element(
        &self,
        theme: Theme,
        on_pick: impl Fn(Option<SpellPick>, &mut Window, &mut App) + Clone + 'static,
    ) -> impl IntoElement {
        let picks: Vec<_> = self
            .choices
            .iter()
            .map(|choice| choice.pick.clone())
            .collect();
        let menu = self.focus.element(
            "spell-menu",
            "Spelling",
            &rows(&self.choices),
            theme,
            move |picked: Option<usize>, window: &mut Window, cx: &mut App| {
                on_pick(picked.and_then(|index| picks[index].clone()), window, cx);
            },
        );
        deferred(anchored().position(self.at).snap_to_window().child(menu))
    }
}

fn rows(choices: &[Choice]) -> Vec<MenuRow> {
    choices
        .iter()
        .map(|choice| MenuRow {
            icon: None,
            name: choice.name.clone().into(),
            keys: "",
            state: match choice.pick {
                Some(_) => RowState::Enabled,
                None => RowState::Dimmed,
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(choices: &[Choice]) -> Vec<&str> {
        choices.iter().map(|choice| choice.name.as_str()).collect()
    }

    #[test]
    fn a_word_to_correct_offers_at_most_five_suggestions_then_ignore() {
        let suggestions: Vec<String> = ["the", "tea", "ten", "tee", "toe", "tech"]
            .map(String::from)
            .into();
        let rows = choices(&Fix::Suggest, "teh", &suggestions, &IgnoredWords::default());
        assert_eq!(names(&rows), ["the", "tea", "ten", "tee", "toe", "Ignore"]);
        assert_eq!(rows[0].pick, Some(SpellPick::Replace("the".into())));
        assert_eq!(rows[5].pick, Some(SpellPick::Ignore));
    }

    #[test]
    fn with_no_suggestions_the_menu_says_so_on_a_row_that_cannot_be_picked() {
        let rows = choices(&Fix::Suggest, "xqzt", &[], &IgnoredWords::default());
        assert_eq!(names(&rows), ["No suggestions", "Ignore"]);
        assert_eq!(rows[0].pick, None);
    }

    #[test]
    fn a_replacement_or_a_repeated_word_has_its_one_fix() {
        let ignored = IgnoredWords::default();
        let rows = choices(&Fix::Replace("color".into()), "colour", &[], &ignored);
        assert_eq!(rows[0].pick, Some(SpellPick::Replace("color".into())));
        let rows = choices(&Fix::Delete, "the", &[], &ignored);
        assert_eq!(names(&rows), ["Delete repeated word", "Ignore"]);
        assert_eq!(rows[0].pick, Some(SpellPick::Delete));
    }

    #[test]
    fn ignore_is_offered_on_a_full_list_but_never_for_what_is_not_a_word() {
        let full = ('a'..='z')
            .flat_map(|first| ('a'..='z').map(move |second| format!("{first}{second}x")))
            .take(128)
            .fold(IgnoredWords::default(), |list, word| {
                list.with(&word).unwrap()
            });
        assert_eq!(full.with("other"), Err(IgnoreRefusal::Full));
        let rows = choices(&Fix::Suggest, "other", &[], &full);
        assert_eq!(names(&rows), ["No suggestions", "Ignore"]);
        let rows = choices(&Fix::Suggest, "abc123", &[], &IgnoredWords::default());
        assert_eq!(names(&rows), ["No suggestions"]);
    }
}
