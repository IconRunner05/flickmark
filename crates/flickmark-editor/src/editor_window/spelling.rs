use std::rc::Rc;

use flickmark_core::{Fix, IgnoreRefusal, Misspelling};
use gpui::{Context, Pixels, Point, Window};

use super::{EditorView, edit_refusal};
use crate::reply::request;
use crate::spell_menu::{SpellMenu, SpellPick, choices};
use crate::spelling::Spelling;

const IGNORED_WORDS_FULL: &str = "The list of ignored words is full. To ignore more words, use \
    Clear ignored words in Settings.";

impl EditorView {
    /// Sends the open box's text to the spell checker if it changed since it was last sent, and
    /// takes the answer when it comes. A newer request, or the box closing, drops the one
    /// before.
    pub(super) fn check_spelling(&mut self, cx: &mut Context<Self>) {
        let Some(text_box) = &mut self.text_box else {
            self.spell_check = None;
            return;
        };
        let Some(check) = cx
            .try_global::<Spelling>()
            .map(|spelling| Rc::clone(&spelling.check))
        else {
            return;
        };
        let Some((revision, text)) = text_box.spelling_request() else {
            return;
        };
        let (reply, answer) = request();
        check(&text, reply);
        self.spell_check = Some(cx.spawn(async move |view, cx| {
            // A request dropped unanswered has no answer: the checker stopped or a newer request
            // replaced it.
            let Some(found) = answer.await else {
                return;
            };
            // A closed editor has no box to show the answer in.
            let _ = view.update(cx, |view, cx| {
                let ignored = cx.global::<Spelling>().ignored.clone();
                if let Some(text_box) = &mut view.text_box {
                    text_box.checked(revision, found, &ignored);
                    cx.notify();
                }
            });
        }));
    }

    /// Opens the spelling menu on `word` in the open box at `at` in the window: at once for a
    /// word with one fix, and once the spell checker's suggestions come for one to correct.
    pub(super) fn open_spell_menu(
        &mut self,
        word: Misspelling,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(text_box), Some(spelling)) = (&self.text_box, cx.try_global::<Spelling>()) else {
            return;
        };
        let revision = text_box.edit().revision();
        let (text, _) = text_box.edit().text_for_range(word.range());
        match word.fix() {
            Fix::Suggest => {
                let suggest = Rc::clone(&spelling.suggest);
                let (reply, answer) = request();
                suggest(&text, reply);
                self.suggesting = Some(cx.spawn_in(window, async move |view, cx| {
                    // A request dropped unanswered has no suggestions to show.
                    let Some(suggestions) = answer.await else {
                        return;
                    };
                    // A closed editor has no box to open the menu on.
                    let _ = view.update_in(cx, |view, window, cx| {
                        view.show_spell_menu(word, revision, &text, &suggestions, at, window, cx);
                    });
                }));
            }
            Fix::Replace(_) | Fix::Delete => {
                self.show_spell_menu(word, revision, &text, &[], at, window, cx);
            }
        }
    }

    /// Opens the spelling menu under the misspelled word at or touching the caret, if there is
    /// one.
    pub(super) fn open_spell_menu_at_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(text_box), Some(fit)) = (&self.text_box, self.box_drawn.get()) else {
            return;
        };
        let Some(word) = text_box.misspelling_at_caret() else {
            return;
        };
        let at = text_box
            .bounds_for(&word.range(), &fit, window)
            .bottom_left();
        self.open_spell_menu(word, at, window, cx);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the word with its text and suggestions, where it opens, and the window"
    )]
    fn show_spell_menu(
        &mut self,
        word: Misspelling,
        revision: u64,
        text: &str,
        suggestions: &[String],
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_revision() != Some(revision) {
            return;
        }
        let ignored = &cx.global::<Spelling>().ignored;
        let choices = choices(word.fix(), text, suggestions, ignored);
        self.spell_menu = Some(SpellMenu::open(word, revision, choices, at, window, cx));
        cx.notify();
    }

    /// Closes the spelling menu, doing what `picked` does to its word if the text has not
    /// changed since the menu opened.
    pub(super) fn close_spell_menu(
        &mut self,
        picked: Option<SpellPick>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((menu, pick)) = self.spell_menu.take().zip(picked)
            && self.open_revision() == Some(menu.revision)
            && let Some(text_box) = &mut self.text_box
        {
            let corrected = match pick {
                SpellPick::Replace(with) => text_box.correct(&menu.word, &with, window),
                SpellPick::Delete => text_box.correct(&menu.word, "", window),
                SpellPick::Ignore => {
                    let (text, _) = text_box.edit().text_for_range(menu.word.range());
                    self.ignore_word(&text, cx);
                    Ok(())
                }
            };
            if let Err(error) = corrected {
                self.notice = Some(edit_refusal(&error, false).into());
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Adds `word` to the ignored words, for the app to keep, and stops underlining it.
    fn ignore_word(&mut self, word: &str, cx: &mut Context<Self>) {
        let spelling = cx.global::<Spelling>();
        match spelling.ignored.with(word) {
            Ok(ignored) => {
                let on_ignored = Rc::clone(&spelling.on_ignored);
                cx.global_mut::<Spelling>().ignored = ignored.clone();
                if let Some(text_box) = &mut self.text_box {
                    text_box.ignore(&ignored);
                }
                on_ignored(&ignored, cx);
            }
            Err(IgnoreRefusal::Full) => self.notice = Some(IGNORED_WORDS_FULL.into()),
            Err(IgnoreRefusal::NotAWord) => {
                unreachable!("the menu offers Ignore only for a word the list could hold")
            }
        }
    }

    fn open_revision(&self) -> Option<u64> {
        self.text_box
            .as_ref()
            .map(|text_box| text_box.edit().revision())
    }
}
