//! Drawing one shape on a pixmap as the export draws it: its fill, stroke, text and highlight.

use flickmark_core::{
    Color, Fill, GlyphMask, HighlightStrength, PointF, RectF, Shape, ShapeEntry, ShapeId,
    TextMasks, arrow_head, line_points, text_on,
};
use tiny_skia::{
    BlendMode, ColorU8, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap,
    PremultipliedColorU8, Rect, Stroke, Transform,
};

use crate::Error;
use crate::border::draw_border;
use crate::gamma::coverage_table;
use crate::redact::redact;

/// Draws `entry` on `pixmap` over its border, its text from `masks`, or without its
/// text when there are none, its paths moved by `at`, which only translates by whole
/// pixels. `masks` are already where `at` puts the shape.
pub(crate) fn draw(
    pixmap: &mut Pixmap,
    entry: &ShapeEntry,
    masks: Option<&TextMasks>,
    at: Transform,
) -> Result<(), Error> {
    draw_border(pixmap, entry, masks, at)?;
    if let Some((area, color)) = filled(entry) {
        let filling = paint(entry.style.filled(color), BlendMode::SourceOver);
        pixmap.fill_path(&area, &filling, FillRule::Winding, at, None);
    }
    let paint = paint(entry.style.color, BlendMode::SourceOver);
    let stroke = Stroke {
        width: entry.style.stroke_width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut stroke_path = |path: Option<Path>| {
        if let Some(path) = path {
            pixmap.stroke_path(&path, &paint, &stroke, at, None);
        }
    };
    match &entry.shape {
        Shape::Line { from, bends, to } => {
            stroke_path(polyline(
                &line_points(*from, bends, *to).collect::<Vec<_>>(),
            ));
        }
        Shape::Arrow { from, bends, to } => {
            stroke_path(polyline(
                &line_points(*from, bends, *to).collect::<Vec<_>>(),
            ));
            stroke_path(polyline(&arrow_head(
                *from,
                bends,
                *to,
                entry.style.stroke_width,
            )));
        }
        Shape::Pen(points) => stroke_path(polyline(points)),
        Shape::Rect {
            rect,
            fill: Fill::Hollow,
        } => stroke_path(skia_rect(*rect).map(PathBuilder::from_rect)),
        Shape::Ellipse {
            rect,
            fill: Fill::Hollow,
        } => stroke_path(skia_rect(*rect).and_then(PathBuilder::from_oval)),
        Shape::Highlight { rect, strength } => {
            highlight(pixmap, *rect, entry.style.color, *strength, at);
        }
        Shape::Redact {
            rect,
            mode,
            strength,
        } => {
            let moved = RectF {
                x: rect.x + at.tx,
                y: rect.y + at.ty,
                ..*rect
            };
            redact(pixmap, moved, *mode, *strength);
        }
        // Flatten dims around every spotlight before it draws any shape, and a solid shape is
        // all fill, painted above.
        Shape::Spotlight(_)
        | Shape::Rect {
            fill: Fill::Solid, ..
        }
        | Shape::Ellipse {
            fill: Fill::Solid, ..
        } => {}
        Shape::Text(_) => text(pixmap, entry.id, masks, entry.style.color)?,
        Shape::Step(_) | Shape::Bubble(_) => {
            text(pixmap, entry.id, masks, text_on(entry.style.color))?;
        }
    }
    Ok(())
}

/// `rect` with each corner a quarter circle of `radius`, drawn as cubic Beziers.
pub(crate) fn rounded_rect(rect: RectF, radius: f32) -> Option<Path> {
    // The control-point distance that makes a cubic Bezier follow a quarter circle.
    const KAPPA: f32 = 0.552_284_8;
    let radius = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let control = radius * (1.0 - KAPPA);
    let (left, top) = (rect.x, rect.y);
    let (right, bottom) = (left + rect.width, top + rect.height);
    let mut builder = PathBuilder::new();
    builder.move_to(left + radius, top);
    builder.line_to(right - radius, top);
    builder.cubic_to(
        right - control,
        top,
        right,
        top + control,
        right,
        top + radius,
    );
    builder.line_to(right, bottom - radius);
    builder.cubic_to(
        right,
        bottom - control,
        right - control,
        bottom,
        right - radius,
        bottom,
    );
    builder.line_to(left + radius, bottom);
    builder.cubic_to(
        left + control,
        bottom,
        left,
        bottom - control,
        left,
        bottom - radius,
    );
    builder.line_to(left, top + radius);
    builder.cubic_to(left, top + control, left + control, top, left + radius, top);
    builder.close();
    builder.finish()
}

/// The area `entry` fills, as one path, and the colour it fills it with before its fill
/// opacity: a solid shape's, a step's circle, a bubble's box and tail, a text's background.
pub(crate) fn filled(entry: &ShapeEntry) -> Option<(Path, Color)> {
    let color = entry.style.color;
    match &entry.shape {
        Shape::Rect {
            rect,
            fill: Fill::Solid,
        } => Some((PathBuilder::from_rect(skia_rect(*rect)?), color)),
        Shape::Ellipse {
            rect,
            fill: Fill::Solid,
        } => Some((PathBuilder::from_oval(skia_rect(*rect)?)?, color)),
        Shape::Step(step) => Some((PathBuilder::from_oval(skia_rect(step.circle())?)?, color)),
        Shape::Bubble(bubble) => {
            let mut builder = PathBuilder::new();
            builder.push_path(&rounded_rect(bubble.outline(), bubble.corner_radius())?);
            if let Some([start, tip, end]) = bubble.tail_triangle() {
                builder.move_to(start.x, start.y);
                builder.line_to(tip.x, tip.y);
                builder.line_to(end.x, end.y);
                builder.close();
            }
            Some((builder.finish()?, color))
        }
        Shape::Text(block) => Some((
            PathBuilder::from_rect(skia_rect(block.padded_extent())?),
            entry.style.background()?,
        )),
        Shape::Rect {
            fill: Fill::Hollow, ..
        }
        | Shape::Ellipse {
            fill: Fill::Hollow, ..
        }
        | Shape::Line { .. }
        | Shape::Arrow { .. }
        | Shape::Pen(_)
        | Shape::Highlight { .. }
        | Shape::Redact { .. }
        | Shape::Spotlight(_) => None,
    }
}

/// Paints the glyph layers of the shape `id` in `color`, or in a colour glyph's own colour.
fn text(
    pixmap: &mut Pixmap,
    id: ShapeId,
    masks: Option<&TextMasks>,
    color: Color,
) -> Result<(), Error> {
    let Some(masks) = masks else {
        return Ok(());
    };
    let layers = masks.layers(id).ok_or(Error::MissingTextMask(id))?;
    for layer in layers {
        glyphs(pixmap, layer, layer.color().unwrap_or(color));
    }
    Ok(())
}

/// Paints `color` through one glyph layer's coverage, gamma corrected as GPUI draws it on
/// screen, source over, clipped to the image.
pub(crate) fn glyphs(pixmap: &mut Pixmap, mask: &GlyphMask, color: Color) {
    if mask.width() == 0 || mask.height() == 0 {
        return;
    }
    let corrected = coverage_table(color);
    let (width, height) = (pixmap.width(), pixmap.height());
    let pixels = pixmap.pixels_mut();
    let rows = mask.coverage().chunks_exact(mask.width() as usize);
    for (row, line) in rows.enumerate() {
        let Some(y) = image_index(mask.top(), row, height) else {
            continue;
        };
        for (column, &coverage) in line.iter().enumerate() {
            let Some(x) = image_index(mask.left(), column, width) else {
                continue;
            };
            let pixel = &mut pixels[y * width as usize + x];
            *pixel = source_over(*pixel, color, corrected[usize::from(coverage)]);
        }
    }
}

/// The image column or row `offset` past `start`, if it lies inside `0..limit`.
fn image_index(start: i32, offset: usize, limit: u32) -> Option<usize> {
    let position = i64::from(start) + i64::try_from(offset).ok()?;
    usize::try_from(position)
        .ok()
        .filter(|&position| position < limit as usize)
}

/// `color` at `coverage` over `under`, in premultiplied bytes rounded to nearest.
pub(crate) fn source_over(
    under: PremultipliedColorU8,
    color: Color,
    coverage: u8,
) -> PremultipliedColorU8 {
    let times = |a: u8, b: u8| {
        u8::try_from((u32::from(a) * u32::from(b) + 127) / 255)
            .expect("a byte times a byte over 255 is a byte")
    };
    let over =
        ColorU8::from_rgba(color.r, color.g, color.b, times(color.a, coverage)).premultiply();
    let keep = 255 - over.alpha();
    PremultipliedColorU8::from_rgba(
        over.red() + times(under.red(), keep),
        over.green() + times(under.green(), keep),
        over.blue() + times(under.blue(), keep),
        over.alpha() + times(under.alpha(), keep),
    )
    .expect("source over two premultiplied colours is premultiplied")
}

/// The highlighter darkens what is under it, like a marker on paper, at `strength`'s
/// opacity, `rect` moved by `at`.
pub(crate) fn highlight(
    pixmap: &mut Pixmap,
    rect: RectF,
    color: Color,
    strength: HighlightStrength,
    at: Transform,
) {
    let color = Color {
        a: strength.alpha(),
        ..color
    };
    fill(
        pixmap,
        skia_rect(rect).map(PathBuilder::from_rect),
        &paint(color, BlendMode::Multiply),
        at,
    );
}

pub(crate) fn fill(pixmap: &mut Pixmap, path: Option<Path>, paint: &Paint, at: Transform) {
    if let Some(path) = path {
        pixmap.fill_path(&path, paint, FillRule::Winding, at, None);
    }
}

pub(crate) fn paint(color: Color, blend_mode: BlendMode) -> Paint<'static> {
    let mut paint = Paint {
        blend_mode,
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint
}

/// `None` for fewer than two points: a path with no length draws nothing.
pub(crate) fn polyline(points: &[PointF]) -> Option<Path> {
    let (first, rest) = points.split_first()?;
    let mut builder = PathBuilder::new();
    builder.move_to(first.x, first.y);
    for point in rest {
        builder.line_to(point.x, point.y);
    }
    builder.finish()
}

/// `None` for an empty or non-finite rectangle, which draws nothing.
pub(crate) fn skia_rect(rect: RectF) -> Option<Rect> {
    Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
}
