use std::rc::Rc;

use gpui::Context;

use super::EditorView;
use crate::spelling::{Spelling, request};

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
            let Ok(found) = answer.await else {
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
}
