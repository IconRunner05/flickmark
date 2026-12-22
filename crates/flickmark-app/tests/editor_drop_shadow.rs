//! The dark shadow the editor's image card casts fades without flat bands of one colour, read
//! from the screen's pixels along a row out of each side of a small light capture and down a
//! column below it, and reaches the card, read at two points on the row just under the
//! capture, where the shadow falls below the card. The capture is the light solid window's
//! colour inside a one-pixel dark border, so the glow, which takes the capture's average
//! colour, matches the window and only the drop shadow shows. Run as for `accessibility`: GPUI
//! owns the window's thread, and the checks run on a second thread that ends the process with
//! the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_core::{Color, RgbaImage};
use on_screen::check_editor;
use on_screen::fade::{BAND_STEP, BAND_WIDTH, EDGE, Lines, STAIRCASE, greens};

const TEST: &str = "the_drop_shadow_round_the_card_fades_without_bands";
/// Narrower than the editor's smallest window, so the card sits in a wide margin.
const CAPTURE: (u32, u32) = (320, 180);
/// The light solid window's colour, which the runners show.
const WINDOW: Color = Color {
    r: 0xe5,
    g: 0xe5,
    b: 0xea,
    a: 255,
};
/// The capture's border, so the lines can find it.
const BORDER: u8 = 40;
/// How much darker than the window the shadow must be just under the capture. Left bare, a
/// pixel there reads the window itself, as the glow is in the window's colour; the dither moves
/// a drawn pixel by at most 3 of 255 opacity levels, under 3 levels of green here, and the
/// shadow there is some 25 levels darker still.
const REACH_MARGIN: u8 = 4;

fn main() {
    check_editor(TEST, light(), |_| {}, read_the_drop_shadow);
}

fn light() -> RgbaImage {
    let (width, height) = CAPTURE;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let border = x == 0 || y == 0 || x == width - 1 || y == height - 1;
            pixels.extend(if border {
                [BORDER, BORDER, BORDER, 255]
            } else {
                [WINDOW.r, WINDOW.g, WINDOW.b, 255]
            });
        }
    }
    RgbaImage::new(width, height, pixels).expect("the capture's bytes match its size")
}

fn read_the_drop_shadow() -> Result<(), String> {
    let glow = flickmark_core::Base::from(std::sync::Arc::new(light())).average_color();
    if glow != WINDOW {
        return Err(format!(
            "the capture's glow colour {glow:?} is not the window's {WINDOW:?}, so the glow \
             would show over the drop shadow"
        ));
    }
    let lines = Lines::read(BORDER)?;
    let window = lines.across[0];
    if window != WINDOW.g {
        return Err(format!(
            "the window's edge is green {window}, not the light solid window's {}: this test \
             reads the drop shadow against that window",
            WINDOW.g
        ));
    }
    let (right, left, below) = (lines.right(), lines.left(), lines.below());
    println!("right of the image, (green level, width) runs outward: {right:?}");
    println!("left of the image, runs outward: {left:?}");
    println!("below the image, runs outward: {below:?}");
    let under = lines.image_bottom() + 1 + EDGE;
    let middle = lines.editor.left
        + EDGE
        + i32::try_from(usize::midpoint(lines.first, lines.last))
            .expect("a line across a window is short");
    let corner = lines.image_left() + EDGE;
    let shown = [
        ("the bottom edge's middle", middle),
        ("the bottom left corner", corner),
    ];
    for (place, x) in shown {
        let green = greens(x, under, x + 1, under + 1)?[0];
        println!("just under the capture, at {place}: {green}");
        if green > window.saturating_sub(REACH_MARGIN) {
            return Err(format!(
                "the drop shadow leaves the card's foot bare at {place}: {green} there, \
                 against the window's {window}"
            ));
        }
    }
    let bands = lines.bands(&right) + lines.bands(&left) + lines.bands(&below);
    if bands >= STAIRCASE {
        return Err(format!(
            "the drop shadow shows {bands} bands: runs at least {BAND_WIDTH} px wide of one \
             colour, at most {BAND_STEP} levels from a neighbour"
        ));
    }
    Ok(())
}
