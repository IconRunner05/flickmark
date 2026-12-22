use std::rc::Rc;
use std::sync::Arc;

use flickmark_core::{Base, Color, KeyAction, Tool};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    StatefulInteractiveElement, Styled, Window, div, fill, point, px,
};

use super::shadow::{Look, Pieces};
use super::{EditorView, Held, update_while_open};
use crate::placement::{
    ActualScale, CAPTION_ROW, CARD_INSET, Fit, canvas_size, fitted_placement, shown_area,
};
use crate::theme::Theme;
use crate::zoom_panel::{OnPanelInput, PanelInput, Viewport, scrollbars, zoom_panel};

impl EditorView {
    /// 100% in this window now.
    pub(super) fn actual_scale(&self, window: &Window) -> ActualScale {
        ActualScale::new(self.display_size, self.capture_scale, window.scale_factor())
    }

    /// What the canvas shows now: the fitted placement until the image is zoomed or panned.
    pub(super) fn viewport(&self, window: &Window) -> Viewport {
        let room = canvas_size(window.viewport_size());
        let actual_scale = self.actual_scale(window);
        let changing_crop = self.tool == Tool::Crop;
        Viewport {
            area: shown_area(&self.document, changing_crop),
            placement: self.placement.unwrap_or_else(|| {
                fitted_placement(&self.document, changing_crop, room, actual_scale)
            }),
            room,
            actual_scale,
        }
    }

    /// The window's backdrop: everywhere but under an opaque capture, round which it is four
    /// strips reaching a pixel under the image's edge, so almost none is painted where none shows.
    pub(super) fn backdrop(&self, window: &Window, theme: Theme) -> AnyElement {
        let color = theme.backdrop;
        if let Capture::SeeThrough = self.capture {
            return div().absolute().inset_0().bg(color).into_any_element();
        }
        let viewport = self.viewport(window);
        let document = Rc::clone(&self.document);
        gpui::canvas(
            |_, _, _| {},
            move |window_bounds, (), window, _| {
                let scale_factor = window.scale_factor();
                let (canvas, fit) = on_canvas(&viewport, document.base(), scale_factor);
                let image = under_the_image(&fit, canvas, scale_factor);
                for strip in strips_round(window_bounds, image) {
                    window.paint_quad(fill(strip, color));
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// The part of the canvas the image's card backs, as [`card_bounds`] finds it.
    pub(super) fn backing(&self, window: &Window) -> Bounds<Pixels> {
        let viewport = self.viewport(window);
        let (canvas, fit) = on_canvas(&viewport, self.document.base(), window.scale_factor());
        card_bounds(&fit, canvas)
    }

    /// The zoom panel and scrollbars over the image card, none while the image is fitted at
    /// actual size.
    pub(super) fn zoom_controls(
        &self,
        window: &Window,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let viewport = self.viewport(window);
        if !viewport.shows_zoom_controls() {
            return Vec::new();
        }
        let view = cx.entity().downgrade();
        let on_input: OnPanelInput = Rc::new(move |input, window, cx| {
            update_while_open(&view, cx, |view, cx| {
                view.zoom_input(input, window, cx);
            });
        });
        scrollbars(viewport, theme, &on_input)
            .into_iter()
            .map(IntoElement::into_any_element)
            .chain([zoom_panel(
                Arc::clone(&self.base),
                Rc::clone(&self.document),
                Rc::clone(&self.previews),
                viewport,
                theme,
                Rc::clone(&self.log),
                &on_input,
            )
            .into_any_element()])
            .collect()
    }

    pub(super) fn zoom_input(
        &mut self,
        input: PanelInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.viewport(window);
        let centre = point(viewport.room.width / 2.0, viewport.room.height / 2.0);
        match input {
            PanelInput::ZoomBy(factor) => {
                self.placement = Some(viewport.placement.zoomed(factor, centre));
            }
            PanelInput::ActualSize => self.act(KeyAction::ActualSize, window, cx),
            PanelInput::Fit => self.act(KeyAction::FitView, window, cx),
            PanelInput::Grab(at) => {
                self.held = Some(Held::Minimap);
                self.placement = Some(viewport.placement.centred_on(at, viewport.room));
            }
            PanelInput::Drag(at) => {
                if self.held != Some(Held::Minimap) {
                    return;
                }
                self.placement = Some(viewport.placement.centred_on(at, viewport.room));
            }
            PanelInput::GrabBar { axis, at } => {
                self.held = Some(Held::Bar {
                    axis,
                    from: at,
                    placement: viewport.placement,
                });
            }
            PanelInput::DragBar(to) => {
                let Some(Held::Bar {
                    axis,
                    from,
                    placement,
                }) = self.held
                else {
                    return;
                };
                let by = viewport.bar_pan(axis, to - from);
                self.placement = Some(placement.scrolled(by, viewport.room, viewport.area));
            }
            PanelInput::Release => {
                if self.held.take().is_none() {
                    return;
                }
            }
        }
        cx.notify();
    }
}

/// The canvas in the window, and `image` placed on it as the canvas draws it in `viewport`.
fn on_canvas(viewport: &Viewport, image: &Base, scale_factor: f32) -> (Bounds<Pixels>, Fit) {
    let canvas = Bounds::new(point(CARD_INSET, CAPTION_ROW), viewport.room);
    let fit = Fit::new(
        canvas,
        image,
        viewport.area,
        viewport.placement,
        scale_factor,
    );
    (canvas, fit)
}

/// Where on `canvas` the image's card goes: where the canvas draws `fit`'s image, from the
/// device pixel it starts on, cut to the canvas, so the card and its glow meet the image's edge.
fn card_bounds(fit: &Fit, canvas: Bounds<Pixels>) -> Bounds<Pixels> {
    let shown = fit.bounds(fit.shown).intersect(&canvas);
    Bounds::new(shown.origin - canvas.origin, shown.size)
}

/// The radius of the image card's rounded corners.
pub(super) const CARD_ROUNDING: Pixels = px(10.0);

/// The card's glow, in the capture's average `color`, under its drop shadow.
pub(super) fn glow(color: Color) -> Look {
    Look {
        color,
        strength: 0.28,
        blur: 90.0,
        drop: 0.0,
        rounding: f32::from(CARD_ROUNDING),
    }
}

/// The card's dark shadow, falling a little below it.
pub(super) fn drop_shadow() -> Look {
    Look {
        color: Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
        strength: 0.35,
        blur: 32.0,
        drop: 12.0,
        rounding: f32::from(CARD_ROUNDING),
    }
}

/// Where the backdrop leaves a hole under an opaque image: the whole device pixels the image's
/// shown part on `canvas` covers, less one more all round, so the image covers the hole's rim
/// however GPUI rounds the image's edges and clip.
fn under_the_image(fit: &Fit, canvas: Bounds<Pixels>, scale_factor: f32) -> Bounds<Pixels> {
    let shown = fit.bounds(fit.shown).intersect(&canvas);
    let device = |at: Pixels, round: fn(f32) -> f32| round(f32::from(at) * scale_factor);
    let (left, top) = (
        device(shown.left(), f32::ceil) + 1.0,
        device(shown.top(), f32::ceil) + 1.0,
    );
    let (right, bottom) = (
        (device(shown.right(), f32::floor) - 1.0).max(left),
        (device(shown.bottom(), f32::floor) - 1.0).max(top),
    );
    Bounds::from_corners(
        point(px(left / scale_factor), px(top / scale_factor)),
        point(px(right / scale_factor), px(bottom / scale_factor)),
    )
}

/// The parts of `whole` round `hole`: the rows above and below it, and the columns beside it.
fn strips_round(whole: Bounds<Pixels>, hole: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    let (left, right) = (whole.left(), whole.right());
    [
        Bounds::from_corners(whole.origin, point(right, hole.top())),
        Bounds::from_corners(point(left, hole.bottom()), whole.bottom_right()),
        Bounds::from_corners(point(left, hole.top()), hole.bottom_left()),
        Bounds::from_corners(hole.top_right(), point(right, hole.bottom())),
    ]
}

/// Whether a capture lets what is under it show anywhere.
#[derive(Clone, Copy)]
pub(super) enum Capture {
    Opaque,
    SeeThrough,
}

impl Capture {
    pub(super) fn of(image: &Base) -> Self {
        if image.is_opaque() {
            Self::Opaque
        } else {
            Self::SeeThrough
        }
    }
}

/// The image on a card with rounded corners, the window showing round it on the left, right and
/// below, with `zoom` over it and `shadows`, painted in order, under it. The card backs only
/// `backing`, the part of the canvas the image covers, so the window's glass or solid surface
/// shows round a zoomed-out image. Under an opaque `capture` no card is painted, since none of
/// it would show.
pub(super) fn image_card(
    canvas: impl IntoElement,
    zoom: Vec<AnyElement>,
    shadows: Vec<Rc<Pieces>>,
    backing: Bounds<Pixels>,
    capture: Capture,
    theme: Theme,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_h_0()
        .relative()
        .px(CARD_INSET)
        .pb(CARD_INSET)
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |card, (), window, _| {
                    for shadow in &shadows {
                        shadow.paint(card, window);
                    }
                },
            )
            .absolute()
            .left(CARD_INSET + backing.origin.x)
            .top(backing.origin.y)
            .w(backing.size.width)
            .h(backing.size.height),
        )
        .children(match capture {
            Capture::Opaque => None,
            Capture::SeeThrough => Some(
                div()
                    .absolute()
                    .left(CARD_INSET + backing.origin.x)
                    .top(backing.origin.y)
                    .w(backing.size.width)
                    .h(backing.size.height)
                    .rounded(CARD_ROUNDING)
                    .bg(theme.card),
            ),
        })
        .child(
            div()
                .id("screenshot")
                .role(Role::Image)
                .aria_label("Screenshot")
                .size_full()
                .relative()
                .overflow_hidden()
                .child(canvas)
                .children(zoom),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flickmark_core::{RectF, RgbaImage};
    use gpui::{Size, size};

    use super::*;
    use crate::placement::Placement;

    /// The device pixels of `bounds` at `scale_factor`, as left, top, right, bottom, failing
    /// where an edge is not on one.
    fn device(bounds: Bounds<Pixels>, scale_factor: f32) -> [i64; 4] {
        [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()].map(|edge| {
            let at = f32::from(edge) * scale_factor;
            assert!(
                (at - at.round()).abs() < 1e-3,
                "{bounds:?} has an edge off a device pixel"
            );
            #[expect(clippy::cast_possible_truncation, reason = "a window edge is small")]
            let whole = at.round() as i64;
            whole
        })
    }

    #[test]
    fn the_backdrop_strips_tile_the_window_on_whole_device_pixels_and_stop_under_the_image() {
        let image = Base::from(Arc::new(
            RgbaImage::new(400, 300, vec![255; 400 * 300 * 4]).unwrap(),
        ));
        let room: Size<Pixels> = size(px(700.0), px(500.0));
        let canvas = Bounds::new(point(CARD_INSET, CAPTION_ROW), room);
        let window = Bounds::new(point(px(0.0), px(0.0)), size(px(724.0), px(560.0)));
        let cropped = RectF {
            x: 31.3,
            y: 17.7,
            width: 250.2,
            height: 140.9,
        };
        let whole = RectF {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        };
        let views = [
            ("cropped", cropped, point(px(41.3), px(23.9)), 1.37),
            (
                "zoomed past the canvas",
                whole,
                point(px(-333.7), px(-91.3)),
                3.1,
            ),
        ];
        for scale_factor in [1.0, 1.25, 1.5, 1.75] {
            for (view, shown, corner, scale) in views {
                let placement = Placement { corner, scale };
                let fit = Fit::new(canvas, &image, shown, placement, scale_factor);
                let hole = under_the_image(&fit, canvas, scale_factor);
                let image = fit.bounds(fit.shown).intersect(&canvas);
                let rim = px(1.0 / scale_factor - 1e-3);
                assert!(
                    hole.left() - rim >= image.left()
                        && hole.top() - rim >= image.top()
                        && hole.right() + rim <= image.right()
                        && hole.bottom() + rim <= image.bottom(),
                    "{view} at {scale_factor}: the hole reaches within a device pixel of the image's edge"
                );
                let [left, top, right, bottom] = device(hole, scale_factor);
                let mut covered = (right - left) * (bottom - top);
                for strip in strips_round(window, hole) {
                    let [left, top, right, bottom] = device(strip, scale_factor);
                    assert!(right >= left && bottom >= top, "{view} at {scale_factor}");
                    covered += (right - left) * (bottom - top);
                }
                let [.., right, bottom] = device(window, scale_factor);
                assert_eq!(covered, right * bottom, "{view} at {scale_factor}");
            }
        }
    }

    #[test]
    fn the_card_backs_only_the_image_from_the_device_pixel_it_starts_on() {
        let image = Base::from(Arc::new(
            RgbaImage::new(400, 200, vec![255; 400 * 200 * 4]).unwrap(),
        ));
        let whole = RectF {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 200.0,
        };
        let room = size(px(800.0), px(400.0));
        let canvas = Bounds::new(point(CARD_INSET, CAPTION_ROW), room);
        let backs = |x: f32, y: f32, scale: f32, scale_factor: f32| {
            let placement = Placement {
                corner: point(px(x), px(y)),
                scale,
            };
            card_bounds(
                &Fit::new(canvas, &image, whole, placement, scale_factor),
                canvas,
            )
        };
        let all = Bounds::new(point(px(0.0), px(0.0)), room);
        assert_eq!(backs(0.0, 0.0, 2.0, 1.0), all, "fitted");
        assert_eq!(backs(-50.0, -30.0, 4.0, 1.0), all, "zoomed in");
        assert_eq!(
            backs(200.0, 100.0, 1.0, 1.0),
            Bounds::new(point(px(200.0), px(100.0)), size(px(400.0), px(200.0))),
            "zoomed out"
        );
        assert_eq!(
            backs(200.6, 100.4, 1.0, 1.0).origin,
            point(px(201.0), px(100.0)),
            "off the device pixels at 100%"
        );
        let at_125 = backs(200.6, 100.4, 1.0, 1.25).origin;
        let device = (at_125 + canvas.origin).map(|at| f32::from(at) * 1.25);
        assert!(
            (device.x - 266.0).abs() < 1e-3 && (device.y - 186.0).abs() < 1e-3,
            "off the device pixels at 125%: {device:?}"
        );
    }
}
