//! A right-click on a word the checker flagged opens its menu, and a suggestion picked there
//! replaces the word. Run as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_win::accessibility::right_click;
use on_screen::click;
use on_screen::spelling::{asked_about, check_spelling, menu_rows, row, type_in_new_box};

const TEST: &str = "a_right_click_on_a_misspelled_word_offers_its_suggestions_and_fixes_it";

fn main() {
    check_spelling(TEST, |heard| {
        let word = type_in_new_box(heard, "teh cat")?;
        asked_about(heard, "teh cat")?;
        right_click(word).map_err(|error| error.to_string())?;
        menu_rows(&["the", "ten", "Ignore"])?;
        click(&row("the")?)?;
        asked_about(heard, "the cat")
    })
}
