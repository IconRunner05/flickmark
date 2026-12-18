use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, ID2D1Bitmap, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};

use crate::palette::Palette;
use crate::text::{Fonts, TextStyle};

/// Physical pixels each captured pixel becomes.
const ZOOM: i32 = 8;
/// Captured pixels across the loupe at 100%.
const CELLS: i32 = 17;
/// DIPs between the pointer and the loupe, and the caption's text size and the space above
/// and below its two lines.
const GAP: f32 = 24.0;
const CAPTION_TEXT: f32 = 12.0;
const CAPTION_PADDING: f32 = 5.0;

/// Captured pixels across the loupe at `scale`: odd, so one sits in the middle under the
/// pointer, and as many as keep the box in step with its caption's text.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a scale is a few times one and the cells a few dozen"
)]
fn cells(scale: f32) -> i32 {
    let half = ((CELLS / 2) as f32 * scale).round() as i32;
    2 * half + 1
}

/// The captured pixels the loupe shows for a pointer `at`: `cells` square around it, moved
/// inside `monitor` at its edges.
pub(crate) fn source(at: POINT, monitor: RECT, cells: i32) -> RECT {
    let left = (at.x - cells / 2).clamp(monitor.left, (monitor.right - cells).max(monitor.left));
    let top = (at.y - cells / 2).clamp(monitor.top, (monitor.bottom - cells).max(monitor.top));
    RECT {
        left,
        top,
        right: left + cells,
        bottom: top + cells,
    }
}

/// Where a box `width` x `height` goes for a pointer `at`: `gap` below and right of it,
/// flipped left or up where `monitor` has no room.
pub(crate) fn place(at: POINT, monitor: RECT, width: i32, height: i32, gap: i32) -> RECT {
    let left = if at.x + gap + width <= monitor.right {
        at.x + gap
    } else {
        at.x - gap - width
    };
    let top = if at.y + gap + height <= monitor.bottom {
        at.y + gap
    } else {
        at.y - gap - height
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// The pointer's desktop coordinates and, below them, the colour under it, from `bgra` rows
/// `width` pixels wide whose first pixel is at `origin`.
fn caption(bgra: &[u8], width: i32, origin: POINT, at: POINT) -> Option<[String; 2]> {
    let column = usize::try_from(at.x - origin.x).ok()?;
    let row = usize::try_from(at.y - origin.y).ok()?;
    let width = usize::try_from(width).ok()?;
    if column >= width {
        return None;
    }
    let pixel = bgra.get((row * width + column) * 4..)?.get(..3)?;
    Some([
        format!("{}, {}", at.x, at.y),
        format!("#{:02X}{:02X}{:02X}", pixel[2], pixel[1], pixel[0]),
    ])
}

/// The band under the zoomed pixels that holds the caption's two lines, each centred.
struct Caption {
    text: TextStyle,
    /// The height of one line of the text, in physical pixels.
    line: f32,
    padding: f32,
}

impl Caption {
    fn new(scale: f32) -> windows::core::Result<Self> {
        let text = Fonts::inter()?
            .text_style(CAPTION_TEXT * scale)?
            .centred()?;
        let line = text.line_height()?.ceil();
        Ok(Self {
            text,
            line,
            padding: (CAPTION_PADDING * scale).round(),
        })
    }

    /// The band's height: the two lines with the same space above and below them.
    fn height(&self) -> f32 {
        2.0 * (self.line + self.padding)
    }

    /// Where each line goes in a band whose top left is `left`, `top` and which is `width`
    /// wide.
    fn rows(&self, left: f32, top: f32, width: f32) -> [D2D_RECT_F; 2] {
        [0.0, 1.0].map(|row| {
            let top = top + self.padding + row * self.line;
            D2D_RECT_F {
                left,
                top,
                right: left + width,
                bottom: top + self.line,
            }
        })
    }
}

/// What one monitor's surface keeps to draw the loupe: its frozen pixels, for the colour.
pub(crate) struct Paint {
    bgra: Vec<u8>,
    monitor: RECT,
    scale: f32,
    cells: i32,
    caption: Caption,
    material: ID2D1SolidColorBrush,
    grid: ID2D1SolidColorBrush,
    label: ID2D1SolidColorBrush,
    accent: ID2D1SolidColorBrush,
}

impl Paint {
    /// The loupe's paint for a surface drawn by `target` over `monitor`, whose frozen pixels
    /// are `bgra`, at `scale` physical pixels per DIP, in `palette`.
    pub(crate) fn new(
        target: &ID2D1RenderTarget,
        bgra: Vec<u8>,
        monitor: RECT,
        scale: f32,
        palette: &Palette,
    ) -> windows::core::Result<Self> {
        // SAFETY: each colour lives in `palette`, which outlives its call.
        let brush = |colour| unsafe { target.CreateSolidColorBrush(colour, None) };
        Ok(Self {
            bgra,
            monitor,
            scale,
            cells: cells(scale),
            caption: Caption::new(scale)?,
            material: brush(&raw const palette.material)?,
            grid: brush(&raw const palette.hairline)?,
            label: brush(&raw const palette.label)?,
            accent: brush(&raw const palette.accent)?,
        })
    }

    /// Draws the loupe for a pointer `at` from `frozen` with `target`, shifted by `origin`
    /// into its pixels, if the pointer is on this monitor.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "the loupe is a few hundred pixels and screen coordinates fit in f32"
    )]
    pub(crate) fn draw(&self, target: &ID2D1RenderTarget, frozen: &ID2D1Bitmap, at: POINT) {
        let origin = POINT {
            x: self.monitor.left,
            y: self.monitor.top,
        };
        let Some(caption) = caption(
            &self.bgra,
            self.monitor.right - self.monitor.left,
            origin,
            at,
        ) else {
            return;
        };
        let (cells, size) = (self.cells, ZOOM * self.cells);
        let band_height = self.caption.height() as i32;
        let gap = (GAP * self.scale).round() as i32;
        let whole = place(at, self.monitor, size, size + band_height, gap);
        let local = |x: i32, y: i32| ((x - origin.x) as f32, (y - origin.y) as f32);
        let (left, top) = local(whole.left, whole.top);
        let zoomed = D2D_RECT_F {
            left,
            top,
            right: left + size as f32,
            bottom: top + size as f32,
        };
        let shown = source(at, self.monitor, cells);
        let (source_left, source_top) = local(shown.left, shown.top);
        let from = D2D_RECT_F {
            left: source_left,
            top: source_top,
            right: source_left + cells as f32,
            bottom: source_top + cells as f32,
        };
        let under = D2D_RECT_F {
            left: zoomed.left + ((at.x - shown.left) * ZOOM) as f32,
            top: zoomed.top + ((at.y - shown.top) * ZOOM) as f32,
            right: zoomed.left + ((at.x - shown.left + 1) * ZOOM) as f32,
            bottom: zoomed.top + ((at.y - shown.top + 1) * ZOOM) as f32,
        };
        let band = D2D_RECT_F {
            left: zoomed.left,
            top: zoomed.bottom,
            right: zoomed.right,
            bottom: zoomed.bottom + band_height as f32,
        };
        // SAFETY: the target, bitmap and brushes live for this call.
        unsafe {
            target.DrawBitmap(
                frozen,
                Some(&raw const zoomed),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                Some(&raw const from),
            );
            for line in 1..cells {
                let offset = (line * ZOOM) as f32;
                let column = D2D_RECT_F {
                    left: zoomed.left + offset,
                    right: zoomed.left + offset + 1.0,
                    ..zoomed
                };
                let row = D2D_RECT_F {
                    top: zoomed.top + offset,
                    bottom: zoomed.top + offset + 1.0,
                    ..zoomed
                };
                target.FillRectangle(&raw const column, &self.grid);
                target.FillRectangle(&raw const row, &self.grid);
            }
            target.DrawRectangle(&raw const under, &self.accent, 2.0, None);
            target.DrawRectangle(&raw const zoomed, &self.grid, 1.0, None);
            target.FillRectangle(&raw const band, &self.material);
        }
        let rows = self
            .caption
            .rows(band.left, band.top, band.right - band.left);
        for (line, row) in caption.iter().zip(&rows) {
            self.caption.text.draw(target, line, row, &self.label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: RECT = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };

    #[test]
    fn the_loupe_shows_the_pixels_round_the_pointer_and_stays_on_its_monitor() {
        let middle = source(POINT { x: -1000, y: 500 }, MONITOR, 17);
        assert_eq!((middle.left, middle.top), (-1008, 492));
        let corner = source(POINT { x: -1, y: 1079 }, MONITOR, 17);
        assert_eq!((corner.right, corner.bottom), (0, 1080));
        let placed = place(POINT { x: -10, y: 1070 }, MONITOR, 136, 158, 24);
        assert!(placed.right <= 0 && placed.bottom <= 1080, "{placed:?}");
        assert_eq!(placed.left, -10 - 24 - 136);
    }

    #[test]
    fn on_a_monitor_above_the_primary_the_loupe_stays_on_it() {
        let above = RECT {
            left: 0,
            top: -1080,
            right: 1920,
            bottom: 0,
        };
        let corner = source(POINT { x: 0, y: -1080 }, above, 17);
        assert_eq!((corner.left, corner.top), (0, -1080));
        let placed = place(POINT { x: 10, y: -5 }, above, 136, 158, 24);
        assert_eq!(placed.top, -5 - 24 - 158);
        assert!(placed.bottom <= 0, "{placed:?}");
    }

    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "the box is a few hundred pixels"
    )]
    fn at_every_scale_each_caption_line_fits_the_box_and_the_band_pads_it_evenly() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5] {
            let caption = Caption::new(scale).unwrap();
            let width = (ZOOM * cells(scale)) as f32;
            let rows = caption.rows(0.0, 0.0, width);
            for (text, row) in ["-12345, -12345", "#888888"].iter().zip(&rows) {
                let (wide, tall) = caption.text.measure(text).unwrap();
                assert!(
                    wide <= row.right - row.left && tall <= row.bottom - row.top,
                    "{text:?} takes {wide} x {tall} in {row:?} at {scale}"
                );
            }
            assert_eq!(
                rows[0].top,
                caption.height() - rows[1].bottom,
                "the space above and below the lines at {scale}"
            );
        }
    }

    #[test]
    fn at_every_scale_one_cell_sits_in_the_middle_under_the_pointer() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            assert_eq!(cells(scale) % 2, 1, "{} cells at {scale}", cells(scale));
        }
    }

    #[test]
    fn the_caption_names_the_pointer_and_the_colour_under_it() {
        let mut bgra = vec![0; 3 * 2 * 4];
        bgra[(3 + 2) * 4..(3 + 2) * 4 + 4].copy_from_slice(&[0x56, 0x34, 0x12, 0xFF]);
        let origin = POINT { x: -1920, y: 0 };
        let at = POINT { x: -1918, y: 1 };
        assert_eq!(
            caption(&bgra, 3, origin, at),
            Some(["-1918, 1".to_owned(), "#123456".to_owned()])
        );
        assert_eq!(caption(&bgra, 3, origin, POINT { x: -1917, y: 1 }), None);
    }

    /// The CI job that sets display scales names a folder in `FLICKMARK_LOUPE_IMAGES` and
    /// uploads what this writes there, to see the loupe as a user does at each scale.
    #[test]
    #[ignore = "writes images for CI to upload"]
    fn the_loupe_draws_into_an_image_at_each_scale() {
        let folder = std::path::PathBuf::from(
            std::env::var_os("FLICKMARK_LOUPE_IMAGES").expect("the job names a folder"),
        );
        std::fs::create_dir_all(&folder).unwrap();
        for percent in [100, 150, 200] {
            #[expect(clippy::cast_precision_loss, reason = "a percentage fits in f32")]
            let scale = percent as f32 / 100.0;
            let drawn = drawn::loupe(scale, POINT { x: 1380, y: 540 }).unwrap();
            std::fs::write(folder.join(format!("loupe-{percent}.bmp")), drawn).unwrap();
        }
    }

    mod drawn {
        use std::ptr;

        use windows::Win32::Graphics::Direct2D::Common::{
            D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1_BITMAP_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES, ID2D1DCRenderTarget,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
        };
        use windows::core::Interface;

        use super::*;
        use crate::render_target::factory;

        /// The monitor the loupe is drawn on: 600 pixels square at the right of a 1080p
        /// desktop, so the caption shows four-digit coordinates.
        const MONITOR: RECT = RECT {
            left: 1320,
            top: 480,
            right: 1920,
            bottom: 1080,
        };
        const SIDE: i32 = 600;

        /// A frozen capture of small squares whose colour changes across it, so each zoomed
        /// pixel and the colour under the pointer can be told apart.
        fn capture() -> Vec<u8> {
            (0..SIDE * SIDE)
                .flat_map(|index| {
                    let (x, y) = (index % SIDE, index / SIDE);
                    let square = if (x / 4 + y / 4) % 2 == 0 { 0x30 } else { 0xD0 };
                    let low = |value: i32| u8::try_from(value % 256).expect("a byte");
                    [low(x * 3), low(y * 3), square, 0xFF]
                })
                .collect()
        }

        /// The loupe for a pointer `at` over [`capture`] at `scale`, as a 32-bit BMP file.
        pub(super) fn loupe(scale: f32, at: POINT) -> windows::core::Result<Vec<u8>> {
            let frozen_pixels = capture();
            let format = D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            };
            let header = BITMAPINFOHEADER {
                biSize: crate::struct_size::<BITMAPINFOHEADER>(),
                biWidth: SIDE,
                biHeight: -SIDE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let info = BITMAPINFO {
                bmiHeader: header,
                ..Default::default()
            };
            let side = SIDE.unsigned_abs();
            let bitmap_properties = D2D1_BITMAP_PROPERTIES {
                pixelFormat: format,
                dpiX: 96.0,
                dpiY: 96.0,
            };
            // SAFETY: the DC and DIB are made, drawn into, read and freed here on this thread;
            // `bits` points at the DIB's SIDE * SIDE * 4 bytes while it is alive, and the
            // capture outlives CreateBitmap, which copies it.
            unsafe {
                let dc = CreateCompatibleDC(None);
                let mut bits = ptr::null_mut();
                let dib = CreateDIBSection(
                    Some(dc),
                    &raw const info,
                    DIB_RGB_COLORS,
                    &raw mut bits,
                    None,
                    0,
                )?;
                let previous = SelectObject(dc, dib.into());
                let properties = D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: format,
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                let target: ID2D1DCRenderTarget =
                    factory()?.CreateDCRenderTarget(&raw const properties)?;
                let whole = RECT {
                    left: 0,
                    top: 0,
                    right: SIDE,
                    bottom: SIDE,
                };
                target.BindDC(dc, &raw const whole)?;
                let frozen = target.CreateBitmap(
                    D2D_SIZE_U {
                        width: side,
                        height: side,
                    },
                    Some(frozen_pixels.as_ptr().cast()),
                    side * 4,
                    &raw const bitmap_properties,
                )?;
                let target: ID2D1RenderTarget = target.cast()?;
                let paint = Paint::new(&target, frozen_pixels, MONITOR, scale, &Palette::of(None))?;
                target.BeginDraw();
                target.DrawBitmap(
                    &frozen,
                    None,
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                );
                paint.draw(&target, &frozen, at);
                target.EndDraw(None, None)?;
                let length = usize::try_from(side * side * 4).expect("an image fits in memory");
                let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), length).to_vec();
                SelectObject(dc, previous);
                let freed = DeleteObject(dib.into()).as_bool() && DeleteDC(dc).as_bool();
                debug_assert!(freed, "the DIB and its DC are freed once");
                Ok(bmp(&pixels))
            }
        }

        /// A BMP file of SIDE x SIDE top-down BGRA `pixels`.
        fn bmp(pixels: &[u8]) -> Vec<u8> {
            let size = |bytes: usize| u32::try_from(bytes).expect("a BMP under 4 GB");
            let mut file = Vec::with_capacity(54 + pixels.len());
            file.extend_from_slice(b"BM");
            file.extend_from_slice(&size(54 + pixels.len()).to_le_bytes());
            file.extend_from_slice(&[0; 4]);
            file.extend_from_slice(&54_u32.to_le_bytes());
            file.extend_from_slice(&40_u32.to_le_bytes());
            file.extend_from_slice(&SIDE.to_le_bytes());
            file.extend_from_slice(&(-SIDE).to_le_bytes());
            file.extend_from_slice(&1_u16.to_le_bytes());
            file.extend_from_slice(&32_u16.to_le_bytes());
            file.extend_from_slice(&[0; 24]);
            file.extend_from_slice(pixels);
            file
        }
    }
}
