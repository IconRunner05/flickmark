use flickmark_core::{Command, Drag, PointF, ShapeEntry, ShapeId, Tool};
use gpui::{App, Entity, Window, point, px};

use super::EditorView;
use crate::canvas::Pointer;
use crate::placement::Placement;

/// For the bench: draws the editor in `window` at `placement`, where a pan or zoom would
/// leave it, or fitted for `None`.
pub(crate) fn show_at(window: &Window, cx: &mut App, placement: Option<Placement>) {
    bench_view(window).update(cx, |view, cx| {
        view.placement = placement;
        cx.notify();
    });
}

/// For the bench: the redaction tool dragged in `window` as the pointer drives it, pressed at
/// `from` the first time and moved to `to`, in image pixels, with the image at `placement`.
pub(crate) fn drag_redaction(
    window: &mut Window,
    cx: &mut App,
    from: PointF,
    to: PointF,
    placement: Placement,
) {
    let position = point(px(0.0), px(0.0));
    bench_view(window).update(cx, |view, cx| {
        if view.drag.is_none() {
            view.tool = Tool::Redact;
            let press = Pointer::Press {
                at: from,
                reach: 0.0,
                position,
                placement,
                double_click: false,
                ctrl: false,
            };
            view.pointer(press, window, cx);
        }
    });
    extend_drag(window, cx, to);
}

/// For the bench: drops the drag under way and the shape `previous`, adds `shape` on top of
/// the document and starts the drag `grip` makes of it. Returns the added shape's id.
pub(crate) fn start_shape_drag(
    window: &mut Window,
    cx: &mut App,
    previous: Option<ShapeId>,
    shape: Command,
    grip: impl FnOnce(ShapeEntry) -> Drag,
) -> ShapeId {
    bench_view(window).update(cx, |view, cx| {
        view.drag = None;
        if let Some(id) = previous {
            view.apply(Command::Remove(id));
        }
        view.apply(shape);
        let entry = view
            .document
            .shapes()
            .last()
            .expect("the shape was just added")
            .clone();
        let id = entry.id;
        view.drag = Some(grip(entry));
        cx.notify();
        id
    })
}

/// For the bench: the pointer of the drag under way moved to `to`, in image pixels.
pub(crate) fn extend_drag(window: &mut Window, cx: &mut App, to: PointF) {
    bench_view(window).update(cx, |view, cx| {
        let pointer = Pointer::Move {
            at: to,
            shift: false,
            position: point(px(0.0), px(0.0)),
        };
        view.pointer(pointer, window, cx);
    });
}

fn bench_view(window: &Window) -> Entity<EditorView> {
    window
        .root::<EditorView>()
        .flatten()
        .expect("the bench draws only in a window open_with opened on an editor")
}
