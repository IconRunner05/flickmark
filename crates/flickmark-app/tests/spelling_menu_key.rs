//! Shift+F10, and the Menu key, open the spelling menu on the flagged word the caret touches. Run
//! as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_win::accessibility::{Key, press_keys};
use on_screen::spelling::{asked_about, check_spelling, menu_rows, no_menu, type_in_new_box};

const TEST: &str = "shift_f10_and_the_menu_key_open_the_menu_on_a_misspelled_word_at_the_caret";

fn main() {
    check_spelling(TEST, |heard| {
        type_in_new_box(heard, "teh")?;
        asked_about(heard, "teh")?;
        press_keys(&[Key::Menu]).map_err(|error| error.to_string())?;
        menu_rows(&["the", "ten", "Ignore"])?;
        press_keys(&[Key::Escape]).map_err(|error| error.to_string())?;
        no_menu()?;
        press_keys(&[Key::Shift, Key::F10]).map_err(|error| error.to_string())?;
        menu_rows(&["the", "ten", "Ignore"]).map(drop)
    })
}
