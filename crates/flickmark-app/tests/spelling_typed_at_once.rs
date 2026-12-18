//! A word typed in the same burst of input as the click that opens a text box arrives whole:
//! the keys are queued before the box first draws. Run as for `accessibility`.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_win::accessibility::click_then_type;
use on_screen::pick_tool;
use on_screen::spelling::{asked_about, check_spelling, on_canvas};

const TEST: &str = "a_word_typed_as_the_text_box_opens_arrives_whole";

fn main() {
    check_spelling(TEST, |heard| {
        pick_tool("Text")?;
        click_then_type(on_canvas()?, "teh").map_err(|error| error.to_string())?;
        asked_about(heard, "teh")
    })
}
