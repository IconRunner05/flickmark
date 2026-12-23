use std::num::NonZeroIsize;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use flickmark_core::{Document, Monitor, RectF, RgbaImage, TextMasks};
use gpui::{
    App, AppContext, Bounds, RenderImage, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};

use super::{EditorView, Outputs};
use crate::canvas::shown_capture;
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

/// A capture and the monitor it came from, `None` for one the editor centres on the primary
/// display.
pub struct Captured {
    pub image: RgbaImage,
    pub monitor: Option<Monitor>,
}

/// Opens an editor window on `captured`, with no shapes yet, sized round it and centred on
/// its monitor. Copy, Save and Save As go to `outputs`. `on_first_frame` gets the moment the
/// frame after the window's first draw begins, as the bench times it. What fails out of
/// sight, such as a redaction preview, goes to `log`. `opened` gets the window once GPUI has
/// opened it.
///
/// # Errors
///
/// `opened` gets [`Error::WindowOpen`] if the platform cannot create the window.
pub fn open(
    cx: &mut App,
    Captured { image, monitor }: Captured,
    outputs: Outputs,
    masks: impl Fn(&Document) -> Option<TextMasks> + 'static,
    on_first_frame: impl FnOnce(Instant) + 'static,
    log: impl Fn(&'static str) + 'static,
    opened: impl FnOnce(Result<EditorWindow, Error>, &mut App) + 'static,
) {
    let (base, image) = shown_capture(image);
    open_with(
        cx,
        Shown {
            document: Document::new(base),
            image,
            monitor,
        },
        Some(outputs),
        Rc::new(masks),
        Rc::new(log),
        move |window, _| {
            window.on_next_frame(move |_, _| on_first_frame(Instant::now()));
        },
        opened,
    );
}

/// A document to open and the image GPUI draws of its base, made together by
/// [`shown_capture`], and the monitor the capture came from.
pub(crate) struct Shown {
    pub(crate) document: Document,
    pub(crate) image: Arc<RenderImage>,
    pub(crate) monitor: Option<Monitor>,
}

/// [`open`], running `on_open` on the new window before its first frame. `on_open` runs only
/// when the window opens, and then exactly once.
pub(crate) fn open_with(
    cx: &mut App,
    Shown {
        document,
        image,
        monitor,
    }: Shown,
    outputs: Option<Outputs>,
    masks: MasksFor,
    log: Log,
    on_open: impl FnOnce(&mut Window, &mut App) + 'static,
    opened: impl FnOnce(Result<EditorWindow, Error>, &mut App) + 'static,
) {
    if let Err(error) = register_inter(cx) {
        opened(Err(error), cx);
        return;
    }
    let surface = window_surface(cx);
    let options = window_options(cx, document.kept_area(), monitor, surface);
    open_window(
        cx,
        options,
        move |window, cx| {
            on_open(window, cx);
            cx.new(|cx| {
                EditorView::new(
                    document,
                    image,
                    monitor.map(|monitor| monitor.scale),
                    outputs,
                    masks,
                    log,
                    surface,
                    window,
                    cx,
                )
            })
        },
        |window, cx| {
            opened(
                window.map(|(window, win32)| EditorWindow { window, win32 }),
                cx,
            );
        },
    );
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
                .find(|display| u64::from(display.id()) == monitor.display.0)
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
