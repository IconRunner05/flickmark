//! Typing in a new text box sends its text to the spell checker. Run as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use on_screen::spelling::{asked_about, check_spelling, type_in_new_box};

const TEST: &str = "a_misspelled_word_typed_in_a_text_box_is_sent_to_the_checker";

fn main() {
    check_spelling(TEST, |heard| {
        type_in_new_box(heard, "teh cat")?;
        asked_about(heard, "teh cat")
    })
}
