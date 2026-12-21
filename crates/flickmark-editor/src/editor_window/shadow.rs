use std::rc::Rc;
use std::sync::Arc;

use flickmark_core::Color;
use gpui::{Bounds, Corners, DevicePixels, Pixels, RenderImage, Window, point, size};
use smallvec::smallvec;

use crate::Log;

/// How far a shadow reaches either side of its edges, in blurs: further out it is under half an
/// 8-bit level, and further in the shadow's other edges no longer dim it.
const REACH: f32 = 2.5;
/// How far, in 8-bit levels of opacity, the noise moves a pixel either way. Three, as GPUI's
/// dithered gradients use, so that a step of one level of opacity, which moves the screen by
/// less than a level, still breaks up.
const DITHER: f32 = 3.0;
/// The length of each piece tiled along an edge, in device pixels.
const TILE: i32 = 64;

/// A soft shadow of the image card: a colour fading as a Gaussian from the edges of the card's
/// rectangle, moved down by the shadow's drop. Flickmark draws it from images of the fade,
/// dithered so it shows no 8-bit bands, made once at the window's pixel density and made again
/// when that changes. Each edge fades as if the card went on past its far edge, and the corners
/// as if square: a card under about two blurs across casts a little more than a true blur.
pub(super) struct Shadow {
    look: Look,
    pieces: Option<Rc<Pieces>>,
    log: Log,
}

/// How a shadow looks, in window pixels.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) color: Color,
    /// The shadow's opacity where the fade is full.
    pub(super) strength: f32,
    /// The fade's standard deviation.
    pub(super) blur: f32,
    /// How far below the card the shadow falls.
    pub(super) drop: f32,
    /// The radius of the card's rounded corners, past which the shadow shows inside the card's
    /// rectangle.
    pub(super) rounding: f32,
}

/// A shadow's pieces at one pixel density, painted pixel for pixel round its corners or tiled
/// along its edges. What the card covers is left out.
pub(super) struct Pieces {
    scale: f32,
    /// How far the shadow reaches either side of its edges, in device pixels.
    reach: i32,
    /// How far below the card the shadow falls, in device pixels.
    drop: i32,
    corners: Vec<CornerPiece>,
    edges: Vec<EdgePiece>,
    log: Log,
}

/// Part of the square of twice the reach round one corner of the shadow.
struct CornerPiece {
    corner: Corner,
    /// Where the piece lies in the square, in device pixels from the square's top left.
    within: Bounds<DevicePixels>,
    image: Arc<RenderImage>,
}

/// A piece tiled along one edge of the shadow.
struct EdgePiece {
    edge: Edge,
    /// Where the piece starts across the edge, in device pixels from the edge, down or right.
    from: DevicePixels,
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

#[derive(Clone, Copy)]
enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Shadow {
    pub(super) fn new(look: Look, log: Log) -> Self {
        Self {
            look,
            pieces: None,
            log,
        }
    }

    /// The shadow's pieces at `window`'s pixel density, made now if it changed.
    pub(super) fn pieces(&mut self, window: &mut Window) -> Rc<Pieces> {
        let scale = window.scale_factor();
        if let Some(pieces) = &self.pieces
            && pieces.scale.to_bits() == scale.to_bits()
        {
            return Rc::clone(pieces);
        }
        if let Some(old) = self.pieces.take() {
            let corners = old.corners.iter().map(|piece| &piece.image);
            for image in corners.chain(old.edges.iter().map(|piece| &piece.image)) {
                if window.drop_image(Arc::clone(image)).is_err() {
                    (self.log)("shadow not_dropped");
                }
            }
        }
        let pieces = Rc::new(Pieces::new(self.look, scale, Rc::clone(&self.log)));
        self.pieces = Some(Rc::clone(&pieces));
        pieces
    }
}

impl Pieces {
    fn new(look: Look, scale: f32, log: Log) -> Self {
        // Device pixels here are a few hundred.
        #[expect(clippy::cast_possible_truncation)]
        let device = |at: f32| (at * scale).round() as i32;
        let blur = look.blur * scale;
        #[expect(clippy::cast_possible_truncation, reason = "a few hundred pixels")]
        let reach = (REACH * blur).ceil() as i32;
        let drop = device(look.drop).clamp(0, reach);
        let rounding = device(look.rounding).clamp(0, reach - drop);
        // From outside the shadow in: the share of the Gaussian on the shadow's side of each
        // pixel.
        let fade: Vec<f32> = (0..2 * reach)
            .map(|index| {
                #[expect(clippy::cast_precision_loss, reason = "a few hundred pixels")]
                let into_shadow = (index - reach) as f32 + 0.5;
                f32::midpoint(1.0, erf(into_shadow / (blur * std::f32::consts::SQRT_2)))
            })
            .collect();
        #[expect(clippy::cast_sign_loss, reason = "every index is in the square")]
        let at = |index: i32| fade[index as usize];
        let last = 2 * reach - 1;
        let paint = |width: i32, height: i32, fade: &dyn Fn(i32, i32) -> f32| {
            piece(look.color, look.strength, width, height, fade)
        };
        let mut corners = Vec::new();
        for corner in [
            Corner::TopLeft,
            Corner::TopRight,
            Corner::BottomLeft,
            Corner::BottomRight,
        ] {
            for within in shown_round(corner, reach, drop, rounding) {
                let image = paint(within.size.width.0, within.size.height.0, &|x, y| {
                    let (x, y) = (within.origin.x.0 + x, within.origin.y.0 + y);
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
        let edge = reach - 1;
        let mut edges = vec![
            EdgePiece {
                edge: Edge::Top,
                from: DevicePixels(-reach),
                image: paint(TILE, reach, &|_, y| at(y)),
            },
            EdgePiece {
                edge: Edge::Bottom,
                from: DevicePixels(0),
                image: paint(TILE, reach, &|_, y| at(edge - y)),
            },
            EdgePiece {
                edge: Edge::Left,
                from: DevicePixels(-reach),
                image: paint(reach, TILE, &|x, _| at(x)),
            },
            EdgePiece {
                edge: Edge::Right,
                from: DevicePixels(0),
                image: paint(reach, TILE, &|x, _| at(edge - x)),
            },
        ];
        if drop > 0 {
            edges.push(EdgePiece {
                edge: Edge::Bottom,
                from: DevicePixels(-drop),
                image: paint(TILE, drop, &|_, y| at(edge + drop - y)),
            });
        }
        Self {
            scale,
            reach,
            drop,
            corners,
            edges,
            log,
        }
    }

    /// Paints the shadow of `card`, the card's bounds in the window, under where the card goes.
    pub(super) fn paint(&self, card: Bounds<Pixels>, window: &mut Window) {
        let scale = self.scale;
        // Whole device pixels, so each image pixel lands on one screen pixel.
        #[expect(clippy::cast_possible_truncation, reason = "window coordinates")]
        let device = |at: Pixels| DevicePixels((f32::from(at) * scale).round() as i32);
        let drop = DevicePixels(self.drop);
        let shadow = Bounds::from_corners(
            point(device(card.left()), device(card.top()) + drop),
            point(device(card.right()), device(card.bottom()) + drop),
        );
        let middle_x = DevicePixels(i32::midpoint(shadow.left().0, shadow.right().0));
        let middle_y = DevicePixels(i32::midpoint(shadow.top().0, shadow.bottom().0));
        let reach = DevicePixels(self.reach);
        for piece in &self.corners {
            let (x, left, right) = if piece.corner.card_left() {
                (shadow.right() - reach, middle_x, shadow.right() + reach)
            } else {
                (shadow.left() - reach, shadow.left() - reach, middle_x)
            };
            let (y, top, bottom) = if piece.corner.card_above() {
                (shadow.bottom() - reach, middle_y, shadow.bottom() + reach)
            } else {
                (shadow.top() - reach, shadow.top() - reach, middle_y)
            };
            let shown = Bounds::from_corners(point(left, top), point(right, bottom));
            self.paint_piece(&piece.image, piece.within + point(x, y), shown, window);
        }
        for piece in &self.edges {
            let (mut along, end) = match piece.edge {
                Edge::Top | Edge::Bottom => (shadow.left() + reach, shadow.right() - reach),
                Edge::Left | Edge::Right => (shadow.top() + reach, shadow.bottom() - reach),
            };
            while along < end {
                let origin = match piece.edge {
                    Edge::Top => point(along, shadow.top() + piece.from),
                    Edge::Bottom => point(along, shadow.bottom() + piece.from),
                    Edge::Left => point(shadow.left() + piece.from, along),
                    Edge::Right => point(shadow.right() + piece.from, along),
                };
                let whole = Bounds::new(origin, piece.image.size(0));
                let shown = match piece.edge {
                    Edge::Top | Edge::Bottom => {
                        Bounds::from_corners(origin, point(end, whole.bottom()))
                    }
                    Edge::Left | Edge::Right => {
                        Bounds::from_corners(origin, point(whole.right(), end))
                    }
                };
                self.paint_piece(&piece.image, whole, shown, window);
                along += DevicePixels(TILE);
            }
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
            (self.log)("shadow not_painted");
        }
    }
}

/// The parts of the square of twice `reach` round `corner` that the card leaves showing, in
/// device pixels from the square's top left: the three quarters outside the shadow, and of the
/// quarter inside it, the rows the shadow falls past the card by `drop` and the round of the
/// card's corner.
fn shown_round(corner: Corner, reach: i32, drop: i32, rounding: i32) -> Vec<Bounds<DevicePixels>> {
    let (reach, drop, rounding) = (
        DevicePixels(reach),
        DevicePixels(drop),
        DevicePixels(rounding),
    );
    let zero = DevicePixels(0);
    let mut shown = Vec::new();
    for (right, below) in [(false, false), (true, false), (false, true), (true, true)] {
        if right == corner.card_left() || below == corner.card_above() {
            let (x, y) = (
                if right { reach } else { zero },
                if below { reach } else { zero },
            );
            shown.push(Bounds::new(point(x, y), size(reach, reach)));
        }
    }
    let inside_x = if corner.card_left() { zero } else { reach };
    let round_x = if corner.card_left() {
        reach - rounding
    } else {
        reach
    };
    if corner.card_above() {
        shown.push(Bounds::new(
            point(inside_x, reach - drop),
            size(reach, drop),
        ));
        let round_y = reach - drop - rounding;
        shown.push(Bounds::new(
            point(round_x, round_y),
            size(rounding, rounding),
        ));
    } else {
        shown.push(Bounds::new(
            point(round_x, reach),
            size(rounding, rounding - drop),
        ));
    }
    shown.retain(|part| !part.is_empty());
    shown
}

/// An image of `color` whose opacity at each pixel is `strength` times `fade`, rounded to 8 bits
/// with noise so a slow fade shows no flat bands.
fn piece(
    color: Color,
    strength: f32,
    width: i32,
    height: i32,
    fade: &dyn Fn(i32, i32) -> f32,
) -> Arc<RenderImage> {
    let side = |length: i32| u32::try_from(length).expect("a piece is never of negative size");
    let mut buffer = image::RgbaImage::new(side(width), side(height));
    for (x, y, pixel) in buffer.enumerate_pixels_mut() {
        #[expect(clippy::cast_possible_wrap, reason = "a piece is a few hundred pixels")]
        let level = strength * fade(x as i32, y as i32) * 255.0;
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
