//! Backspace changes a text box's text through the key path, which is checked again. Run as for
//! `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_win::accessibility::{Key, press_keys};
use on_screen::spelling::{asked_about, check_spelling, type_in_new_box};

const TEST: &str = "a_backspace_in_a_text_box_sends_the_shorter_text_to_the_checker";

fn main() {
    check_spelling(TEST, |heard| {
        type_in_new_box(heard, "teh cat")?;
        asked_about(heard, "teh cat")?;
        press_keys(&[Key::Backspace]).map_err(|error| error.to_string())?;
        asked_about(heard, "teh ca")
    })
}
