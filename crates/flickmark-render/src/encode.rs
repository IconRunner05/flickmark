use std::io::Write;

use flickmark_core::RgbaImage;
use image::ExtendedColorType;
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;

use crate::{Error, Flattened};

/// The encodings an export can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    /// Quality 90, over white.
    Jpeg,
    /// Opaque, over white.
    Bmp,
    /// A packed `CF_DIBV5`: the bitmap a BMP file holds, without the file header; opaque,
    /// over white, since many programs read it as `CF_DIB` and ignore its alpha.
    ClipboardBitmap,
}

/// `flattened` encoded as `format`. Copy and save encode through here, so they export only
/// what [`crate::flatten`] made.
///
/// # Errors
///
/// [`Error::Encode`] if the encoder fails, and [`Error::TooLarge`] if the image is too large
/// for a bitmap header.
pub fn encode(flattened: &Flattened, format: Format) -> Result<Vec<u8>, Error> {
    let image = flattened.image();
    let mut bytes = Vec::new();
    let (width, height, pixels) = (image.width(), image.height(), image.pixels());
    match format {
        Format::Png => {
            let mut output = PngOutput(bytes);
            PngEncoder::new(&mut output)
                .write_image(pixels, width, height, ExtendedColorType::Rgba8)
                .map_err(Error::Encode)?;
            bytes = output.0;
        }
        Format::Jpeg => {
            let rgb: Vec<u8> = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&pixel| over_white(pixel))
                .collect();
            JpegEncoder::new_with_quality(&mut bytes, 90)
                .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
                .map_err(Error::Encode)?;
        }
        Format::Bmp => {
            let too_large = || Error::TooLarge { width, height };
            let file_size = u32::try_from(pixels.len())
                .ok()
                .and_then(|length| length.checked_add(FILE_HEADER_SIZE + INFO_HEADER_SIZE))
                .ok_or_else(too_large)?;
            bytes.reserve_exact(file_size as usize);
            bytes.extend(b"BM");
            bytes.extend(file_size.to_le_bytes());
            bytes.extend([0; 4]);
            bytes.extend((FILE_HEADER_SIZE + INFO_HEADER_SIZE).to_le_bytes());
            clipboard_bitmap(image, &mut bytes)?;
        }
        Format::ClipboardBitmap => {
            bytes.reserve_exact(INFO_HEADER_SIZE as usize + pixels.len());
            clipboard_bitmap(image, &mut bytes)?;
        }
    }
    Ok(bytes)
}

/// A PNG as the encoder writes it, grown to each write's size rather than doubled.
///
/// The encoder compresses the whole image first and then writes it in one call, followed by
/// its chunk's CRC and the end chunk. Room for those 16 bytes, kept at every growth, makes the
/// compressed image the output's one large allocation, where doubling would make a second
/// twice its size for the CRC.
struct PngOutput(Vec<u8>);

const PNG_TRAILER: usize = 16;

impl Write for PngOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.capacity() - self.0.len() < bytes.len() {
            self.0.reserve_exact(bytes.len() + PNG_TRAILER);
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const FILE_HEADER_SIZE: u32 = 14;
const INFO_HEADER_SIZE: u32 = 124;
const BI_BITFIELDS: u32 = 3;
const LCS_SRGB: u32 = u32::from_be_bytes(*b"sRGB");
const LCS_GM_IMAGES: u32 = 4;

/// Appends to `bytes` a BITMAPV5HEADER, then 32-bit BGRA rows bottom-up, every pixel opaque.
/// Layout: <https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-bitmapv5header>
fn clipboard_bitmap(image: &RgbaImage, bytes: &mut Vec<u8>) -> Result<(), Error> {
    let too_large = || Error::TooLarge {
        width: image.width(),
        height: image.height(),
    };
    let width = i32::try_from(image.width()).map_err(|_| too_large())?;
    let height = i32::try_from(image.height()).map_err(|_| too_large())?;
    let image_size = u32::try_from(image.pixels().len()).map_err(|_| too_large())?;

    bytes.extend(INFO_HEADER_SIZE.to_le_bytes());
    bytes.extend(width.to_le_bytes());
    bytes.extend(height.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(32_u16.to_le_bytes());
    bytes.extend(BI_BITFIELDS.to_le_bytes());
    bytes.extend(image_size.to_le_bytes());
    bytes.extend([0; 16]);
    for mask in [0x00FF_0000_u32, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000] {
        bytes.extend(mask.to_le_bytes());
    }
    bytes.extend(LCS_SRGB.to_le_bytes());
    bytes.extend([0; 36 + 12]);
    bytes.extend(LCS_GM_IMAGES.to_le_bytes());
    bytes.extend([0; 12]);

    let row_length = image.width() as usize * 4;
    for row in image.pixels().chunks_exact(row_length).rev() {
        for &pixel in row.as_chunks::<4>().0 {
            let [r, g, b] = over_white(pixel);
            bytes.extend([b, g, r, 255]);
        }
    }
    Ok(())
}

/// A straight RGBA pixel laid over opaque white.
fn over_white([r, g, b, a]: [u8; 4]) -> [u8; 3] {
    if a == u8::MAX {
        return [r, g, b];
    }
    let mix = |channel: u8| {
        let lit = u16::from(channel) * u16::from(a) + 255 * (255 - u16::from(a));
        u8::try_from((lit + 127) / 255).expect("a mix of two bytes is at most 255")
    };
    [mix(r), mix(g), mix(b)]
}

#[cfg(test)]
mod tests {
    use image::ImageFormat;

    use super::*;

    /// 3 by 2, every pixel different and none fully opaque, so a flip, a channel swap or a
    /// dropped alpha shows.
    fn sample() -> RgbaImage {
        let pixels = (0..6_u8)
            .flat_map(|index| [index * 40, 255 - index * 30, index * 7, 100 + index * 20])
            .collect();
        RgbaImage::new(3, 2, pixels).unwrap()
    }

    fn decoded(bytes: &[u8], format: ImageFormat) -> image::RgbaImage {
        image::load_from_memory_with_format(bytes, format)
            .unwrap()
            .into_rgba8()
    }

    /// 64 by 48 with no two rows alike, so the compressed image is well past the header.
    fn busy() -> RgbaImage {
        let pixels = (0..48_u8)
            .flat_map(|row| {
                (0..64_u8).flat_map(move |column| {
                    [row.wrapping_mul(column).wrapping_mul(97), row, column, 255]
                })
            })
            .collect();
        RgbaImage::new(64, 48, pixels).unwrap()
    }

    #[test]
    fn png_is_the_image_crates_own_encoding_in_an_output_of_exactly_its_size() {
        let image = busy();
        let mut plain = Vec::new();
        PngEncoder::new(&mut plain)
            .write_image(image.pixels(), 64, 48, ExtendedColorType::Rgba8)
            .unwrap();
        let png = encode(&Flattened::fixture(image), Format::Png).unwrap();
        assert_eq!(png, plain, "the same bytes as the image crate writes");
        assert_eq!(png.capacity(), png.len(), "no room left over from doubling");
    }

    #[test]
    fn the_png_output_takes_the_crc_and_end_chunk_after_the_image_without_growing() {
        let mut output = PngOutput(Vec::new());
        output.write_all(&[0; 8]).unwrap();
        output.write_all(&[1; 4096]).unwrap();
        let grown = (output.0.as_ptr(), output.0.capacity());
        output.write_all(&[2; 4]).unwrap();
        output.write_all(&[3; 12]).unwrap();
        assert_eq!((output.0.as_ptr(), output.0.capacity()), grown);
    }

    #[test]
    fn png_keeps_every_pixel() {
        let image = sample();
        let png = encode(&Flattened::fixture(image.clone()), Format::Png).unwrap();
        assert_eq!(decoded(&png, ImageFormat::Png).as_raw(), image.pixels());
    }

    #[test]
    fn the_clipboard_bitmap_is_a_bmp_file_less_its_file_header() {
        let image = sample();
        let bitmap = encode(&Flattened::fixture(image.clone()), Format::ClipboardBitmap).unwrap();
        let file = encode(&Flattened::fixture(image.clone()), Format::Bmp).unwrap();
        assert_eq!(&file[..2], b"BM");
        assert_eq!(file[2..6], u32::try_from(file.len()).unwrap().to_le_bytes());
        assert_eq!(file[10..14], (14_u32 + 124).to_le_bytes());
        assert_eq!(file[14..], bitmap);
    }

    #[test]
    fn the_clipboard_bitmap_is_a_v5_header_then_bottom_up_opaque_bgra() {
        let top = [200, 10, 20, 255];
        let bottom = [1, 2, 3, 255];
        let image = RgbaImage::new(1, 2, [top, bottom].concat()).unwrap();
        let bitmap = encode(&Flattened::fixture(image.clone()), Format::ClipboardBitmap).unwrap();

        let field =
            |offset: usize| u32::from_le_bytes(bitmap[offset..offset + 4].try_into().unwrap());
        assert_eq!(field(0), 124, "bV5Size");
        assert_eq!(field(4), 1, "bV5Width");
        assert_eq!(field(8), 2, "bV5Height, positive: bottom-up");
        assert_eq!(bitmap[12..16], [1, 0, 32, 0], "bV5Planes, bV5BitCount");
        assert_eq!(field(16), 3, "bV5Compression BI_BITFIELDS");
        assert_eq!(field(20), 8, "bV5SizeImage");
        assert_eq!(
            [field(40), field(44), field(48), field(52)],
            [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000],
            "red, green, blue and alpha masks"
        );
        assert_eq!(field(56), 0x7352_4742, "bV5CSType LCS_sRGB");
        assert_eq!(field(108), 4, "bV5Intent LCS_GM_IMAGES");
        assert_eq!(
            bitmap[124..],
            [3, 2, 1, 255, 20, 10, 200, 255],
            "bottom row first, BGRA"
        );
    }

    #[test]
    fn bmp_keeps_every_opaque_pixel() {
        let pixels = sample()
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, _]| [r, g, b, 255])
            .collect();
        let image = RgbaImage::new(3, 2, pixels).unwrap();
        let file = encode(&Flattened::fixture(image.clone()), Format::Bmp).unwrap();
        assert_eq!(decoded(&file, ImageFormat::Bmp).as_raw(), image.pixels());
    }

    #[test]
    fn formats_without_alpha_lay_a_translucent_pixel_over_white_and_png_keeps_it() {
        let shadow = [0, 0, 0, 64];
        let image = RgbaImage::new(16, 16, shadow.repeat(256)).unwrap();
        let flattened = Flattened::fixture(image);
        let grey = [191, 191, 191, 255];
        for format in [Format::Bmp, Format::Jpeg] {
            let bytes = encode(&flattened, format).unwrap();
            let kind = if format == Format::Bmp {
                ImageFormat::Bmp
            } else {
                ImageFormat::Jpeg
            };
            let first = decoded(&bytes, kind).get_pixel(0, 0).0;
            assert!(
                first
                    .iter()
                    .zip(grey)
                    .all(|(got, want)| got.abs_diff(want) <= 2),
                "{format:?} {first:?}"
            );
        }
        let bitmap = encode(&flattened, Format::ClipboardBitmap).unwrap();
        assert_eq!(bitmap[124..128], grey);
        let png = encode(&flattened, Format::Png).unwrap();
        assert_eq!(decoded(&png, ImageFormat::Png).get_pixel(0, 0).0, shadow);
    }

    #[test]
    fn jpeg_keeps_the_size() {
        let jpeg = encode(&Flattened::fixture(sample()), Format::Jpeg).unwrap();
        assert_eq!(decoded(&jpeg, ImageFormat::Jpeg).dimensions(), (3, 2));
    }
}
