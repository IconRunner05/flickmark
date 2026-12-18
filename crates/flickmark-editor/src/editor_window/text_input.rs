use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use flickmark_core::{TextEdit, TextEditError};
use gpui::{
    App, Bounds, FocusHandle, InputHandler, Pixels, Point, UTF16Selection, WeakEntity, Window,
};

use super::{EditorView, edit_refusal, update_while_open};
use crate::canvas::PaintOver;
use crate::placement::Fit;
use crate::text_box::TextBox;
use crate::theme::Theme;

/// Draws the box's caret and selection over the canvas.
pub(super) fn paint_text_box(
    text_box: TextBox,
    theme: Theme,
    drawn: Rc<Cell<Option<Fit>>>,
) -> PaintOver {
    Box::new(move |fit, window, _| {
        drawn.set(Some(*fit));
        text_box.paint(fit, theme, window);
    })
}

/// Draws `over`, and hands the window's text input to the editor's text box on every frame,
/// whether a box is open or not and whatever in the window holds focus. Windows delivers a
/// typed character to the handler of the last frame drawn, so one typed after the press that
/// opens a box, and moves focus to the canvas, reaches the box before it is first drawn. The
/// box takes text only while the canvas, `focus`, holds focus when the character arrives.
pub(super) fn take_text_input(
    over: Option<PaintOver>,
    view: WeakEntity<EditorView>,
    focus: FocusHandle,
) -> PaintOver {
    Box::new(move |fit, window, cx| {
        if let Some(over) = over {
            over(fit, window, cx);
        }
        if let Some(focused) = window.focused(cx) {
            window.handle_input(
                &focused,
                BoxInput {
                    view,
                    focus,
                    fit: *fit,
                },
                cx,
            );
        }
    })
}

/// The open text box as GPUI's text input and input method see it, in UTF-16 offsets.
struct BoxInput {
    view: WeakEntity<EditorView>,
    focus: FocusHandle,
    fit: Fit,
}

impl BoxInput {
    fn read<R>(&self, cx: &App, read: impl FnOnce(&TextBox) -> R) -> Option<R> {
        self.view.upgrade()?.read(cx).text_box.as_ref().map(read)
    }

    fn change(
        &self,
        window: &Window,
        cx: &mut App,
        change: impl FnOnce(&mut TextEdit) -> Result<(), TextEditError>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        update_while_open(&self.view, cx, |view, cx| {
            if let Some(text_box) = &mut view.text_box {
                if let Err(error) = text_box.edit_measured(window, change) {
                    view.notice = Some(edit_refusal(&error, false).into());
                }
                cx.notify();
            }
        });
    }
}

impl InputHandler for BoxInput {
    /// Only an open box on the focused canvas takes text, so the input method stays off
    /// elsewhere.
    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.focus.is_focused(window) && self.read(cx, |_| ()).is_some()
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        self.read(cx, TextBox::selected)
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.read(cx, |text_box| text_box.edit().marked()).flatten()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        let (text, range) = self.read(cx, |text_box| text_box.edit().text_for_range(range))?;
        *adjusted = Some(range);
        Some(text)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.change(window, cx, |edit| edit.replace(range, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.change(window, cx, |edit| {
            edit.replace_and_mark(range, text, selected)
        });
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.change(window, cx, |edit| {
            edit.unmark();
            Ok(())
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.read(cx, |text_box| {
            text_box.bounds_for(&range, &self.fit, window)
        })
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        self.read(cx, |text_box| {
            text_box.offset_at_screen(point, &self.fit, window)
        })
    }
}
