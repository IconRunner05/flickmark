use std::num::NonZeroIsize;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use flickmark_core::{Document, Monitor, RectF, RgbaImage, TextMasks};
use gpui::{
    App, AppContext, Bounds, Pixels, Point, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};

use super::{EditorView, Outputs};
use crate::caption::min_width;
use crate::placement::{ActualScale, MIN_HEIGHT, capture_display_size, opening_size};
use crate::text::register_inter;
use crate::theme::{WindowSurface, window_surface};
use crate::{Error, Log, MasksFor, open_window};

/// An open editor window. Dropping it leaves the window open; [`EditorWindow::close`] closes it.
pub struct EditorWindow {
    window: WindowHandle<EditorView>,
    win32: NonZeroIsize,
}

/// Opens an editor window on `capture`, with no shapes yet, sized round it and centred
/// on `monitor`, the one it came from, or on the primary display for `None`. Copy, Save
/// and Save As go to `outputs`. `on_first_frame` gets the moment the frame after the window's
/// first draw begins, as the bench times it.
/// What fails out of sight, such as a redaction preview, goes to `log`.
///
/// # Errors
///
/// [`Error::WindowOpen`] if the platform cannot create the window.
pub fn open(
    cx: &mut App,
    capture: RgbaImage,
    monitor: Option<Monitor>,
    outputs: Outputs,
    masks: impl Fn(&Document) -> Option<TextMasks> + 'static,
    on_first_frame: impl FnOnce(Instant) + 'static,
    log: impl Fn(&'static str) + 'static,
) -> Result<EditorWindow, Error> {
    let document = Document::new(Arc::new(capture));
    open_with(
        cx,
        document,
        monitor,
        Some(outputs),
        Rc::new(masks),
        Rc::new(log),
        move |window, _| {
            window.on_next_frame(move |_, _| on_first_frame(Instant::now()));
        },
    )
}

/// [`open`], running `on_open` on the new window before its first frame. `on_open` runs only
/// when the window opens, and then exactly once.
pub(crate) fn open_with(
    cx: &mut App,
    document: Document,
    monitor: Option<Monitor>,
    outputs: Option<Outputs>,
    masks: MasksFor,
    log: Log,
    on_open: impl FnOnce(&mut Window, &mut App),
) -> Result<EditorWindow, Error> {
    register_inter(cx)?;
    let surface = window_surface(cx);
    let options = window_options(cx, document.kept_area(), monitor, surface);
    let (window, win32) = open_window(cx, options, |window, cx| {
        on_open(window, cx);
        cx.new(|cx| {
            EditorView::new(
                document,
                monitor.map(|monitor| monitor.scale),
                outputs,
                masks,
                log,
                surface,
                window,
                cx,
            )
        })
    })?;
    Ok(EditorWindow { window, win32 })
}

impl EditorWindow {
    /// The window's Win32 handle, for the app to bring it to the front once shown.
    #[must_use]
    pub fn win32_handle(&self) -> NonZeroIsize {
        self.win32
    }

    /// Runs `on_closed` once the window is gone, whether the user or [`EditorWindow::close`]
    /// closed it; at once if it is gone already. Called from inside this window's own update,
    /// the window is busy and `on_closed` runs at once, so callers ask from outside it.
    pub fn on_closed(&self, cx: &mut App, on_closed: impl FnOnce(&mut App) + 'static) {
        let mut waiting = Some(on_closed);
        let watched = self.window.update(cx, |_, _, cx| {
            if let Some(on_closed) = waiting.take() {
                cx.on_release(move |_, cx| on_closed(cx)).detach();
            }
        });
        if let (Err(_), Some(on_closed)) = (watched, waiting) {
            on_closed(cx);
        }
    }

    /// Closes the window. A window the user already closed is left as it is.
    pub fn close(self, cx: &mut App) {
        // Err only means the window is already gone, which is the state close asks for.
        let _ = self
            .window
            .update(cx, |_, window, _| window.remove_window());
    }
}

/// The editor opens sized round the `shown` part of its image and centred on `monitor`'s display, on
/// `surface`. With no monitor, or none GPUI knows, it opens on the primary display,
/// sized as at 100% scaling.
fn window_options(
    cx: &App,
    shown: RectF,
    monitor: Option<Monitor>,
    surface: WindowSurface,
) -> WindowOptions {
    let display = monitor
        .and_then(|monitor| {
            cx.displays()
                .into_iter()
                .find(|display| shows(display.visible_bounds().origin, monitor))
        })
        .or_else(|| cx.primary_display());
    let display_id = display.as_ref().map(|display| display.id());
    let work_area = display.map_or(size(px(1280.0), px(800.0)), |display| {
        display.visible_bounds().size
    });
    let capture_scale = monitor.map(|monitor| monitor.scale);
    let window_scale = capture_scale.unwrap_or(1.0);
    let actual_scale = ActualScale::new(capture_display_size(cx), capture_scale, window_scale);
    let smallest = size(min_width(cx), MIN_HEIGHT);
    let window_size = opening_size(shown, actual_scale, work_area, smallest);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display_id,
            window_size,
            cx,
        ))),
        display_id,
        // The editor draws its own caption row; Windows keeps the title for the taskbar.
        titlebar: Some(TitlebarOptions {
            title: Some("Flickmark".into()),
            appears_transparent: true,
            ..TitlebarOptions::default()
        }),
        window_min_size: Some(smallest),
        window_background: surface.background(),
        ..WindowOptions::default()
    }
}

/// Whether a display whose work area starts at `origin`, in DIPs, is `monitor`: GPUI places a
/// display's work area at its physical corner divided by its scale.
fn shows(origin: Point<Pixels>, monitor: Monitor) -> bool {
    #[expect(
        clippy::cast_precision_loss,
        reason = "desktop coordinates are far below 2^24, where f32 stops being exact"
    )]
    let near =
        |at: Pixels, physical: i32| (f32::from(at) - physical as f32 / monitor.scale).abs() < 0.5;
    near(origin.x, monitor.work_area.left) && near(origin.y, monitor.work_area.top)
}
