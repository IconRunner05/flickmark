#![forbid(unsafe_code)]

#[cfg(feature = "field-test")]
mod bench;
mod canvas;
mod caption;
mod color_picker;
mod editor_window;
mod frost;
mod icons;
mod menu;
mod placement;
mod reply;
mod restricted_platform;
mod settings_window;
mod shape_menu;
mod spell_menu;
mod spelling;
mod strip;
mod text;
mod text_box;
mod theme;
mod tools;
mod tooltip;
mod zoom_panel;

use std::cell::Cell;
use std::num::NonZeroIsize;
use std::rc::Rc;

use futures::FutureExt;
pub use gpui::{App, AsyncApp, Keystroke};
use gpui::{
    Application, Entity, Global, GraphicalEnvironment, QuitMode, Render, Task, Window,
    WindowHandle, WindowOptions, WindowingRequest,
};
use gpui_windows::WindowsPlatform;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(feature = "field-test")]
pub use crate::bench::{BenchReport, ShapeDragTiming, bench};
pub use crate::editor_window::{
    Captured, EditorWindow, Landed, Outputs, ask_save_path, open, remember_looks,
};
use crate::icons::Icons;
pub use crate::placement::follow_capture_display_size;
pub use crate::reply::{Reply, request};
use crate::restricted_platform::RestrictedPlatform;
pub use crate::settings_window::{StartWithWindows, follow_settings_opener, open_settings};
pub use crate::spelling::use_spelling;
#[cfg(feature = "drift-test")]
pub use crate::text::em_widths;
pub use crate::theme::{WindowSurface, follow_window_surface};
pub use crate::tooltip::follow_hover_time;

/// Where the editor writes a diagnostic for the --log file: fixed words, never an error's own
/// text, which can name a path or hold what the user typed.
type Log = Rc<dyn Fn(&'static str)>;

/// The glyph masks of every text in a document as the export draws them, or `None` when they
/// could not be made, which the giver has logged.
type MasksFor = Rc<dyn Fn(&flickmark_core::Document) -> Option<flickmark_core::TextMasks>>;

/// Why the editor could not start, open a window or run the bench.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the Windows platform did not start")]
    PlatformStart(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("the Inter font could not be loaded")]
    FontLoad(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("the editor window did not open")]
    WindowOpen(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("the graphics device for a window did not start")]
    GraphicsStart(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[cfg(feature = "field-test")]
    #[error("the bench image could not be built")]
    SyntheticImage(#[source] flickmark_core::ImageError),
    #[cfg(feature = "field-test")]
    #[error("the bench shapes could not be added")]
    SyntheticShape(#[source] flickmark_core::CommandError),
    #[error("the organisation's policy keeps the settings window closed")]
    SettingsHidden,
}

/// Runs the GPUI event loop on this thread until something calls `quit`, calling `on_launch`
/// once it is ready. Closing the last window does not quit: the tray outlives every window.
/// GPUI holds a graphics device only while a window is open.
///
/// # Errors
///
/// [`Error::PlatformStart`] if the Windows platform cannot be created.
pub fn run(on_launch: impl FnOnce(&mut App) + 'static) -> Result<(), Error> {
    let platform =
        WindowsPlatform::new(false).map_err(|error| Error::PlatformStart(error.into()))?;
    Application::with_platform(Rc::new(RestrictedPlatform(platform)))
        .with_assets(Icons)
        .with_quit_mode(QuitMode::Explicit)
        .with_windowing(WindowingRequest::Headless)
        .run(|cx| {
            cx.on_window_closed(|cx, _| release_graphics_when_unused(cx))
                .detach();
            on_launch(cx);
        });
    Ok(())
}

/// With no window left open, GPUI gives back its graphics device, swap chains and glyph
/// caches, which on an integrated GPU are the process's own memory.
fn release_graphics_when_unused(cx: &mut App) {
    if !cx.windows().is_empty() || cx.graphical_environment().is_none() {
        return;
    }
    switched(cx.request_windowing(WindowingRequest::Headless))
        .expect("a windowed platform with no window open can go headless");
    if let Some(GraphicsReleased(on_released)) = cx.try_global::<GraphicsReleased>() {
        let on_released = Rc::clone(on_released);
        on_released(cx);
    }
}

/// Who [`release_graphics_when_unused`] tells once GPUI has given its graphics device back.
struct GraphicsReleased(Rc<dyn Fn(&mut App)>);

impl Global for GraphicsReleased {}

/// Calls `on_released` each time GPUI gives back its graphics device because the last editor or
/// settings window closed, in place of what an earlier call gave.
pub fn on_graphics_released(cx: &mut App, on_released: impl Fn(&mut App) + 'static) {
    cx.set_global(GraphicsReleased(Rc::new(on_released)));
}

/// What a windowing switch came to; the Windows platform switches before it returns the task.
fn switched(switch: Task<gpui::Result<()>>) -> gpui::Result<()> {
    switch
        .now_or_never()
        .expect("the Windows platform switches windowing modes at once")
}

/// GPUI takes a graphics device if it holds none.
///
/// # Errors
///
/// [`Error::GraphicsStart`] if no graphics device can be made.
fn hold_graphics(cx: &mut App) -> Result<(), Error> {
    if cx.graphical_environment().is_some() {
        return Ok(());
    }
    let windowed = WindowingRequest::Windowed(GraphicalEnvironment::detect());
    switched(cx.request_windowing(windowed)).map_err(|error| Error::GraphicsStart(error.into()))
}

/// Opens a window with `options` on the view `build` makes and, on a later turn of the UI
/// thread once GPUI has drawn it, gives `opened` the window and its Win32 handle for the app to
/// bring it to the front. GPUI takes a graphics device first if it holds none. A close from
/// Windows (the caption's button, Alt+F4, `WM_CLOSE`) closes the window as the app does.
///
/// # Errors
///
/// `opened` gets [`Error::GraphicsStart`] if no graphics device can be made;
/// [`Error::WindowOpen`] if the platform cannot create the window.
fn open_window<V: Render>(
    cx: &mut App,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    opened: impl FnOnce(Result<(WindowHandle<V>, NonZeroIsize), Error>, &mut App) + 'static,
) {
    if let Err(error) = hold_graphics(cx) {
        opened(Err(error), cx);
        return;
    }
    let made_handle = Rc::new(Cell::new(None));
    let set_handle = Rc::clone(&made_handle);
    #[expect(
        clippy::disallowed_methods,
        reason = "the one door: the device is held above"
    )]
    let opening = cx.open_window(options, move |window, cx| {
        set_handle.set(Some(win32_handle(window)));
        window.on_window_should_close(cx, close_as_the_app_does);
        build(window, cx)
    });
    cx.spawn(async move |cx| {
        let window = opening
            .await
            .map_err(|error| Error::WindowOpen(error.into()));
        cx.update(|cx| {
            opened(
                window.map(|window| {
                    let win32 = made_handle
                        .get()
                        .expect("GPUI builds the view before the window opens");
                    (window, win32)
                }),
                cx,
            );
        });
    })
    .detach();
}

/// GPUI lets go of a window's renderer, and with it the graphics device, only when it
/// revokes the window's drop target, which fails once Windows has destroyed the window. So
/// Windows is told no, and GPUI closes the window itself while it still exists.
fn close_as_the_app_does(window: &mut Window, _: &mut App) -> bool {
    window.remove_window();
    false
}

/// The Win32 handle of `window`.
fn win32_handle(window: &Window) -> NonZeroIsize {
    let handle = HasWindowHandle::window_handle(window)
        .expect("a GPUI window on Windows always has its handle");
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => handle.hwnd,
        other => unreachable!("GPUI on Windows gives a Win32 handle, not {other:?}"),
    }
}
