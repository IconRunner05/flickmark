use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use flickmark_core::{RectF, RgbaImage};
use gpui::{
    App, Bounds, Canvas, Corners, Global, Pixels, RenderImage, Styled, Window, WindowId, canvas,
    fill, px, size,
};

use crate::Log;
use crate::canvas::render_image;
use crate::theme::Theme;

/// The longest side of the blurred copy of the capture panels float on.
const GLASS_SIDE: u32 = 640;
/// How many pieces of glass a window keeps on the GPU: one per open panel, with room to spare.
const PIECES_KEPT: usize = 4;

/// A capture's frosted glass for the panels floating over it in its editor window: where the
/// capture shows, and a blurred copy of it, made the first time a panel needs it. Panels and the
/// canvas find it through the window they paint in while this is held.
pub(crate) struct Frost {
    _state: Rc<FrostState>,
}

struct FrostState {
    capture: Arc<RgbaImage>,
    glass: OnceCell<Option<RgbaImage>>,
    shown: Cell<Option<Shown>>,
    pieces: RefCell<VecDeque<Piece>>,
    log: Log,
}

/// Where the canvas last drew the capture: all of it, and the part not cut away by a crop or
/// the card's edge.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    image: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

/// The glass under one panel, kept while the panel and the capture stay where they are.
struct Piece {
    at: Bounds<Pixels>,
    shown: Shown,
    image: Arc<RenderImage>,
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
            pieces: RefCell::new(VecDeque::new()),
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
        let Some(image) = self.piece(at, shown, window) else {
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
            .paint_image(at, at, corners, image, 0, false)
            .is_err()
        {
            (self.log)("panel_glass not_painted");
        }
    }

    /// The glass for `at`, kept from an earlier frame where nothing moved, otherwise made now at
    /// the window's pixel density.
    fn piece(
        &self,
        at: Bounds<Pixels>,
        shown: Shown,
        window: &mut Window,
    ) -> Option<Arc<RenderImage>> {
        let mut pieces = self.pieces.borrow_mut();
        if let Some(piece) = pieces
            .iter()
            .find(|piece| piece.at == at && piece.shown == shown)
        {
            return Some(Arc::clone(&piece.image));
        }
        let glass = self
            .glass
            .get_or_init(|| {
                flickmark_render::frosted(&self.capture, GLASS_SIDE)
                    .inspect_err(|_| (self.log)("panel_glass not_made"))
                    .ok()
            })
            .as_ref()?;
        let to_glass = |length: Pixels, image_length: Pixels, glass_length: u32| {
            #[expect(clippy::cast_precision_loss, reason = "the glass is at most 640 px")]
            let glass_length = glass_length as f32;
            f32::from(length) / f32::from(image_length) * glass_length
        };
        let image = shown.image;
        let area = RectF {
            x: to_glass(at.left() - image.left(), image.size.width, glass.width()),
            y: to_glass(at.top() - image.top(), image.size.height, glass.height()),
            width: to_glass(at.size.width, image.size.width, glass.width()),
            height: to_glass(at.size.height, image.size.height, glass.height()),
        };
        let device = size(at.size.width, at.size.height).scale(window.scale_factor());
        // A panel is a few hundred pixels across, so its device size fits in u32.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (width, height) = (
            device.width.as_f32().ceil() as u32,
            device.height.as_f32().ceil() as u32,
        );
        let Ok(sampled) = flickmark_render::resampled(glass, area, width, height) else {
            (self.log)("panel_glass not_sampled");
            return None;
        };
        let image = render_image(&sampled);
        if pieces.len() == PIECES_KEPT
            && let Some(old) = pieces.pop_front()
            && window.drop_image(old.image).is_err()
        {
            (self.log)("panel_glass not_dropped");
        }
        pieces.push_back(Piece {
            at,
            shown,
            image: Arc::clone(&image),
        });
        Some(image)
    }
}
