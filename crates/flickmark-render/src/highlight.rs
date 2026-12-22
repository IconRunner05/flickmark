use flickmark_core::{Base, Color, HighlightStrength, RectF};

use crate::patch::Region;
use crate::shape::highlight;
use crate::{Error, Patch};

/// The pixels a highlight of `rect` in `color` at `strength` leaves of `image`, exactly as an
/// export draws them where no shape is under it; `None` if `rect` covers no pixel.
///
/// # Errors
///
/// [`Error::TooLarge`] if the covered area exceeds the renderer's size limit.
pub fn highlighted(
    image: &Base,
    rect: RectF,
    color: Color,
    strength: HighlightStrength,
) -> Result<Option<Patch>, Error> {
    let Some(mut covered) = Region::covering(image, rect)? else {
        return Ok(None);
    };
    let at = covered.at();
    highlight(&mut covered.pixmap, rect, color, strength, at);
    covered.into_patch().map(Some)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flickmark_core::{Command, Document, History, RgbaImage, Shape, Style, TextMasks};

    use super::*;
    use crate::flatten;

    const YELLOW: Color = Color {
        r: 255,
        g: 230,
        b: 0,
        a: 255,
    };

    /// A `width` by `height` image whose neighbouring pixels all differ.
    fn varied(width: u32, height: u32) -> RgbaImage {
        let pixels = (0..width * height)
            .flat_map(|index| {
                let [low, high, ..] = u32::to_le_bytes(index * 7);
                [low, high, low ^ high, 255]
            })
            .collect();
        RgbaImage::new(width, height, pixels).unwrap()
    }

    /// The preview of a strong yellow highlight of `rect` on `image`, after checking that it
    /// holds the exported pixels where it lies.
    fn preview_checked_against_export(image: &RgbaImage, rect: RectF) -> Patch {
        let mut history = History::new(Document::new(Arc::new(image.clone())));
        history
            .apply(Command::Add {
                shape: Shape::Highlight {
                    rect,
                    strength: HighlightStrength::Strong,
                },
                style: Style::new(YELLOW, 0.0),
            })
            .unwrap();
        let export = flatten(history.document(), &TextMasks::default()).unwrap();
        let base = Base::from(Arc::new(image.clone()));
        let preview = highlighted(&base, rect, YELLOW, HighlightStrength::Strong)
            .unwrap()
            .unwrap();
        let (left, top) = (preview.left, preview.top);
        for y in 0..preview.pixels.height() {
            for x in 0..preview.pixels.width() {
                let at = ((y * preview.pixels.width() + x) * 4) as usize;
                let on_image = (((top + y) * image.width() + left + x) * 4) as usize;
                assert_eq!(
                    preview.pixels.pixels()[at..at + 4],
                    export.image().pixels()[on_image..on_image + 4],
                    "{rect:?} at {},{}",
                    left + x,
                    top + y
                );
            }
        }
        preview
    }

    #[test]
    fn the_editor_preview_of_a_highlight_is_the_exported_pixels() {
        let rect = RectF {
            x: 3.4,
            y: 2.6,
            width: 20.5,
            height: 11.2,
        };
        let preview = preview_checked_against_export(&varied(40, 30), rect);
        assert_eq!(
            (
                preview.left,
                preview.top,
                preview.pixels.width(),
                preview.pixels.height()
            ),
            (3, 2, 21, 12)
        );
    }

    #[test]
    fn a_highlight_far_across_a_wide_capture_previews_as_exported() {
        let rect = RectF {
            x: 3458.1404,
            y: 3.5439,
            width: 18.23457,
            height: 20.3,
        };
        preview_checked_against_export(&varied(3900, 40), rect);
    }

    #[test]
    fn each_highlight_strength_tints_at_its_own_opacity() {
        let white = Base::from(Arc::new(
            RgbaImage::new(8, 8, vec![255; 8 * 8 * 4]).unwrap(),
        ));
        let rect = RectF {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 8.0,
        };
        let yellow = Color {
            r: 255,
            g: 230,
            b: 0,
            a: 255,
        };
        let blue_left = |strength| {
            let patch = highlighted(&white, rect, yellow, strength)
                .unwrap()
                .unwrap();
            patch.pixels.pixels()[2]
        };
        let left: Vec<_> = [
            HighlightStrength::Light,
            HighlightStrength::Medium,
            HighlightStrength::Strong,
        ]
        .map(blue_left)
        .into();
        assert_eq!(left, [166, 102, 0]);
    }
}
