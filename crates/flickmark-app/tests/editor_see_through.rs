//! Where a capture is see-through, as a region no monitor covered is, the editor shows the
//! image card's own colour through it, read from the screen in the middle of a capture whose
//! right half has no alpha. Run as for `accessibility`: GPUI owns the window's thread, and the
//! checks run on a second thread that ends the process with the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_core::RgbaImage;
use on_screen::check_editor;
use on_screen::fade::{Lines, colours};

const TEST: &str = "a_see_through_capture_shows_the_card_through_it";
const CAPTURE: (u32, u32) = (320, 180);
const LEVEL: u8 = 40;
/// The card in the dark and the light theme, opaque in both.
const CARDS: [[u8; 3]; 2] = [[0x1c, 0x1c, 0x1e], [0xf6, 0xf6, 0xf8]];

fn main() {
    check_editor(TEST, half_see_through(), |_| {}, read_the_card);
}

/// Opaque at green `LEVEL` on the left half, with no alpha on the right.
fn half_see_through() -> RgbaImage {
    let (width, height) = CAPTURE;
    let pixels = (0..width * height)
        .flat_map(|index| {
            if index % width < width / 2 {
                [LEVEL, LEVEL, LEVEL, 255]
            } else {
                [0, 0, 0, 0]
            }
        })
        .collect();
    RgbaImage::new(width, height, pixels).expect("the capture's bytes match its size")
}

fn read_the_card() -> Result<(), String> {
    let lines = Lines::read(LEVEL)?;
    let opaque_width = i32::try_from(lines.last - lines.first + 1)
        .map_err(|error| format!("the opaque half's width: {error}"))?;
    let x = lines.image_left() + opaque_width * 3 / 2;
    let opaque_height = i32::try_from(lines.bottom - lines.top)
        .map_err(|error| format!("the capture's height: {error}"))?;
    let y = lines.image_bottom() - opaque_height / 2;
    let [shown] = colours(x, y, x + 1, y + 1)?[..] else {
        return Err("reading one pixel gave other than one".to_owned());
    };
    println!("in the middle of the see-through half, at {x},{y}: {shown:?}");
    if CARDS.contains(&shown) {
        Ok(())
    } else {
        Err(format!(
            "the see-through half shows {shown:?}, not the card's colour {CARDS:?}"
        ))
    }
}
