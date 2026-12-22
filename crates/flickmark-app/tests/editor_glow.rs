//! The soft glow round the editor's image card fades without flat bands of one colour, read
//! from the screen's pixels along a row out of each side of a small dark capture and up a
//! column through the caption row. It reaches the card's corner, read along a diagonal into
//! its bottom left corner, and meets the capture with no seam, read at each of its edges. Run
//! as for `accessibility`: GPUI owns the window's thread, and the checks run on a second thread
//! that ends the process with the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_core::RgbaImage;
use flickmark_win::log::memory::held;
use on_screen::check_editor;
use on_screen::fade::{BAND_STEP, BAND_WIDTH, Lines, STAIRCASE, bands, greens};

const TEST: &str = "the_glow_round_the_card_fades_without_bands";
/// Narrower than the editor's smallest window, so the card sits in a wide margin of glow.
const CAPTURE: (u32, u32) = (320, 180);
const LEVEL: u8 = 40;
/// How far out from the card's corner the diagonal read starts, in pixels each way.
const CORNER_READ: i32 = 30;
/// How much brighter the pixel at the card's corner may be than the brightest of the few
/// further out: the glow only darkens towards the card, so more is the window showing through
/// a gap in it.
const CORNER_NOISE: u8 = 4;
/// How far the pixel at the capture's edge may stray from the line the next two out draw. A
/// strip of window missing its backdrop, or painted twice, there is far further.
const SEAM_STEP: i16 = 6;
/// How many pixels further out the corner's pixel is weighed against.
const CORNER_OUTSIDE: usize = 3;

fn main() {
    check_editor(TEST, dark(), |_| {}, read_the_glow);
}

fn dark() -> RgbaImage {
    let pixels = [LEVEL, LEVEL, LEVEL, 255]
        .into_iter()
        .cycle()
        .take((CAPTURE.0 * CAPTURE.1 * 4) as usize)
        .collect();
    RgbaImage::new(CAPTURE.0, CAPTURE.1, pixels).expect("the capture's bytes match its size")
}

fn read_the_glow() -> Result<(), String> {
    let lines = Lines::read(LEVEL)?;
    let (right, left, above) = (lines.right(), lines.left(), lines.above());
    println!("right of the image, (green level, width) runs outward: {right:?}");
    println!("left of the image, runs outward: {left:?}");
    println!("above the image, up through the caption row, runs outward: {above:?}");
    match held() {
        Ok(held) => println!("memory with the editor open: {held}"),
        Err(error) => println!("memory with the editor open not read: {error}"),
    }
    let corner = diagonal(lines.image_left(), lines.image_bottom())?;
    println!("into the bottom left corner, greens from outside: {corner:?}");
    let bands = bands(&right) + bands(&left) + bands(&above);
    let outside = corner
        .iter()
        .position(|green| green.abs_diff(LEVEL) <= 2)
        .ok_or("no pixel of the capture on the diagonal into its corner")?;
    let far_enough = || {
        format!(
            "the diagonal into the corner meets the capture within {CORNER_OUTSIDE} px of its start"
        )
    };
    let at = outside.checked_sub(1).ok_or_else(far_enough)?;
    let at_corner = corner[at];
    let further = at
        .checked_sub(CORNER_OUTSIDE)
        .and_then(|from| corner[from..at].iter().max().copied())
        .ok_or_else(far_enough)?;
    if at_corner > further.saturating_add(CORNER_NOISE) {
        return Err(format!(
            "the glow leaves the card's corner bare: {at_corner} there against at most \
             {further} just further out"
        ));
    }
    let seams = [
        ("right", lines.across[lines.last + 1..].to_vec()),
        (
            "left",
            lines.across[..lines.first].iter().rev().copied().collect(),
        ),
        (
            "above",
            lines.down[..lines.top].iter().rev().copied().collect(),
        ),
        ("below", lines.down[lines.bottom + 1..].to_vec()),
    ];
    for (side, outward) in seams {
        let [next, then, further, ..] = outward[..] else {
            return Err(format!("fewer than three pixels {side} of the capture"));
        };
        println!("{side} of the capture, the first three pixels out: {next} {then} {further}");
        let expected = 2 * i16::from(then) - i16::from(further);
        if (i16::from(next) - expected).abs() > SEAM_STEP {
            return Err(format!(
                "a seam {side} of the capture: {next} at its edge where the glow leads to \
                 {expected}"
            ));
        }
    }
    if bands >= STAIRCASE {
        return Err(format!(
            "the glow shows {bands} bands: runs at least {BAND_WIDTH} px wide of one colour, \
             at most {BAND_STEP} levels from a neighbour"
        ));
    }
    Ok(())
}

/// The green of each screen pixel on the diagonal from `CORNER_READ` pixels out of the card's
/// bottom left corner, at (`left`, `bottom`), up and right to as far inside it.
fn diagonal(left: i32, bottom: i32) -> Result<Vec<u8>, String> {
    let side = 2 * CORNER_READ;
    let square = greens(
        left - CORNER_READ,
        bottom - CORNER_READ,
        left + CORNER_READ,
        bottom + CORNER_READ,
    )?;
    let side = usize::try_from(side).expect("the square's side is positive");
    Ok((0..side)
        .map(|step| square[(side - 1 - step) * side + step])
        .collect())
}
