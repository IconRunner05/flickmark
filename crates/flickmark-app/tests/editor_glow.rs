//! The soft glow round the editor's image card fades without flat bands of one colour, read
//! from the screen's pixels along a row out of each side of a small dark capture and up a
//! column through the caption row, and reaches the card's corner, read along a diagonal into
//! its bottom left corner. Run as for
//! `accessibility`: GPUI owns the window's thread, and the checks run on a second thread that
//! ends the process with the verdict.

#[expect(dead_code, reason = "each test uses part of the harness")]
mod on_screen;

use flickmark_core::RgbaImage;
use flickmark_win::capture::{Method, RECT, capture_all, region};
use flickmark_win::log::memory::held;
use on_screen::{SCREENSHOT, check_editor, named, poll};

const TEST: &str = "the_glow_round_the_card_fades_without_bands";
/// Narrower than the editor's smallest window, so the card sits in a wide margin of glow.
const CAPTURE: (u32, u32) = (320, 180);
const LEVEL: u8 = 40;
/// A run of one colour this wide, next to one a level or so away, reads as a band.
const BAND_WIDTH: usize = 6;
const BAND_STEP: u8 = 3;
/// This many bands along the lines read as a staircase of them. A well dithered fade can show
/// one by chance where it holds near one level for a while; an undithered one shows several.
const STAIRCASE: usize = 2;
/// Pixels kept clear of the card's antialiased edge and of the window's frame.
const EDGE: i32 = 3;
/// How far out from the card's corner the diagonal read starts, in pixels each way.
const CORNER_READ: i32 = 30;
/// How much brighter the pixel at the card's corner may be than the brightest of the few
/// further out: the glow only darkens towards the card, so more is the window showing through
/// a gap in it.
const CORNER_NOISE: u8 = 4;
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
    let (editor, card) = poll(|controls| {
        Ok((
            named(controls, "Flickmark editor")?.bounds,
            named(controls, SCREENSHOT)?.bounds,
        ))
    })?;
    let row = i32::midpoint(card.top, card.bottom);
    let across = greens(editor.left + EDGE, row, editor.right - EDGE, row + 1)?;
    let (first, last) = image_span(&across)?;
    let column_x =
        editor.left + EDGE + i32::try_from(usize::midpoint(first, last)).expect("a row is short");
    let down = greens(
        column_x,
        editor.top + EDGE,
        column_x + 1,
        editor.bottom - EDGE,
    )?;
    let (top, bottom) = image_span(&down)?;
    let right = runs(&across[(last + 1 + EDGE as usize).min(across.len())..]);
    let mut left = runs(&across[..first.saturating_sub(EDGE as usize)]);
    left.reverse();
    let mut above = runs(&down[..top.saturating_sub(EDGE as usize)]);
    above.reverse();
    println!(
        "card {card:?} in editor {editor:?}, row {row}, image from {first} to {last} along it, column {column_x}, image top {top} down it"
    );
    println!("right of the image, (green level, width) runs outward: {right:?}");
    println!("left of the image, runs outward: {left:?}");
    println!("above the image, up through the caption row, runs outward: {above:?}");
    match held() {
        Ok(held) => println!("memory with the editor open: {held}"),
        Err(error) => println!("memory with the editor open not read: {error}"),
    }
    let image_left = editor.left + EDGE + i32::try_from(first).expect("a row is short");
    let image_bottom = editor.top + EDGE + i32::try_from(bottom).expect("a column is short");
    let corner = diagonal(image_left, image_bottom)?;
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
    if bands >= STAIRCASE {
        return Err(format!(
            "the glow shows {bands} bands: runs at least {BAND_WIDTH} px wide of one colour, \
             at most {BAND_STEP} levels from a neighbour"
        ));
    }
    Ok(())
}

/// Where the capture's own pixels are along a line: its first and last index.
fn image_span(greens: &[u8]) -> Result<(usize, usize), String> {
    let image = |green: &u8| green.abs_diff(LEVEL) <= 2;
    match (
        greens.iter().position(image),
        greens.iter().rposition(image),
    ) {
        (Some(first), Some(last)) => Ok((first, last)),
        _ => Err(format!("no pixel of the capture's level along {greens:?}")),
    }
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

/// The green of each screen pixel in a rectangle, row by row.
fn greens(left: i32, top: i32, right: i32, bottom: i32) -> Result<Vec<u8>, String> {
    let monitors = capture_all(Method::GdiBitBlt).map_err(|error| error.to_string())?;
    let line = region(
        &monitors,
        RECT {
            left,
            top,
            right,
            bottom,
        },
    )
    .map_err(|error| error.to_string())?;
    Ok(line
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[1])
        .collect())
}

/// The runs of equal green, as (level, width in pixels).
fn runs(greens: &[u8]) -> Vec<(u8, usize)> {
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for &green in greens {
        match runs.last_mut() {
            Some((level, width)) if *level == green => *width += 1,
            _ => runs.push((green, 1)),
        }
    }
    runs
}

fn bands(runs: &[(u8, usize)]) -> usize {
    runs.windows(2)
        .filter(|pair| {
            let ((a, wide_a), (b, wide_b)) = (pair[0], pair[1]);
            a.abs_diff(b) <= BAND_STEP && wide_a >= BAND_WIDTH && wide_b >= BAND_WIDTH
        })
        .count()
}
