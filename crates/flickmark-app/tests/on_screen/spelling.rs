//! The editor's spelling as the Windows UI tests work it: a scripted checker stands in for
//! Windows', so each test is deterministic. It flags every "teh" as a word to correct, hears
//! each text it is asked about, and suggests "the" and "ten".

use std::sync::mpsc::{self, Receiver};

use flickmark_core::{Fix, IgnoredWords, Misspelling, Point};
use flickmark_editor::Reply;
use flickmark_win::accessibility::{ControlKind, Element, point_in, type_text};

use super::{PATIENCE, check_editor, grey, pick_tool, poll};

/// What the scripted checker heard: each text it was asked about, and each list of ignored
/// words the editor handed over.
pub struct Heard {
    pub asked: Receiver<String>,
    pub ignored: Receiver<IgnoredWords>,
}

/// Opens an editor that checks spelling with the scripted checker and, once it has drawn,
/// ends the process with `check`'s verdict.
pub fn check_spelling(
    test: &'static str,
    check: impl FnOnce(&Heard) -> Result<(), String> + Send + 'static,
) -> ! {
    let (asked, heard_asked) = mpsc::channel();
    let (kept, heard_ignored) = mpsc::channel();
    let heard = Heard {
        asked: heard_asked,
        ignored: heard_ignored,
    };
    check_editor(
        test,
        grey(400, 300),
        move |cx| {
            flickmark_editor::use_spelling(
                cx,
                move |text: &str, reply: Reply<Vec<Misspelling>>| {
                    asked
                        .send(text.to_owned())
                        .expect("the check thread hears every text");
                    reply.send(flag_teh(text));
                },
                |_: &str, reply: Reply<Vec<String>>| reply.send(vec!["the".into(), "ten".into()]),
                IgnoredWords::default(),
                move |list, _| {
                    kept.send(list.clone())
                        .expect("the check thread hears every list");
                },
            );
        },
        move || check(&heard),
    )
}

fn flag_teh(text: &str) -> Vec<Misspelling> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let teh: Vec<u16> = "teh".encode_utf16().collect();
    units
        .windows(teh.len())
        .enumerate()
        .filter(|(_, window)| *window == teh.as_slice())
        .filter_map(|(start, _)| Misspelling::new(text, start..start + teh.len(), Fix::Suggest))
        .collect()
}

/// Opens a new text box with the text tool and, once the checker is asked about its empty text,
/// types `text` into it; gives a point on the box's first word.
pub fn type_in_new_box(heard: &Heard, text: &str) -> Result<Point, String> {
    pick_tool("Text")?;
    let at = on_canvas()?;
    super::click_at(at)?;
    asked_about(heard, "")
        .map_err(|missing| format!("the new text box never reached the checker: {missing}"))?;
    type_text(text).map_err(|error| format!("typing {text:?} failed: {error}"))?;
    // The box's text starts at the click and runs right and down from it.
    Ok(Point {
        x: at.x + 6,
        y: at.y + 10,
    })
}

/// The point on the screenshot where each test opens its text box.
pub fn on_canvas() -> Result<Point, String> {
    let screenshot = poll(|controls| {
        controls
            .iter()
            .find(|control| control.name == "Screenshot")
            .cloned()
            .ok_or_else(|| "no screenshot is shown".to_owned())
    })?;
    Ok(point_in(screenshot.bounds, 0.3, 0.5))
}

/// Waits for the checker to be asked about exactly `text`, skipping older texts.
pub fn asked_about(heard: &Heard, text: &str) -> Result<(), String> {
    let mut older = Vec::new();
    loop {
        match heard.asked.recv_timeout(PATIENCE) {
            Ok(asked) if asked == text => return Ok(()),
            Ok(asked) => older.push(asked),
            Err(error) => {
                return Err(format!(
                    "the checker was never asked about {text:?} ({error}), only {older:?}"
                ));
            }
        }
    }
}

/// The spelling menu's rows, once UI Automation sees exactly `names` in order.
pub fn menu_rows(names: &[&str]) -> Result<Vec<Element>, String> {
    poll(|controls| {
        let rows = spelling_rows(controls);
        let seen: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        if seen == names {
            Ok(rows)
        } else {
            Err(format!("menu rows {names:?} wanted, saw {seen:?}"))
        }
    })
}

/// The open menu's row named `name`.
pub fn row(name: &str) -> Result<Element, String> {
    poll(|controls| {
        spelling_rows(controls)
            .into_iter()
            .find(|control| control.name == name)
            .ok_or_else(|| format!("no menu row named {name}"))
    })
}

/// Waits until no spelling menu is open.
pub fn no_menu() -> Result<(), String> {
    poll(|controls| {
        let rows = spelling_rows(controls);
        if rows.is_empty() {
            Ok(())
        } else {
            Err(format!("a spelling menu is open: {rows:?}"))
        }
    })
}

/// The menu items in this process's windows, without each window's System menu, which UI
/// Automation reports for its title bar.
fn spelling_rows(controls: &[Element]) -> Vec<Element> {
    controls
        .iter()
        .filter(|control| control.kind == ControlKind::MenuItem && control.name != "System")
        .cloned()
        .collect()
}
