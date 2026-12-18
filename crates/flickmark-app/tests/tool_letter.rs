//! A tool's letter picks it while no text box is open: T picks the text tool, and a click then
//! opens a box. Run as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_win::accessibility::{Key, press_keys};
use on_screen::click_at;
use on_screen::spelling::{asked_about, check_spelling, on_canvas};

const TEST: &str = "a_tool_letter_picks_its_tool_with_no_text_box_open";

fn main() {
    check_spelling(TEST, |heard| {
        let at = on_canvas()?;
        // The select tool, picked as the editor opens, opens no box: this click gives the
        // editor the keyboard.
        click_at(at)?;
        press_keys(&[Key::Letter('t')]).map_err(|error| error.to_string())?;
        click_at(at)?;
        asked_about(heard, "")
    })
}
