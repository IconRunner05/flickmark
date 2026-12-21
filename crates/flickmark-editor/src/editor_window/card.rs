use std::rc::Rc;
use std::sync::Arc;

use flickmark_core::{Color, KeyAction, Tool};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};

use super::shadow::{Look, Pieces};
use super::{EditorView, Held, update_while_open};
use crate::placement::{ActualScale, CARD_INSET, canvas_size, fitted_placement, shown_area};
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

    /// The part of the canvas the image's card backs: where the image is, cut to the canvas.
    pub(super) fn backing(&self, window: &Window) -> Bounds<Pixels> {
        let viewport = self.viewport(window);
        viewport.placement.covers(viewport.room, viewport.area)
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

/// The image on a card with rounded corners, the window showing round it on the left, right and
/// below, with `zoom` over it and `shadows`, painted in order, under it. The card backs only
/// `backing`, the part of the canvas the image covers, so the window's glass or solid surface
/// shows round a zoomed-out image.
pub(super) fn image_card(
    canvas: impl IntoElement,
    zoom: Vec<AnyElement>,
    shadows: Vec<Rc<Pieces>>,
    backing: Bounds<Pixels>,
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
        .child(
            div()
                .absolute()
                .left(CARD_INSET + backing.origin.x)
                .top(backing.origin.y)
                .w(backing.size.width)
                .h(backing.size.height)
                .rounded(CARD_ROUNDING)
                .bg(theme.card),
        )
        .child(
            div()
                .id("screenshot")
                .role(Role::Image)
                .aria_label("Screenshot")
                .size_full()
                .relative()
                .rounded(CARD_ROUNDING)
                .overflow_hidden()
                .child(canvas)
                .children(zoom),
        )
}
