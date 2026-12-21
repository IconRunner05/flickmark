use std::rc::Rc;
use std::sync::Arc;

use flickmark_core::Color;
use gpui::{Bounds, Corners, DevicePixels, Pixels, RenderImage, Window, point, size};
use smallvec::smallvec;

use super::card::CARD_ROUNDING;
use crate::Log;

/// How strongly the capture's colour glows at the card's edge, before the fade halves it.
const ALPHA: f32 = 0.28;
/// The fade's standard deviation, in window pixels.
const BLUR: f32 = 90.0;
/// How far the glow reaches either side of the card's edge, in blurs: further out it is under
/// half an 8-bit level, and further in the card's other edges no longer dim it.
const REACH: f32 = 2.5;
/// How far, in 8-bit levels of opacity, the noise moves a pixel either way. Three, as GPUI's
/// dithered gradients use, so that a step of one level of opacity, which moves the screen by
/// less than a level, still breaks up.
const DITHER: f32 = 3.0;
/// The length of each piece tiled along an edge, in device pixels.
const TILE: u32 = 64;

/// The capture's average colour glowing round the image card, a Gaussian fade from the card's
/// edges. Flickmark draws it from images of the fade, dithered so it shows no 8-bit bands, made
/// once at the window's pixel density and made again when that changes. Each edge fades as if
/// the card went on past its far edge, and the card's corners as if square: a card under about
/// 200 px across glows a little brighter than a true blur.
pub(super) struct Glow {
    color: Color,
    pieces: Option<Rc<Pieces>>,
    log: Log,
}

/// The glow's corners and pieces of its edges at one pixel density, painted pixel for pixel.
pub(super) struct Pieces {
    scale: f32,
    /// How far the glow reaches either side of an edge, in device pixels.
    reach: u32,
    /// Each corner's square reaches both ways from it, less what the card covers.
    corners: Vec<CornerPiece>,
    /// Top, bottom, left, right: each reaches outward from its edge.
    edges: [Arc<RenderImage>; 4],
    log: Log,
}

/// Part of the square of twice the reach round one corner of the card.
struct CornerPiece {
    corner: Corner,
    /// Where the piece lies in the square, in device pixels from the square's top left.
    within: Bounds<DevicePixels>,
    image: Arc<RenderImage>,
}

#[derive(Clone, Copy)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    /// Whether the card lies left of this corner.
    fn card_left(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    /// Whether the card lies above this corner.
    fn card_above(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }
}

impl Glow {
    pub(super) fn new(color: Color, log: Log) -> Self {
        Self {
            color,
            pieces: None,
            log,
        }
    }

    /// The glow's pieces at `window`'s pixel density, made now if it changed.
    pub(super) fn pieces(&mut self, window: &mut Window) -> Rc<Pieces> {
        let scale = window.scale_factor();
        if let Some(pieces) = &self.pieces
            && pieces.scale.to_bits() == scale.to_bits()
        {
            return Rc::clone(pieces);
        }
        if let Some(old) = self.pieces.take() {
            let corners = old.corners.iter().map(|piece| &piece.image);
            for image in corners.chain(&old.edges) {
                if window.drop_image(Arc::clone(image)).is_err() {
                    (self.log)("glow not_dropped");
                }
            }
        }
        let pieces = Rc::new(Pieces::new(self.color, scale, Rc::clone(&self.log)));
        self.pieces = Some(Rc::clone(&pieces));
        pieces
    }
}

impl Pieces {
    fn new(color: Color, scale: f32, log: Log) -> Self {
        let blur = BLUR * scale;
        // The reach is a few hundred device pixels.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let reach = (REACH * blur).ceil() as u32;
        let across = 2 * reach;
        // From outside the card in: the share of the Gaussian on the card's side of each pixel.
        let fade: Vec<f32> = (0..across)
            .map(|index| {
                #[expect(clippy::cast_precision_loss, reason = "a few hundred pixels")]
                let into_card = index as f32 + 0.5 - reach as f32;
                f32::midpoint(1.0, erf(into_card / (blur * std::f32::consts::SQRT_2)))
            })
            .collect();
        let last = across - 1;
        let edge = reach - 1;
        let at = |index: u32| fade[index as usize];
        // The radius is a few device pixels.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rounding = ((f32::from(CARD_ROUNDING) * scale).round() as u32).min(reach);
        let mut corners = Vec::new();
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            for within in shown_round(corner, reach, rounding) {
                // The square is a few hundred device pixels.
                #[expect(clippy::cast_sign_loss)]
                let (width, height) = (within.size.width.0 as u32, within.size.height.0 as u32);
                #[expect(clippy::cast_sign_loss)]
                let (from_x, from_y) = (within.origin.x.0 as u32, within.origin.y.0 as u32);
                let image = piece(color, width, height, |x, y| {
                    let (x, y) = (from_x + x, from_y + y);
                    let x = if corner.card_left() { last - x } else { x };
                    let y = if corner.card_above() { last - y } else { y };
                    at(x) * at(y)
                });
                corners.push(CornerPiece {
                    corner,
                    within,
                    image,
                });
            }
        }
        Self {
            scale,
            reach,
            corners,
            edges: [
                piece(color, TILE, reach, |_, y| at(y)),
                piece(color, TILE, reach, |_, y| at(edge - y)),
                piece(color, reach, TILE, |x, _| at(x)),
                piece(color, reach, TILE, |x, _| at(edge - x)),
            ],
            log,
        }
    }

    /// Paints the glow round `card`, the card's bounds in the window, under where the card goes.
    pub(super) fn paint(&self, card: Bounds<Pixels>, window: &mut Window) {
        let scale = self.scale;
        // Whole device pixels, so each image pixel lands on one screen pixel.
        #[expect(clippy::cast_possible_truncation, reason = "window coordinates")]
        let device = |at: Pixels| DevicePixels((f32::from(at) * scale).round() as i32);
        let (left, top) = (device(card.left()), device(card.top()));
        let (right, bottom) = (device(card.right()), device(card.bottom()));
        let middle_x = DevicePixels(i32::midpoint(left.0, right.0));
        let middle_y = DevicePixels(i32::midpoint(top.0, bottom.0));
        let (reach, tile) = (DevicePixels::from(self.reach), DevicePixels::from(TILE));
        for piece in &self.corners {
            let (x, left_shown, right_shown) = if piece.corner.card_left() {
                (right - reach, middle_x, right + reach)
            } else {
                (left - reach, left - reach, middle_x)
            };
            let (y, top_shown, bottom_shown) = if piece.corner.card_above() {
                (bottom - reach, middle_y, bottom + reach)
            } else {
                (top - reach, top - reach, middle_y)
            };
            let shown = Bounds::from_corners(
                point(left_shown, top_shown),
                point(right_shown, bottom_shown),
            );
            self.paint_piece(&piece.image, piece.within + point(x, y), shown, window);
        }
        let [top_edge, bottom_edge, left_edge, right_edge] = &self.edges;
        let mut x = left + reach;
        while x < right - reach {
            let (shown_left, shown_right) = (x, right - reach);
            let shown =
                Bounds::from_corners(point(shown_left, top - reach), point(shown_right, top));
            let whole = Bounds::new(point(x, top - reach), size(tile, reach));
            self.paint_piece(top_edge, whole, shown, window);
            let shown = Bounds::from_corners(
                point(shown_left, bottom),
                point(shown_right, bottom + reach),
            );
            let whole = Bounds::new(point(x, bottom), size(tile, reach));
            self.paint_piece(bottom_edge, whole, shown, window);
            x += tile;
        }
        let mut y = top + reach;
        while y < bottom - reach {
            let (shown_top, shown_bottom) = (y, bottom - reach);
            let shown =
                Bounds::from_corners(point(left - reach, shown_top), point(left, shown_bottom));
            let whole = Bounds::new(point(left - reach, y), size(reach, tile));
            self.paint_piece(left_edge, whole, shown, window);
            let shown =
                Bounds::from_corners(point(right, shown_top), point(right + reach, shown_bottom));
            let whole = Bounds::new(point(right, y), size(reach, tile));
            self.paint_piece(right_edge, whole, shown, window);
            y += tile;
        }
    }

    /// Paints `image`, whose device pixels cover `whole`, where it falls within `shown`.
    fn paint_piece(
        &self,
        image: &Arc<RenderImage>,
        whole: Bounds<DevicePixels>,
        shown: Bounds<DevicePixels>,
        window: &mut Window,
    ) {
        let shown = whole.intersect(&shown);
        if shown.is_empty() {
            return;
        }
        let (whole, shown) = (whole.to_pixels(self.scale), shown.to_pixels(self.scale));
        let painted = window.paint_image(
            shown,
            whole,
            Corners::default(),
            Arc::clone(image),
            0,
            false,
        );
        if painted.is_err() {
            (self.log)("glow not_painted");
        }
    }
}

/// The parts of the square of twice `reach` round `corner` that the card leaves showing, in
/// device pixels from the square's top left: the three quarters outside the card, and of the
/// quarter under it, the round of the card's corner of radius `rounding`.
fn shown_round(corner: Corner, reach: u32, rounding: u32) -> [Bounds<DevicePixels>; 4] {
    let (reach, rounding) = (DevicePixels::from(reach), DevicePixels::from(rounding));
    let zero = DevicePixels(0);
    let quarter = |right: bool, below: bool| {
        let (x, y) = (
            if right { reach } else { zero },
            if below { reach } else { zero },
        );
        Bounds::new(point(x, y), size(reach, reach))
    };
    let (outside_x, outside_y) = (corner.card_left(), corner.card_above());
    let round_x = if outside_x { reach - rounding } else { reach };
    let round_y = if outside_y { reach - rounding } else { reach };
    [
        quarter(outside_x, outside_y),
        quarter(!outside_x, outside_y),
        quarter(outside_x, !outside_y),
        Bounds::new(point(round_x, round_y), size(rounding, rounding)),
    ]
}

/// An image of `color` whose opacity at each pixel is `ALPHA` times `fade`, rounded to 8 bits
/// with noise so a slow fade shows no flat bands.
fn piece(
    color: Color,
    width: u32,
    height: u32,
    fade: impl Fn(u32, u32) -> f32,
) -> Arc<RenderImage> {
    let mut buffer = image::RgbaImage::new(width, height);
    for (x, y, pixel) in buffer.enumerate_pixels_mut() {
        let level = ALPHA * fade(x, y) * 255.0;
        // Never more noise than level, so the faint tail is not brightened where it is cut at 0.
        let level = level + DITHER.min(level) * (noise(x, y, 0) + noise(x, y, 1) - 1.0);
        // The level is between 0 and 255 plus the noise.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let alpha = level.round().clamp(0.0, 255.0) as u8;
        *pixel = image::Rgba([color.b, color.g, color.r, alpha]);
    }
    Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]))
}

/// A value from 0 to 1 that looks random from pixel to pixel, a different value for each
/// `seed`, and the same on every run.
fn noise(x: u32, y: u32, seed: u32) -> f32 {
    let mut hash =
        x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x2C1B_3C6D);
    hash ^= hash >> 12;
    hash = hash.wrapping_mul(0x297A_2D39);
    hash ^= hash >> 15;
    #[expect(clippy::cast_precision_loss, reason = "24 bits fit an f32 exactly")]
    let fraction = (hash >> 8) as f32 / (1u32 << 24) as f32;
    fraction
}

/// The error function, to within 1.5e-7 (Abramowitz and Stegun, formula 7.1.26).
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_7 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4))));
    (1.0 - poly * (-x * x).exp()).copysign(x)
}
