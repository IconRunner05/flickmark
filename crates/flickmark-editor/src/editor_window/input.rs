use flickmark_core::{
    Activity, BoxPress, Command, CopiedShape, Drag, History, KeyAction, Modifiers, Output, PointF,
    Press, Start, TextKey, Tool, action_for_key, shape_at, text_reopened_at,
};
use gpui::{App, Context, KeyDownEvent, ModifiersChangedEvent, Pixels, Point, Window, point};

use super::{EditorView, Pan, edit_refusal};
use crate::canvas::Pointer;
use crate::settings_window::settings_opener;
use crate::shape_menu::ShapeMenu;
use crate::text::line_width;

impl EditorView {
    pub(super) fn pointer(
        &mut self,
        pointer: Pointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pointer {
            Pointer::Press { at, .. } if self.sampling.is_some() => self.sample(at, window, cx),
            Pointer::Press {
                position,
                placement,
                ..
            } if self.space_held => {
                self.pan = Some(Pan {
                    from: position,
                    placement,
                });
            }
            Pointer::Press {
                at,
                reach,
                double_click,
                ctrl,
                ..
            } => self.press(at, reach, double_click, ctrl, window, cx),
            Pointer::Move { position, .. } if self.pan.is_some() => {
                self.placement = self
                    .pan
                    .map(|pan| pan.placement.panned(position - pan.from));
            }
            Pointer::Move { at, shift, .. } => {
                if let Some(text_box) = &mut self.text_box {
                    text_box.drag_to(at, window);
                    cx.notify();
                    return;
                }
                let Some(drag) = &mut self.drag else {
                    return;
                };
                drag.extend(at);
                self.shift = shift;
            }
            Pointer::Hover { at, shift } => {
                let Some((_, pointer)) = &mut self.line_draft else {
                    return;
                };
                *pointer = at;
                self.shift = shift;
            }
            Pointer::Release { .. } if self.pan.is_some() => self.pan = None,
            Pointer::Release { shift, reach } => {
                if let Some(text_box) = &mut self.text_box {
                    text_box.edit_mut().release();
                    return;
                }
                let Some(drag) = self.drag.take() else {
                    return;
                };
                if let Some(draft) = drag.line_draft_on_release(reach) {
                    self.selected = None;
                    let pointer = draft.start();
                    self.line_draft = Some((draft, pointer));
                } else if let Some(command) = drag.command(shift, |line| line_width(line, window)) {
                    let copied = matches!(drag, Drag::Copy { .. });
                    self.apply(command);
                    if copied {
                        self.select_topmost();
                    }
                } else if let Some(origin) = drag.typed_on_release(self.tool) {
                    self.selected = None;
                    self.open_text_box(origin);
                }
            }
            Pointer::Zoom {
                factor,
                around,
                placement,
            } => {
                let zoomed = placement.zoomed(factor, around);
                #[expect(
                    clippy::float_cmp,
                    reason = "at a zoom limit the clamp gives back that limit, the same f32"
                )]
                let unchanged = zoomed.scale == placement.scale;
                if unchanged {
                    return;
                }
                self.placement = Some(zoomed);
            }
            Pointer::Scroll { by, placement } => {
                let viewport = self.viewport(window);
                let scrolled = placement.scrolled(by, viewport.room, viewport.area);
                if scrolled == placement {
                    return;
                }
                self.placement = Some(scrolled);
            }
            Pointer::Menu {
                at,
                reach,
                position,
            } => self.right_click(at, reach, position, window, cx),
        }
        cx.notify();
    }

    /// A right-click at `at` in image pixels, `position` in the window: the spelling menu on a
    /// misspelled word in the open box, or else the shape menu on the shape there while nothing
    /// is being made.
    fn right_click(
        &mut self,
        at: PointF,
        reach: f32,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if let Some(word) = self
            .text_box
            .as_ref()
            .and_then(|text_box| text_box.misspelling_at(at, reach, window))
        {
            self.open_spell_menu(word, position, window, cx);
        }
        let idle = self.text_box.is_none() && self.drag.is_none() && self.line_draft.is_none();
        if let Some(id) = shape_at(&self.document, at, reach).filter(|_| idle) {
            self.selected = Some(id);
            self.menu = Some(ShapeMenu::open(id, position, &self.document, window, cx));
        }
    }

    /// A press on the screenshot, past the colour sampler and Space's pan.
    fn press(
        &mut self,
        at: PointF,
        reach: f32,
        double_click: bool,
        ctrl: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.notice = None;
        // Enter after a press on the canvas is the canvas's, not a toolbar button's.
        window.focus(&self.focus, cx);
        if double_click
            && self
                .cropping
                .is_some_and(|cropping| cropping.applied_by_double_click(&self.document, at))
        {
            self.drag = None;
            self.act(KeyAction::ApplyCrop, window, cx);
            return;
        }
        if let Some((draft, pointer)) = &mut self.line_draft {
            // A double-click's first press already placed its point.
            if double_click {
                self.finish_line();
            } else {
                draft.add_point(at, self.shift);
                *pointer = at;
            }
            cx.notify();
            return;
        }
        if let Some(text_box) = &mut self.text_box {
            match text_box.press(at, reach, window) {
                BoxPress::PlaceCaret | BoxPress::Ignore => {
                    cx.notify();
                    return;
                }
                BoxPress::Commit => self.close_text_box(window),
            }
        }
        if double_click && let Some(origin) = text_reopened_at(&self.document, at, reach) {
            self.selected = None;
            self.drag = None;
            self.open_text_box(origin);
            cx.notify();
            return;
        }
        let look = self.looks.look(self.tool);
        let copy = ctrl
            .then(|| Drag::copy_press(&self.document, self.tool, at, reach))
            .flatten();
        let Press { selected, start } = copy.unwrap_or_else(|| {
            Drag::press(&self.document, self.tool, look, self.selected, at, reach)
        });
        self.selected = selected;
        self.drag = None;
        match start {
            Some(Start::Drag(drag)) => self.drag = Some(drag),
            Some(Start::Type(origin)) => self.open_text_box(origin),
            None => {}
        }
    }

    /// The press after the picker's "From image" sets the colour under it, and does
    /// nothing else.
    fn sample(&mut self, at: PointF, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(value) = self.sampling.take()
            && let Some(color) = self.document.base().color_at(at)
        {
            self.set_from_strip(value.property(color), window, cx);
        }
        cx.notify();
    }

    pub(super) fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_some() || self.line_draft.is_some() {
            self.shift = event.modifiers.shift;
            cx.notify();
        }
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gpui = event.keystroke.modifiers;
        let modifiers = Modifiers {
            ctrl: gpui.control,
            alt: gpui.alt,
            shift: gpui.shift,
            win: gpui.platform,
        };
        let activity = match (&self.save_as, &self.text_box, &self.drag) {
            (Some(_), _, _) => Activity::SavingAs,
            (None, Some(text_box), _) => text_box.edit().activity(),
            (None, None, Some(_)) => Activity::Dragging,
            (None, None, None) if self.line_draft.is_some() => Activity::DrawingLine,
            (None, None, None) if self.cropping.is_some() => Activity::Cropping,
            (None, None, None) => Activity::Idle,
        };
        let Some(action) = action_for_key(&event.keystroke.key, modifiers, activity) else {
            return;
        };
        // Enter on a focused button presses that button when the key comes up.
        if action == KeyAction::ApplyCrop && !self.focus.is_focused(window) {
            return;
        }
        self.act(action, window, cx);
    }

    /// Does what a key asks, or a toolbar button that takes the same action.
    /// Does what `action` asks, and asks for a frame unless it leaves everything as it is.
    pub(super) fn act(&mut self, action: KeyAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaves_all_as_is(action, cx) {
            return;
        }
        match action {
            KeyAction::Undo => self.undo_or_redo(History::undo),
            KeyAction::Redo => self.undo_or_redo(History::redo),
            KeyAction::RemoveSelected => {
                if let Some(id) = self.selected.take() {
                    self.apply(Command::Remove(id));
                }
            }
            KeyAction::BackToSelect if self.sampling.is_some() => self.sampling = None,
            KeyAction::BackToSelect => {
                self.selected = None;
                self.pick_tool(Tool::Select, window, cx);
            }
            KeyAction::Restack(to) => {
                if let Some(id) = self.selected {
                    self.apply(Command::Restack { id, to });
                }
            }
            KeyAction::PickTool(tool) => self.pick_tool(tool, window, cx),
            KeyAction::FitView => self.placement = None,
            KeyAction::ActualSize => {
                let viewport = self.viewport(window);
                let centre = point(viewport.room.width / 2.0, viewport.room.height / 2.0);
                // Actual size that is also the fit is the fitted view, panel and all.
                self.placement = (!viewport.fit_is_actual_size()).then(|| {
                    viewport
                        .placement
                        .actual_size(centre, viewport.actual_scale)
                });
            }
            KeyAction::OpenSettings => {
                if let Some(open) = settings_opener(cx) {
                    cx.defer(move |cx| open(cx));
                }
            }
            KeyAction::HoldToPan => self.space_held = true,
            KeyAction::FocusNext => window.focus_next(cx),
            KeyAction::FocusPrevious => window.focus_prev(cx),
            KeyAction::Deliver(output) => self.deliver(output),
            KeyAction::Copy => match self.selected.and_then(|id| self.document.shape(id)) {
                Some(entry) => {
                    self.copied = Some(CopiedShape::of(entry));
                    self.notice = Some("Copied the shape. Ctrl+V pastes it.".into());
                }
                None => self.deliver(Output::Copy),
            },
            KeyAction::Paste => {
                if let Some(copied) = &mut self.copied {
                    let command = copied.paste();
                    self.apply(command);
                    self.select_topmost();
                }
            }
            KeyAction::SaveAs => self.save_as(window, cx),
            KeyAction::CloseWindow => window.remove_window(),
            KeyAction::ApplyCrop => {
                if let Some(cropping) = self.cropping {
                    self.pick_tool(cropping.back_to(), window, cx);
                }
            }
            KeyAction::CancelCrop => {
                if let Some(cropping) = self.cropping.take() {
                    self.pick_tool(cropping.back_to(), window, cx);
                }
            }
            KeyAction::FinishLine => self.finish_line(),
            KeyAction::RemoveLinePoint => {
                if let Some((draft, _)) = &mut self.line_draft
                    && !draft.remove_point()
                {
                    self.line_draft = None;
                }
            }
            KeyAction::Text(TextKey::Commit) => self.close_text_box(window),
            KeyAction::Text(TextKey::Menu) => self.open_spell_menu_at_caret(window, cx),
            KeyAction::Text(key) => {
                if let Some(text_box) = &mut self.text_box
                    && let Err(error) = text_box.key(key, window, cx)
                {
                    self.notice = Some(edit_refusal(&error, key == TextKey::Paste).into());
                }
            }
        }
        cx.notify();
    }

    /// Whether `action` has nothing to act on now, so doing it would change nothing on screen.
    fn leaves_all_as_is(&self, action: KeyAction, cx: &App) -> bool {
        match action {
            KeyAction::Undo => self.history.to_undo().is_none(),
            KeyAction::Redo => self.history.to_redo().is_none(),
            KeyAction::RemoveSelected | KeyAction::Restack(_) => self.selected.is_none(),
            KeyAction::Paste => self.copied.is_none(),
            KeyAction::FitView => self.placement.is_none(),
            KeyAction::PickTool(tool) => self.picking_changes_nothing(tool, cx),
            KeyAction::BackToSelect => {
                self.sampling.is_none()
                    && self.selected.is_none()
                    && self.picking_changes_nothing(Tool::Select, cx)
            }
            KeyAction::ActualSize
            | KeyAction::ApplyCrop
            | KeyAction::CancelCrop
            | KeyAction::RemoveLinePoint
            | KeyAction::OpenSettings
            | KeyAction::HoldToPan
            | KeyAction::FocusNext
            | KeyAction::FocusPrevious
            | KeyAction::Deliver(_)
            | KeyAction::Copy
            | KeyAction::SaveAs
            | KeyAction::CloseWindow
            | KeyAction::FinishLine
            | KeyAction::Text(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{TestAppContext, px};

    use super::*;
    use crate::editor_window::editor_on;
    use crate::placement::Placement;

    #[gpui::test]
    fn a_scroll_redraws_only_when_it_moves_the_image(cx: &mut TestAppContext) {
        let (view, cx) = editor_on(cx, None);
        let notifies = Rc::new(Cell::new(0));
        let counted = Rc::clone(&notifies);
        let _counting =
            cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));
        let mut scroll_towards_the_bottom = || {
            view.update_in(cx, |view, window, cx| {
                let placement = view.viewport(window).placement;
                let zoomed = Placement {
                    scale: 100.0,
                    ..placement
                };
                let placement = view.placement.unwrap_or(zoomed);
                view.pointer(
                    Pointer::Scroll {
                        by: point(px(0.0), px(-1.0e6)),
                        placement,
                    },
                    window,
                    cx,
                );
            });
            cx.run_until_parked();
        };
        scroll_towards_the_bottom();
        assert_eq!(notifies.get(), 1, "a scroll that moves the image redraws");
        scroll_towards_the_bottom();
        assert_eq!(
            notifies.get(),
            1,
            "a scroll at the edge leaves the frame as it was"
        );
    }

    #[gpui::test]
    fn a_zoom_redraws_only_when_it_changes_the_scale(cx: &mut TestAppContext) {
        let (view, cx) = editor_on(cx, None);
        let notifies = Rc::new(Cell::new(0));
        let counted = Rc::clone(&notifies);
        let _counting =
            cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));
        let mut zoom_in = || {
            view.update_in(cx, |view, window, cx| {
                let placement = view.viewport(window).placement;
                view.pointer(
                    Pointer::Zoom {
                        factor: 1.0e6,
                        around: point(px(17.3), px(9.1)),
                        placement,
                    },
                    window,
                    cx,
                );
            });
            cx.run_until_parked();
        };
        zoom_in();
        assert_eq!(notifies.get(), 1, "a zoom that changes the scale redraws");
        zoom_in();
        assert_eq!(
            notifies.get(),
            1,
            "a zoom at the limit leaves the frame as it was"
        );
    }

    /// How many frames an editor fresh on a plain capture asks for while `then` is typed,
    /// after `first`.
    fn frames_for(cx: &mut TestAppContext, first: &str, then: &str) -> usize {
        let (view, cx) = editor_on(cx, None);
        if !first.is_empty() {
            cx.simulate_keystrokes(first);
        }
        cx.run_until_parked();
        let frames = Rc::new(Cell::new(0));
        let counted = Rc::clone(&frames);
        let _counting =
            cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));
        cx.simulate_keystrokes(then);
        cx.run_until_parked();
        frames.get()
    }

    #[gpui::test]
    fn undo_and_redo_with_nothing_to_replay_leave_the_frame_alone(cx: &mut TestAppContext) {
        assert_eq!(
            frames_for(cx, "", "ctrl-z ctrl-y"),
            0,
            "nothing to undo or redo"
        );
    }

    #[gpui::test]
    fn delete_and_restack_with_nothing_selected_leave_the_frame_alone(cx: &mut TestAppContext) {
        assert_eq!(frames_for(cx, "", "delete ctrl-]"), 0, "nothing selected");
    }

    #[gpui::test]
    fn paste_with_nothing_copied_leaves_the_frame_alone(cx: &mut TestAppContext) {
        assert_eq!(frames_for(cx, "", "ctrl-v"), 0, "nothing copied");
    }

    #[gpui::test]
    fn fitting_an_image_already_fitted_leaves_the_frame_alone(cx: &mut TestAppContext) {
        assert_eq!(frames_for(cx, "", "ctrl-0"), 0, "already fitted");
    }

    #[gpui::test]
    fn picking_the_tool_in_use_leaves_the_frame_alone(cx: &mut TestAppContext) {
        assert_eq!(frames_for(cx, "", "v escape"), 0, "Select, already picked");
        assert_eq!(frames_for(cx, "r", "r"), 0, "Rectangle, already picked");
        assert_eq!(
            frames_for(cx, "", "r"),
            2,
            "a new tool redraws, and refits its strip"
        );
    }

    #[gpui::test]
    fn picking_the_tool_in_use_redraws_when_another_window_changed_its_button(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = editor_on(cx, None);
        cx.simulate_keystrokes("r");
        cx.update(|_, cx| crate::tools::show_tool(Tool::Ellipse, cx));
        cx.run_until_parked();
        let frames = Rc::new(Cell::new(0));
        let counted = Rc::clone(&frames);
        let _counting =
            cx.update(|_, cx| cx.observe(&view, move |_, _| counted.set(counted.get() + 1)));
        cx.simulate_keystrokes("r");
        cx.run_until_parked();
        assert_eq!(frames.get(), 1, "the Shapes button shows Rectangle again");
        assert_eq!(cx.update(|_, cx| crate::tools::shown_tools(cx)), {
            let mut shown = flickmark_core::ShownTools::default();
            shown.pick(Tool::Rectangle);
            shown
        });
    }
}
