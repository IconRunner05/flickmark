//! An editor opens at the size of its content, centred, on the monitor it opens on: its image card
//! is the capture's own size there, which it shows whole at 100%. `FLICKMARK_EDITOR_ON` picks the
//! monitor: unset, the primary; `x,y`, the one holding that desktop point; `none`, no monitor
//! known, as when the app cannot read the capture's. On a desktop of two scales, a window that
//! starts on one monitor and is placed on the other is rescaled by Windows on the way. Run as for
//! `accessibility`: GPUI owns the window's thread, and the checks run on a second thread that ends
//! the process with the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use std::env;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use flickmark_core::{Monitor, Rect};
use flickmark_win::accessibility::{ControlKind, Element};
use flickmark_win::capture::{RECT, monitor_of};
use on_screen::{PATIENCE, finish, grey, open_editor_from, poll};

const TEST: &str = "an_editor_opens_at_the_size_of_its_content_on_its_monitor";
const EDITOR: &str = "Flickmark editor";
const SCREENSHOT: &str = "Screenshot";
/// Physical pixels a measured edge may differ by: GPUI rounds DIPs to device pixels.
const ROUNDING: i32 = 2;
/// Physical pixels GPUI's window-frame bookkeeping can add: after a hop to a monitor of another
/// scale it sizes windows for the old monitor's frame, and it centres a window as if its frame
/// were split between top and bottom when it is all at the bottom.
const FRAME_SLACK: i32 = 8;

fn main() {
    let (opened_on, sized_by) = match monitors() {
        Ok(monitors) => monitors,
        Err(reason) => finish(TEST, Err(reason)),
    };
    // Four fifths of the monitor's work area each way: shown whole at 100% with room for the
    // editor's frame, and wider than its smallest width, its caption row's, at every scale CI runs.
    let width = (sized_by.work_area.right - sized_by.work_area.left) * 4 / 5;
    let height = (sized_by.work_area.bottom - sized_by.work_area.top) * 4 / 5;
    let image = (width, height);
    // With no monitor known the editor opens sized as at 100%, centred on the primary, and once
    // it resizes to its content there it keeps its top-left corner: GPUI cannot move a window.
    let centred = opened_on.is_some();
    let capture = grey(
        u32::try_from(width).expect("a work area's width is positive"),
        u32::try_from(height).expect("a work area's height is positive"),
    );
    let (first_frame, drawn) = mpsc::channel();
    thread::spawn(move || {
        let verdict = drawn
            .recv_timeout(PATIENCE)
            .map_err(|error| format!("the editor drew no first frame: {error}"))
            .and_then(|_: Instant| check(image, centred));
        finish(TEST, verdict)
    });
    let ran = flickmark_editor::run(move |cx| {
        let opened = open_editor_from(cx, capture, opened_on, move |at| {
            first_frame
                .send(at)
                .expect("the check thread waits for the first frame");
        });
        if let Err(error) = opened {
            finish(TEST, Err(format!("the editor did not open: {error}")));
        }
    });
    println!("GPUI stopped before the checks finished: {ran:?}");
    std::process::exit(1);
}

/// The monitor the editor is told its capture came from, and the one its size is worked out
/// for: the same, or the primary when it is told none.
fn monitors() -> Result<(Option<Monitor>, Monitor), String> {
    let at = |x, y| {
        monitor_of(RECT {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        })
        .map_err(|error| format!("the monitor at {x},{y} could not be read: {error}"))
    };
    match env::var("FLICKMARK_EDITOR_ON").ok().as_deref() {
        None => at(0, 0).map(|primary| (Some(primary), primary)),
        Some("none") => at(0, 0).map(|primary| (None, primary)),
        Some(point) => {
            let (x, y) = point
                .split_once(',')
                .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
                .ok_or_else(|| format!("FLICKMARK_EDITOR_ON is {point}, not none or x,y"))?;
            at(x, y).map(|monitor| (Some(monitor), monitor))
        }
    }
}

fn check(image: (i32, i32), centred: bool) -> Result<(), String> {
    poll(|controls| {
        let editor = named(controls, EDITOR)?;
        let card = named(controls, SCREENSHOT)?;
        let shown = (width(card.bounds), height(card.bounds));
        if (shown.0 - image.0).abs() > FRAME_SLACK || (shown.1 - image.1).abs() > FRAME_SLACK {
            return Err(format!(
                "the image card is {shown:?} for a {image:?} capture shown at 100%, in an \
                 editor of {:?}",
                (width(editor.bounds), height(editor.bounds))
            ));
        }
        if !centred {
            return Ok(());
        }
        let work_area = monitor_of(RECT {
            left: editor.bounds.left,
            top: editor.bounds.top,
            right: editor.bounds.right,
            bottom: editor.bounds.bottom,
        })
        .map_err(|error| format!("the editor's monitor could not be read: {error}"))?
        .work_area;
        let off = (
            centre(editor.bounds.left, editor.bounds.right)
                - centre(work_area.left, work_area.right),
            centre(editor.bounds.top, editor.bounds.bottom)
                - centre(work_area.top, work_area.bottom),
        );
        if off.0.abs() > ROUNDING || off.1.abs() > FRAME_SLACK {
            return Err(format!(
                "the editor at {:?} is {off:?} off the centre of its work area {work_area:?}",
                editor.bounds
            ));
        }
        Ok(())
    })
}

fn named<'a>(controls: &'a [Element], name: &str) -> Result<&'a Element, String> {
    controls
        .iter()
        .find(|control| {
            control.name == name && (name != SCREENSHOT || control.kind == ControlKind::Image)
        })
        .ok_or_else(|| format!("no control named {name}"))
}

fn width(bounds: Rect) -> i32 {
    bounds.right - bounds.left
}

fn height(bounds: Rect) -> i32 {
    bounds.bottom - bounds.top
}

fn centre(from: i32, to: i32) -> i32 {
    i32::midpoint(from, to)
}
