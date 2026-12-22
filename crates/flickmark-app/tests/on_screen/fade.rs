//! Reading a soft fade round the editor's image card off the screen: lines of pixels out of
//! each side of the capture, and the runs of one colour along them.

use flickmark_core::Rect;
use flickmark_win::capture::{Method, RECT, capture_all, monitor_of, region};

use super::{SCREENSHOT, named, poll};

/// A run of one colour this many device-independent pixels wide, next to one a level or so away, reads as a band.
pub const BAND_WIDTH: f32 = 6.0;
pub const BAND_STEP: u8 = 3;
/// This many bands along the lines read as a staircase of them. A well dithered fade can show
/// one by chance where it holds near one level for a while; an undithered one shows several.
pub const STAIRCASE: usize = 2;
/// Pixels kept clear of the card's antialiased edge and of the window's frame.
pub const EDGE: i32 = 3;

/// The greens along a row through the middle of the capture and a column through its middle,
/// each from one side of the editor window to the other, and where the capture lies on them.
pub struct Lines {
    pub editor: Rect,
    /// The editor monitor's scale, device pixels to a device-independent one.
    pub scale: f32,
    pub across: Vec<u8>,
    pub down: Vec<u8>,
    /// The first and last index of the capture's pixels along `across`.
    pub first: usize,
    pub last: usize,
    /// The first and last index of the capture's pixels along `down`.
    pub top: usize,
    pub bottom: usize,
}

impl Lines {
    /// Reads the lines once the editor shows, finding the capture by its pixels of green
    /// `level`, which only its own pixels have.
    ///
    /// # Errors
    ///
    /// The reason, when the editor or the capture is not found or the screen is not read.
    pub fn read(level: u8) -> Result<Self, String> {
        let (editor, card) = poll(|controls| {
            Ok((
                named(controls, "Flickmark editor")?.bounds,
                named(controls, SCREENSHOT)?.bounds,
            ))
        })?;
        let row = i32::midpoint(card.top, card.bottom);
        let across = greens(editor.left + EDGE, row, editor.right - EDGE, row + 1)?;
        let (first, last) = image_span(&across, level)?;
        let column = editor.left + EDGE + index(usize::midpoint(first, last));
        let down = greens(column, editor.top + EDGE, column + 1, editor.bottom - EDGE)?;
        let (top, bottom) = image_span(&down, level)?;
        let scale = monitor_of(RECT {
            left: editor.left,
            top: editor.top,
            right: editor.right,
            bottom: editor.bottom,
        })
        .map_err(|error| error.to_string())?
        .scale;
        println!(
            "card {card:?} in editor {editor:?}, row {row}, image from {first} to {last} along it, column {column}, image from {top} to {bottom} down it"
        );
        Ok(Self {
            editor,
            scale,
            across,
            down,
            first,
            last,
            top,
            bottom,
        })
    }

    /// The runs right of the capture, outward.
    pub fn right(&self) -> Vec<(u8, usize)> {
        runs(&self.across[(self.last + 1 + EDGE as usize).min(self.across.len())..])
    }

    /// The runs left of the capture, outward.
    pub fn left(&self) -> Vec<(u8, usize)> {
        outward(&self.across[..self.first.saturating_sub(EDGE as usize)])
    }

    /// The runs above the capture, up through the caption row.
    pub fn above(&self) -> Vec<(u8, usize)> {
        outward(&self.down[..self.top.saturating_sub(EDGE as usize)])
    }

    /// The runs below the capture, down to the window's bottom edge.
    pub fn below(&self) -> Vec<(u8, usize)> {
        runs(&self.down[(self.bottom + 1 + EDGE as usize).min(self.down.len())..])
    }

    /// How many pairs of neighbouring `runs` read as a band: both at least [`BAND_WIDTH`] wide
    /// on this monitor and at most [`BAND_STEP`] levels apart.
    pub fn bands(&self, runs: &[(u8, usize)]) -> usize {
        // A fade drawn in device-independent pixels spreads each level over `scale` device ones.
        let wide = |width: usize| {
            f32::from(u16::try_from(width).unwrap_or(u16::MAX)) >= BAND_WIDTH * self.scale
        };
        runs.windows(2)
            .filter(|pair| {
                let ((a, wide_a), (b, wide_b)) = (pair[0], pair[1]);
                a.abs_diff(b) <= BAND_STEP && wide(wide_a) && wide(wide_b)
            })
            .count()
    }

    /// The screen position of the capture's left column.
    pub fn image_left(&self) -> i32 {
        self.editor.left + EDGE + index(self.first)
    }

    /// The screen position of the capture's bottom row.
    pub fn image_bottom(&self) -> i32 {
        self.editor.top + EDGE + index(self.bottom)
    }
}

fn index(at: usize) -> i32 {
    i32::try_from(at).expect("a line across a window is short")
}

fn outward(greens: &[u8]) -> Vec<(u8, usize)> {
    let mut runs = runs(greens);
    runs.reverse();
    runs
}

/// Where the capture's own pixels are along a line, by their green `level`: its first and last
/// index.
fn image_span(greens: &[u8], level: u8) -> Result<(usize, usize), String> {
    let image = |green: &u8| green.abs_diff(level) <= 2;
    match (
        greens.iter().position(image),
        greens.iter().rposition(image),
    ) {
        (Some(first), Some(last)) => Ok((first, last)),
        _ => Err(format!("no pixel of the capture's level along {greens:?}")),
    }
}

/// The green of each screen pixel in a rectangle, row by row.
///
/// # Errors
///
/// The reason, when the screen is not read.
pub fn greens(left: i32, top: i32, right: i32, bottom: i32) -> Result<Vec<u8>, String> {
    Ok(colours(left, top, right, bottom)?
        .into_iter()
        .map(|[_, green, _]| green)
        .collect())
}

/// The red, green and blue of each screen pixel in a rectangle, row by row.
///
/// # Errors
///
/// The reason, when the screen is not read.
pub fn colours(left: i32, top: i32, right: i32, bottom: i32) -> Result<Vec<[u8; 3]>, String> {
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
        .map(|&[red, green, blue, _]| [red, green, blue])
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
