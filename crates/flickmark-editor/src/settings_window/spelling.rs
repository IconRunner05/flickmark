use flickmark_core::{IgnoredWords, Settings};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};

use super::SettingsView;
use super::controls::{button, setting_row, shown_value};
use crate::spelling::Spelling;
use crate::theme::Theme;

pub(super) const CLEAR_IGNORED_WORDS: &str = "Clear ignored words";

impl SettingsView {
    /// Empties the ignored words through the app, and gives open editors the list the app kept.
    pub(super) fn clear_ignored_words(&mut self, cx: &mut App) {
        self.edit(|settings| settings.ignored_words = IgnoredWords::default());
        if cx.has_global::<Spelling>() {
            cx.global_mut::<Spelling>().ignored = (self.current)().ignored_words;
        }
    }

    /// How many words the user chose to ignore when spell checking, and a button that clears
    /// them, dimmed and out of reach while there are none.
    pub(super) fn ignored_words_row(
        settings: &Settings,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = settings.ignored_words.len();
        let clear = button(
            CLEAR_IGNORED_WORDS,
            CLEAR_IGNORED_WORDS,
            "Clear",
            false,
            theme,
        );
        let clear = if count == 0 {
            clear.tab_stop(false).text_color(theme.dimmed)
        } else {
            clear.on_click(cx.listener(|view, _, _, cx| {
                view.clear_ignored_words(cx);
                cx.notify();
            }))
        };
        setting_row("Ignored words", theme)
            .child(shown_value(word_count(count), theme))
            .child(clear)
            .into_any_element()
    }
}

/// The number of ignored words as shown beside the button that clears them.
pub(super) fn word_count(count: usize) -> String {
    match count {
        0 => "None".to_owned(),
        1 => "1 word".to_owned(),
        _ => format!("{count} words"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    pub(super) fn the_ignored_words_are_counted_in_words_and_none_when_there_are_none() {
        assert_eq!(word_count(0), "None");
        assert_eq!(word_count(1), "1 word");
        assert_eq!(word_count(128), "128 words");
    }
}
