//! Ignore hands the app the new list of ignored words, and the word is not flagged when typed
//! again. Run as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use std::thread;
use std::time::Duration;

use flickmark_win::accessibility::{Key, press_keys, type_text};
use on_screen::spelling::{asked_about, check_spelling, menu_rows, no_menu, row, type_in_new_box};
use on_screen::{PATIENCE, click};

const TEST: &str = "an_ignored_word_is_handed_to_the_app_and_never_flagged_again";

fn main() {
    check_spelling(TEST, |heard| {
        type_in_new_box(heard, "teh")?;
        asked_about(heard, "teh")?;
        press_keys(&[Key::Shift, Key::F10]).map_err(|error| error.to_string())?;
        menu_rows(&["the", "ten", "Ignore"])?;
        click(&row("Ignore")?)?;
        let list = heard
            .ignored
            .recv_timeout(PATIENCE)
            .map_err(|error| format!("Ignore handed the app no list: {error}"))?;
        if !list.contains("teh") {
            return Err(format!("the app was handed {list:?}, without teh"));
        }
        type_text(" teh").map_err(|error| error.to_string())?;
        asked_about(heard, "teh teh")?;
        press_keys(&[Key::Menu]).map_err(|error| error.to_string())?;
        // A menu opens within a frame of the key; past half a second, none is coming.
        thread::sleep(Duration::from_millis(500));
        no_menu()
    })
}
