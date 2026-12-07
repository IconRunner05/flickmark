use flickmark_core::{RectF, RgbaImage};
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

/// `area` of `image`, in its pixels, scaled to `width` by `height` with bilinear sampling; past
/// the image's edge the edge pixel repeats.
///
/// # Errors
///
/// [`Error::Output`] if the sampled pixels do not form an image.
pub fn resampled(
    image: &RgbaImage,
    area: RectF,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Error> {
    let (width, height) = (width.max(1), height.max(1));
    let columns = samples(area.x, area.width, width, image.width());
    let rows = samples(area.y, area.height, height, image.height());
    let source = image.pixels().as_chunks::<4>().0;
    let stride = image.width() as usize;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for &(top, bottom, down) in &rows {
        for &(left, right, across) in &columns {
            let at = |x: usize, y: usize| source[y * stride + x];
            let (a, b, c, d) = (
                at(left, top),
                at(right, top),
                at(left, bottom),
                at(right, bottom),
            );
            pixels.extend((0..4).map(|channel| {
                let upper = f32::from(a[channel]) * (1.0 - across) + f32::from(b[channel]) * across;
                let lower = f32::from(c[channel]) * (1.0 - across) + f32::from(d[channel]) * across;
                // A blend of bytes stays within 0..=255.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let blended = (upper * (1.0 - down) + lower * down).round() as u8;
                blended
            }));
        }
    }
    RgbaImage::new(width, height, pixels).map_err(Error::Output)
}

/// For each of `count` samples across `length` pixels from `start`, the two source pixels it
/// lies between, within `0..side`, and how far it is towards the second.
fn samples(start: f32, length: f32, count: u32, side: u32) -> Vec<(usize, usize, f32)> {
    #[expect(clippy::cast_precision_loss, reason = "image sides are far below 2^24")]
    let last = side.saturating_sub(1) as f32;
    (0..count)
        .map(|index| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "sample counts are far below 2^24"
            )]
            let at = (start + (index as f32 + 0.5) * length / count as f32 - 0.5).clamp(0.0, last);
            // `at` is clamped into the image, so its floor is a pixel index.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let first = at.floor() as usize;
            let second = (first + 1).min(side.saturating_sub(1) as usize);
            (first, second, at - at.floor())
        })
        .collect()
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
    fn a_resampled_area_maps_its_corners_to_the_image_and_repeats_the_edge() {
        let pixels = [[0, 0, 0, 255], [255, 255, 255, 255]].concat();
        let image = RgbaImage::new(2, 1, pixels).unwrap();
        let whole = RectF {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        };
        let scaled = resampled(&image, whole, 4, 1).unwrap();
        let levels: Vec<u8> = scaled
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect();
        assert_eq!(levels.first(), Some(&0));
        assert_eq!(levels.last(), Some(&255));
        assert!(
            levels.windows(2).all(|pair| pair[0] <= pair[1]),
            "{levels:?}"
        );
        let past = RectF { x: 5.0, ..whole };
        let edge = resampled(&image, past, 3, 2).unwrap();
        assert!(edge.pixels().as_chunks::<4>().0.iter().all(|p| p[0] == 255));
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
