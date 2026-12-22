use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use flickmark_core::RgbaImage;
use gpui::{
    App, Bounds, Canvas, Corners, Global, Pixels, RenderImage, Styled, Window, WindowId, canvas,
    fill, px,
};

use crate::Log;
use crate::canvas::render_image;
use crate::theme::Theme;

/// The longest side of the blurred copy of the capture panels float on.
const GLASS_SIDE: u32 = 640;

/// A capture's frosted glass for the panels floating over it in its editor window: where the
/// capture shows, and a blurred copy of it, made and uploaded the first time a panel needs it.
/// Each panel shows the part of it under the panel. Panels and the canvas find it through the
/// window they paint in while this is held.
pub(crate) struct Frost {
    _state: Rc<FrostState>,
}

struct FrostState {
    capture: Arc<RgbaImage>,
    glass: OnceCell<Option<Arc<RenderImage>>>,
    shown: Cell<Option<Shown>>,
    log: Log,
}

/// Where the canvas last drew the capture: all of it, and the part not cut away by a crop or
/// the card's edge.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    image: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

/// The editor windows' frost, for panels to find by the window they paint in.
#[derive(Default)]
struct Frosts(HashMap<WindowId, Weak<FrostState>>);

impl Global for Frosts {}

impl Frost {
    /// Frost for `capture` in `window`, until it is dropped.
    pub(crate) fn new(capture: Arc<RgbaImage>, log: Log, window: &Window, cx: &mut App) -> Self {
        let state = Rc::new(FrostState {
            capture,
            glass: OnceCell::new(),
            shown: Cell::new(None),
            log,
        });
        let frosts = &mut cx.default_global::<Frosts>().0;
        frosts.retain(|_, frost| frost.strong_count() > 0);
        frosts.insert(window.window_handle().window_id(), Rc::downgrade(&state));
        Self { _state: state }
    }
}

fn frost_of(window: &Window, cx: &App) -> Option<Rc<FrostState>> {
    cx.try_global::<Frosts>()
        .and_then(|frosts| frosts.0.get(&window.window_handle().window_id()))
        .and_then(Weak::upgrade)
}

/// Tells `window`'s frost where the canvas drew the capture this frame, `image` for all of it and
/// `visible` for the part shown, for the panels painted after it.
pub(crate) fn capture_drawn(
    image: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) {
    if let Some(frost) = frost_of(window, cx) {
        frost.shown.set(Some(Shown { image, visible }));
    }
}

/// Paints a panel's background over all of its padding box: frosted capture where the capture
/// shows under it on a glass window, then `theme`'s panel fill, both with `radius` corners.
pub(crate) fn panel_background(theme: Theme, radius: Pixels) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            if theme.glass()
                && let Some(frost) = frost_of(window, cx)
            {
                frost.paint_under(bounds, radius, window);
            }
            window.paint_quad(fill(bounds, theme.panel_fill()).corner_radii(radius));
        },
    )
    .absolute()
    .inset_0()
}

impl FrostState {
    fn paint_under(&self, panel: Bounds<Pixels>, radius: Pixels, window: &mut Window) {
        let Some(shown) = self.shown.get() else {
            return;
        };
        let at = panel.intersect(&shown.visible);
        if at.size.width <= px(0.0) || at.size.height <= px(0.0) {
            return;
        }
        let Some(glass) = self.glass() else {
            return;
        };
        // A corner of the glass is rounded only where it is the panel's own corner.
        let same = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
        let round = |shared: bool| if shared { radius } else { px(0.0) };
        let (left, right) = (
            same(at.left(), panel.left()),
            same(at.right(), panel.right()),
        );
        let (top, bottom) = (
            same(at.top(), panel.top()),
            same(at.bottom(), panel.bottom()),
        );
        let corners = Corners {
            top_left: round(top && left),
            top_right: round(top && right),
            bottom_right: round(bottom && right),
            bottom_left: round(bottom && left),
        };
        if window
            .paint_image(at, shown.image, corners, glass, 0, false)
            .is_err()
        {
            (self.log)("panel_glass not_painted");
        }
    }

    /// The glass, blurred from the capture the first time it is asked for.
    fn glass(&self) -> Option<Arc<RenderImage>> {
        self.glass
            .get_or_init(|| {
                flickmark_render::frosted(&self.capture, GLASS_SIDE)
                    .inspect_err(|_| (self.log)("panel_glass not_made"))
                    .ok()
                    .map(|glass| render_image(&glass))
            })
            .clone()
    }
}
