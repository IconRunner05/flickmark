//! Changing "Show captures at" in Settings resizes the capture in an editor already open. The
//! capture comes from a monitor at twice the scale of the runner's, so its size on screen and
//! its actual pixels differ. Run as for `accessibility`: GPUI owns the window's thread, and the
//! checks run on a second thread that ends the process with the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use flickmark_core::{Applied, Monitor, Policy, Rect, Settings};
use flickmark_win::accessibility::{Element, expand_in_own_windows, select_in_own_windows};
use flickmark_win::capture::{RECT, monitor_of};
use on_screen::{PATIENCE, finish, grey, open_editor_from, poll};

const TEST: &str = "changing_show_captures_at_resizes_the_capture_in_an_open_editor";
const SHOW_CAPTURES_AT: &str = "Show captures at: Their size on screen";
const ACTUAL_PIXELS: &str = "Actual pixels";
const MORE: &str = "More";

fn main() {
    let (first_frame, drawn) = mpsc::channel();
    thread::spawn(move || {
        let verdict = drawn
            .recv_timeout(PATIENCE)
            .map_err(|error| format!("the editor drew no first frame: {error}"))
            .and_then(|_: Instant| check());
        finish(TEST, verdict)
    });
    let ran = flickmark_editor::run(move |cx| {
        let settings = Rc::new(RefCell::new(Settings::default()));
        let reading = Rc::clone(&settings);
        flickmark_editor::follow_capture_display_size(cx, move || {
            reading.borrow().capture_display_size
        });
        // 1000 x 700 from a 200% monitor is 500 x 350 on screen, which a runner's desktop
        // shows whole at 100%; at its actual pixels the same window fits it below 100%.
        let primary = monitor_of(RECT {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        })
        .unwrap_or_else(|error| {
            finish(
                TEST,
                Err(format!("the primary monitor could not be read: {error}")),
            )
        });
        let monitor = Monitor {
            work_area: Rect {
                left: 0,
                top: 0,
                right: 1024,
                bottom: 768,
            },
            scale: 2.0,
            display: primary.display,
        };
        let opened = open_editor_from(cx, grey(1000, 700), Some(monitor), move |at| {
            first_frame
                .send(at)
                .expect("the check thread waits for the first frame");
        });
        if let Err(error) = opened {
            finish(TEST, Err(format!("the editor did not open: {error}")));
        }
        let (reading, applying) = (Rc::clone(&settings), settings);
        let shown = flickmark_editor::open_settings(
            cx,
            move || reading.borrow().clone(),
            Policy::default(),
            move |changed| {
                *applying.borrow_mut() = changed;
                Applied {
                    saved: Ok(()),
                    taken: Vec::new(),
                }
            },
            false,
            |_| Ok(()),
            |_| {},
        );
        if let Err(error) = shown {
            finish(
                TEST,
                Err(format!("the settings window did not open: {error}")),
            );
        }
    });
    println!("GPUI stopped before the checks finished: {ran:?}");
    std::process::exit(1);
}

fn check() -> Result<(), String> {
    // Fitted at 100%, the editor shows no zoom controls.
    let before = poll(|controls| {
        let named = |name: &str| controls.iter().any(|control| control.name == name);
        if named(SHOW_CAPTURES_AT) && named(MORE) {
            Ok(zoom(controls))
        } else {
            Err(format!(
                "no {SHOW_CAPTURES_AT} dropdown and editor {MORE} button"
            ))
        }
    })?;
    if let Some(percent) = before {
        return Err(format!(
            "at its size on screen the capture opened at {percent}%, not fitted at 100%"
        ));
    }
    match expand_in_own_windows(SHOW_CAPTURES_AT, true) {
        Ok(true) => {}
        Ok(false) => return Err(format!("no dropdown named {SHOW_CAPTURES_AT}")),
        Err(error) => return Err(format!("{SHOW_CAPTURES_AT} refused to open: {error}")),
    }
    poll(|_| match select_in_own_windows(ACTUAL_PIXELS) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{SHOW_CAPTURES_AT} offered no {ACTUAL_PIXELS}")),
        Err(error) => Err(format!("{ACTUAL_PIXELS} refused the pick: {error}")),
    })?;
    poll(|controls| match zoom(controls) {
        Some(after) if after < 100 => Ok(()),
        Some(after) => Err(format!(
            "after {ACTUAL_PIXELS} the open editor showed {after}%"
        )),
        None => Err(format!(
            "after {ACTUAL_PIXELS} the open editor still showed the capture fitted at 100%"
        )),
    })
}

/// The zoom percentage the editor's zoom level button names, while its zoom controls show.
fn zoom(controls: &[Element]) -> Option<u32> {
    controls.iter().find_map(|control| {
        control
            .name
            .strip_prefix("Zoom ")?
            .strip_suffix('%')?
            .parse()
            .ok()
    })
}
