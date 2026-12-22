use flickmark_core::{Base, RgbaImage};
use image::{ImageBuffer, Rgba, imageops};

use crate::Error;
use crate::redact::box_blur;

/// `image` scaled to fit within `max_width` by `max_height` pixels with its aspect
/// kept, each pixel the average of the area it covers, so text stays legible. An image that
/// already fits is returned at its own size, never enlarged.
///
/// # Errors
///
/// [`Error::Output`] if the scaled pixels do not form an image.
pub fn thumbnail(image: &RgbaImage, max_width: u32, max_height: u32) -> Result<RgbaImage, Error> {
    let (width, height, scaled) = scaled(
        image.width(),
        image.height(),
        image.pixels(),
        max_width,
        max_height,
    );
    RgbaImage::new(width, height, scaled).map_err(Error::Output)
}

/// `pixels`, a `width` by `height` image, scaled as [`thumbnail`] scales it: the new size and
/// pixels, each channel kept where it was, whatever their order.
fn scaled(
    width: u32,
    height: u32,
    pixels: &[u8],
    max_width: u32,
    max_height: u32,
) -> (u32, u32, Vec<u8>) {
    let buffer = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, pixels)
        .expect("an image holds width * height * 4 bytes");
    let (to_width, to_height) = fitted(width, height, max_width, max_height);
    let scaled = imageops::thumbnail(&buffer, to_width, to_height);
    (to_width, to_height, scaled.into_raw())
}

/// How far [`frosted`] spreads each pixel, in pixels of its smaller image, per box pass.
const FROST_RADIUS: usize = 2;
/// Three box passes come close to a Gaussian.
const FROST_PASSES: usize = 3;

/// `image` scaled to fit within `max_side` pixels square, as [`thumbnail`] scales it, then
/// blurred so that nothing in it is legible: the glass a panel floats on over the capture.
///
/// # Errors
///
/// [`Error::Output`] if the scaled pixels do not form an image.
pub fn frosted(image: &Base, max_side: u32) -> Result<RgbaImage, Error> {
    let (small_width, small_height, small) = scaled(
        image.width(),
        image.height(),
        image.pixels(),
        max_side,
        max_side,
    );
    let (width, height) = (small_width as usize, small_height as usize);
    let mut pixels: Vec<[u8; 4]> = small
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&pixel| image.rgba(pixel))
        .collect();
    for _ in 0..FROST_PASSES {
        for row in pixels.chunks_exact_mut(width) {
            row.copy_from_slice(&box_blur(row, FROST_RADIUS));
        }
        for x in 0..width {
            let column: Vec<_> = (0..height).map(|y| pixels[y * width + x]).collect();
            for (y, pixel) in box_blur(&column, FROST_RADIUS).into_iter().enumerate() {
                pixels[y * width + x] = pixel;
            }
        }
    }
    RgbaImage::new(small_width, small_height, pixels.concat()).map_err(Error::Output)
}

/// The largest size within `max_width` by `max_height`, and no larger than `width` by `height`,
/// that keeps their aspect, each side at least 1.
fn fitted(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let scale = (f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height))
        .min(1.0);
    let side = |length: u32| {
        // The product is at most `length`, a u32, and rounds to at least 1.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let scaled = (f64::from(length) * scale).round() as u32;
        scaled.max(1)
    };
    (side(width), side(height))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn checkerboard(width: u32, height: u32) -> RgbaImage {
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| if (x + y) % 2 == 0 { 0 } else { 255 }))
            .flat_map(|level| [level, level, level, 255])
            .collect();
        RgbaImage::new(width, height, pixels).unwrap()
    }

    #[test]
    fn a_thumbnail_fits_its_box_keeping_the_aspect_and_never_grows() {
        let wide = thumbnail(&checkerboard(400, 100), 200, 200).unwrap();
        assert_eq!((wide.width(), wide.height()), (200, 50));
        let tall = thumbnail(&checkerboard(100, 400), 200, 200).unwrap();
        assert_eq!((tall.width(), tall.height()), (50, 200));
        let small = thumbnail(&checkerboard(30, 20), 200, 200).unwrap();
        assert_eq!((small.width(), small.height()), (30, 20));
        let sliver = thumbnail(&checkerboard(4000, 1), 200, 200).unwrap();
        assert_eq!((sliver.width(), sliver.height()), (200, 1));
    }

    #[test]
    fn frosted_glass_is_small_and_leaves_no_detail() {
        let glass = frosted(&Base::from(Arc::new(checkerboard(2000, 1000))), 64).unwrap();
        assert_eq!((glass.width(), glass.height()), (64, 32));
        let stripes: Vec<u8> = (0..256 * 256)
            .flat_map(|index| {
                let level = if (index % 256) / 8 % 2 == 0 { 0 } else { 255 };
                [level, level, level, 255]
            })
            .collect();
        let stripes = RgbaImage::new(256, 256, stripes).unwrap();
        let glass = frosted(&Base::from(Arc::new(stripes)), 64).unwrap();
        let rows = glass.pixels().as_chunks::<4>().0.as_chunks::<64>().0;
        // The edge pixel repeats past the side, so only the inside is grey all through.
        for pixel in rows.iter().flat_map(|row| &row[8..56]) {
            assert!(
                (112..=144).contains(&pixel[0]),
                "8 px stripes blur to near grey, not {pixel:?}"
            );
        }
    }

    #[test]
    fn each_thumbnail_pixel_averages_the_area_it_covers() {
        let halved = thumbnail(&checkerboard(64, 64), 32, 32).unwrap();
        for pixel in halved.pixels().as_chunks::<4>().0 {
            assert!(
                (126..=129).contains(&pixel[0]) && pixel[3] == 255,
                "a 2x2 checker cell averages to mid grey, not {pixel:?}"
            );
        }
    }
}
