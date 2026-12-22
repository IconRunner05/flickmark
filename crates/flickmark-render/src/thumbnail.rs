use flickmark_core::RgbaImage;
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
    let (width, height) = fitted(image.width(), image.height(), max_width, max_height);
    let scaled = imageops::thumbnail(&buffer(image), width, height);
    RgbaImage::new(width, height, scaled.into_raw()).map_err(Error::Output)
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
pub fn frosted(image: &RgbaImage, max_side: u32) -> Result<RgbaImage, Error> {
    let small = thumbnail(image, max_side, max_side)?;
    let (width, height) = (small.width() as usize, small.height() as usize);
    let mut pixels: Vec<[u8; 4]> = small.pixels().as_chunks::<4>().0.to_vec();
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
    RgbaImage::new(small.width(), small.height(), pixels.concat()).map_err(Error::Output)
}

/// `image`'s pixels as the `image` crate reads them, without a copy.
fn buffer(image: &RgbaImage) -> ImageBuffer<Rgba<u8>, &[u8]> {
    ImageBuffer::from_raw(image.width(), image.height(), image.pixels())
        .expect("an RgbaImage holds width * height * 4 bytes")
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
        let glass = frosted(&checkerboard(2000, 1000), 64).unwrap();
        assert_eq!((glass.width(), glass.height()), (64, 32));
        let stripes: Vec<u8> = (0..256 * 256)
            .flat_map(|index| {
                let level = if (index % 256) / 8 % 2 == 0 { 0 } else { 255 };
                [level, level, level, 255]
            })
            .collect();
        let glass = frosted(&RgbaImage::new(256, 256, stripes).unwrap(), 64).unwrap();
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
