use std::ops::Range;
use std::sync::Arc;

use crate::document::{Color, PointF};

/// Refuses a size with no pixel, or `len` bytes that are not four for each pixel.
fn holds_pixels(width: u32, height: u32, len: usize) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::ZeroSize { width, height });
    }
    if len as u128 != u128::from(width) * u128::from(height) * 4 {
        return Err(ImageError::PixelCountMismatch { width, height, len });
    }
    Ok(())
}

/// Row-major pixels, four bytes each in R, G, B, A order, straight alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Why [`RgbaImage::new`] refused its pixels.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("an image needs at least one pixel, but it is {width}x{height}")]
    ZeroSize { width: u32, height: u32 },
    #[error("a {width}x{height} image needs {width}*{height}*4 bytes, but {len} were given")]
    PixelCountMismatch { width: u32, height: u32, len: usize },
}

impl RgbaImage {
    /// Takes `pixels` as the image's RGBA bytes.
    ///
    /// # Errors
    ///
    /// [`ImageError::ZeroSize`] if `width` or `height` is 0;
    /// [`ImageError::PixelCountMismatch`] unless `pixels` holds exactly `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, ImageError> {
        holds_pixels(width, height, pixels.len())?;
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Width in physical pixels, at least 1.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in physical pixels, at least 1.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixels, `width * height * 4` bytes.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The pixels, `width * height * 4` bytes, given back.
    #[must_use]
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }
}

/// Row-major pixels, four bytes each in B, G, R, A order, straight alpha: the order Windows
/// captures and GPUI uploads in.
#[derive(Clone)]
pub struct BgraImage {
    width: u32,
    height: u32,
    /// Held through `AsRef` because core cannot name GPUI's image, which owns these bytes.
    pixels: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

impl BgraImage {
    /// Takes `pixels` as the image's BGRA bytes.
    ///
    /// # Errors
    ///
    /// As [`RgbaImage::new`] refuses a size and a byte count.
    pub fn new(
        width: u32,
        height: u32,
        pixels: Arc<dyn AsRef<[u8]> + Send + Sync>,
    ) -> Result<Self, ImageError> {
        holds_pixels(width, height, (*pixels).as_ref().len())?;
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    fn pixels(&self) -> &[u8] {
        (*self.pixels).as_ref()
    }
}

impl std::fmt::Debug for BgraImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BgraImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl PartialEq for BgraImage {
    fn eq(&self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height) && self.pixels() == other.pixels()
    }
}

/// The capture a document is drawn on, held in the byte order it came in.
#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    Rgba(Arc<RgbaImage>),
    Bgra(BgraImage),
}

impl From<Arc<RgbaImage>> for Base {
    fn from(image: Arc<RgbaImage>) -> Self {
        Self::Rgba(image)
    }
}

impl Base {
    /// Width in physical pixels, at least 1.
    #[must_use]
    pub fn width(&self) -> u32 {
        match self {
            Self::Rgba(image) => image.width,
            Self::Bgra(image) => image.width,
        }
    }

    /// Height in physical pixels, at least 1.
    #[must_use]
    pub fn height(&self) -> u32 {
        match self {
            Self::Rgba(image) => image.height,
            Self::Bgra(image) => image.height,
        }
    }

    /// The pixels in the base's own byte order, `width * height * 4` bytes; [`Self::rgba`]
    /// reads one.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        match self {
            Self::Rgba(image) => image.pixels(),
            Self::Bgra(image) => image.pixels(),
        }
    }

    /// `pixel`, four bytes of [`Self::pixels`], in R, G, B, A order.
    #[must_use]
    pub fn rgba(&self, pixel: [u8; 4]) -> [u8; 4] {
        match self {
            Self::Rgba(_) => pixel,
            Self::Bgra(_) => {
                let [b, g, r, a] = pixel;
                [r, g, b, a]
            }
        }
    }

    /// The pixels in `columns` of `rows`, in R, G, B, A order, row by row.
    #[must_use]
    pub fn rgba_pixels(&self, columns: Range<u32>, rows: Range<u32>) -> Vec<u8> {
        let stride = self.width() as usize;
        let (start, end) = (columns.start as usize, columns.end as usize);
        let pixels = self.pixels().as_chunks::<4>().0;
        let mut copied = Vec::with_capacity((end - start) * rows.len() * 4);
        for y in rows {
            let row = &pixels[y as usize * stride..][start..end];
            match self {
                Self::Rgba(_) => copied.extend_from_slice(row.as_flattened()),
                Self::Bgra(_) => copied.extend(row.iter().flat_map(|&pixel| self.rgba(pixel))),
            }
        }
        copied
    }

    /// Whether every pixel is opaque, so nothing behind the image shows through it.
    #[must_use]
    pub fn is_opaque(&self) -> bool {
        self.pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&[.., alpha]| alpha == u8::MAX)
    }

    /// The colour of the pixel under `at`, opaque, or `None` where `at` is off the image
    /// (the picker's "From image").
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "image sides are far below 2^24, and only a value from 0 up to a side is cast"
    )]
    pub fn color_at(&self, at: PointF) -> Option<Color> {
        let inside = |value: f32, extent: u32| {
            (value >= 0.0 && value < extent as f32).then(|| value.floor() as usize)
        };
        let column = inside(at.x, self.width())?;
        let row = inside(at.y, self.height())?;
        let [r, g, b, _] =
            self.rgba(self.pixels().as_chunks::<4>().0[row * self.width() as usize + column]);
        Some(Color { r, g, b, a: 255 })
    }

    /// The average colour of a grid of 64 by 64 pixels spread evenly over the image, opaque, so
    /// its cost does not grow with the image.
    ///
    /// # Panics
    ///
    /// Never: an average of bytes is a byte.
    #[must_use]
    pub fn average_color(&self) -> Color {
        let grid = AVERAGE_GRID as usize;
        let at = |cell: usize, side: u32| (2 * cell + 1) * side as usize / (2 * grid);
        let width = self.width() as usize;
        let mut sums = [0u64; 4];
        for row in 0..grid {
            let y = at(row, self.height());
            for column in 0..grid {
                let start = (y * width + at(column, self.width())) * 4;
                for (sum, &channel) in sums.iter_mut().zip(&self.pixels()[start..start + 4]) {
                    *sum += u64::from(channel);
                }
            }
        }
        let samples = u64::from(AVERAGE_GRID * AVERAGE_GRID);
        let [r, g, b, _] = self.rgba(sums.map(|sum| {
            u8::try_from((sum + samples / 2) / samples).expect("an average of bytes is a byte")
        }));
        Color { r, g, b, a: 255 }
    }
}

/// How many rows and columns of pixels [`Base::average_color`] samples.
const AVERAGE_GRID: u32 = 64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_image_keeps_pixels_that_match_its_size() {
        let image = RgbaImage::new(2, 3, vec![7; 24]).unwrap();
        assert_eq!((image.width(), image.height()), (2, 3));
        assert_eq!(image.pixels(), &[7; 24]);
    }

    #[test]
    fn rgba_image_rejects_pixels_that_do_not_match_its_size() {
        assert_eq!(
            RgbaImage::new(2, 3, vec![0; 23]),
            Err(ImageError::PixelCountMismatch {
                width: 2,
                height: 3,
                len: 23
            })
        );
    }

    #[test]
    fn the_average_colour_weighs_every_part_of_the_image_alike() {
        let pixel = |r, g, b| [r, g, b, 255];
        let halves = |width: u32, height: u32| {
            let pixels = (0..height)
                .flat_map(|_| {
                    (0..width).flat_map(move |x| {
                        if x < width / 2 {
                            pixel(200, 0, 40)
                        } else {
                            pixel(0, 100, 240)
                        }
                    })
                })
                .collect();
            Base::from(Arc::new(RgbaImage::new(width, height, pixels).unwrap()))
        };
        let purple = Color {
            r: 100,
            g: 50,
            b: 140,
            a: 255,
        };
        assert_eq!(halves(3840, 2160).average_color(), purple);
        assert_eq!(halves(2, 1).average_color(), purple);
        let one = Base::from(Arc::new(RgbaImage::new(1, 1, vec![9, 8, 7, 0]).unwrap()));
        assert_eq!(
            one.average_color(),
            Color {
                r: 9,
                g: 8,
                b: 7,
                a: 255
            }
        );
    }

    #[test]
    fn from_image_reads_the_pixel_under_the_point_and_nothing_off_the_image() {
        let pixels = vec![1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0, 10, 11, 12, 0];
        let image = Base::from(Arc::new(RgbaImage::new(2, 2, pixels).unwrap()));
        let at = |x, y| image.color_at(PointF { x, y });
        let color = |r, g, b| Some(Color { r, g, b, a: 255 });
        assert_eq!(at(0.0, 0.0), color(1, 2, 3));
        assert_eq!(at(1.9, 0.2), color(4, 5, 6));
        assert_eq!(at(0.5, 1.5), color(7, 8, 9));
        assert_eq!(at(1.0, 1.0), color(10, 11, 12));
        for (x, y) in [(-0.1, 0.0), (0.0, -0.1), (2.0, 0.0), (0.0, 2.0)] {
            assert_eq!(at(x, y), None, "{x},{y}");
        }
    }

    /// The same 2 by 1 picture, a red and a blue pixel half see-through, in each byte order.
    fn red_then_blue() -> [Base; 2] {
        let rgba = RgbaImage::new(2, 1, vec![200, 10, 20, 128, 30, 40, 250, 128]).unwrap();
        let bgra = BgraImage::new(2, 1, Arc::new(vec![20, 10, 200, 128, 250, 40, 30, 128]))
            .expect("2x1 BGRA");
        [Base::from(Arc::new(rgba)), Base::Bgra(bgra)]
    }

    #[test]
    fn a_bgra_base_reads_the_same_colours_as_the_rgba_one() {
        let [rgba, bgra] = red_then_blue();
        for at in [PointF { x: 0.0, y: 0.0 }, PointF { x: 1.0, y: 0.0 }] {
            assert_eq!(bgra.color_at(at), rgba.color_at(at), "{at:?}");
        }
        assert_eq!(
            bgra.color_at(PointF { x: 0.0, y: 0.0 }),
            Some(Color {
                r: 200,
                g: 10,
                b: 20,
                a: 255
            }),
            "the red pixel reads red"
        );
        assert_eq!(bgra.average_color(), rgba.average_color());
        assert_eq!(bgra.rgba_pixels(0..2, 0..1), rgba.pixels());
        assert_eq!(bgra.rgba_pixels(1..2, 0..1), [30, 40, 250, 128]);
        assert!(!bgra.is_opaque());
    }

    #[test]
    fn a_bgra_image_takes_only_four_bytes_for_each_pixel() {
        for len in [7, 9] {
            assert_eq!(
                BgraImage::new(2, 1, Arc::new(vec![0; len])),
                Err(ImageError::PixelCountMismatch {
                    width: 2,
                    height: 1,
                    len
                })
            );
        }
        assert_eq!(
            BgraImage::new(0, 1, Arc::new(Vec::new())),
            Err(ImageError::ZeroSize {
                width: 0,
                height: 1
            })
        );
    }

    #[test]
    fn rgba_image_rejects_a_zero_width_or_height() {
        for (width, height) in [(0, 0), (0, 3), (2, 0)] {
            assert_eq!(
                RgbaImage::new(width, height, Vec::new()),
                Err(ImageError::ZeroSize { width, height })
            );
        }
    }

    #[test]
    fn rgba_image_rejects_a_size_whose_byte_count_overflows() {
        assert!(RgbaImage::new(1 << 31, 1 << 31, Vec::new()).is_err());
    }
}
