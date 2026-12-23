use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flickmark_core::{
    AfterCapture, OptionsEntry, OptionsItem, Pickable, Rect, SavingOff, Toolbar, ToolbarControl,
    ToolbarPosition,
};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetCursorPos, SW_SHOWNOACTIVATE, ShowWindow,
};

use crate::Error;
use crate::capture::{MonitorImage, dpi_scale, screen_point, screen_rect};
use crate::fade;
use crate::palette::Palette;
use crate::selection::{Grip, grown, nudged};
use crate::toolbar::automation::{self, Change, Mirror};
use crate::toolbar::{self, Layout, options};

mod keys;
mod picking;
mod window;

use keys::{KEYS, Key, free_keys, take_keys};
use picking::Mode;
#[cfg(feature = "field-test")]
pub(crate) use window::WINDOW_CLASS;
use window::{open_window, register_class};

/// What happened on the overlay, delivered on its thread's message loop.
#[derive(Debug)]
pub enum OverlayEvent {
    /// Esc was pressed (nothing is written).
    Cancelled,
    /// Copy was chosen for this selection, in physical virtual-desktop pixels.
    Copy(RECT),
    /// Save was chosen for this selection, in physical virtual-desktop pixels.
    Save(RECT),
    /// Edit was chosen for this selection, in physical virtual-desktop pixels.
    Edit(RECT),
    /// Ctrl+Shift+S was pressed on this selection, in physical virtual-desktop pixels.
    SaveAs(RECT),
    /// Direct2D could not draw a monitor's frozen image.
    DrawFailed(windows::core::Error),
    /// This item was picked on the Options menu. The overlay stays open.
    Options(OptionsItem),
    /// The Options menu could not show, or the overlay could not take its keys back after it.
    OptionsFailed(Error),
}

/// How long each step of [`Overlay::show`] had taken since it began, in order, for `--log`.
#[derive(Debug)]
pub struct Stages {
    started: Instant,
    marks: Vec<(&'static str, Duration)>,
}

impl Stages {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            marks: Vec::new(),
        }
    }

    fn mark(&mut self, stage: &'static str) {
        self.marks.push((stage, self.started.elapsed()));
    }

    /// Each step and the time since [`Overlay::show`] began when it ended.
    #[must_use]
    pub fn marks(&self) -> &[(&'static str, Duration)] {
        &self.marks
    }

    /// How long Windows took to show the first window and present its first frame, from
    /// the overlay taking its keys; None if the overlay did not get that far.
    #[must_use]
    pub fn first_show(&self) -> Option<Duration> {
        let at = |stage| {
            self.marks
                .iter()
                .find(|&&(marked, _)| marked == stage)
                .map(|&(_, at)| at)
        };
        Some(at("window_shown")?.saturating_sub(at("keys")?))
    }
}

#[derive(Clone, Copy, Debug)]
struct Gesture {
    grip: Grip,
    original: Option<RECT>,
    start: POINT,
    pointer: POINT,
    /// A press that would draw and has not yet left Windows' drag distance of `start`;
    /// a release now is a click that picks a window.
    clicking: bool,
}

/// How far past a selection its border and handles draw, in physical pixels, rounded up from
/// half a handle and the border.
const PAST_SELECTION: i32 = 8;

/// What every monitor's window shares: one selection on the virtual desktop.
struct Shared {
    listener: RefCell<Box<dyn FnMut(OverlayEvent)>>,
    selected: Cell<Option<RECT>>,
    gesture: Cell<Option<Gesture>>,
    mode: Cell<Mode>,
    /// The windows a window capture can pick, topmost first.
    pickable: Vec<Pickable>,
    /// Every monitor's frozen capture, shared with the app, which keeps them for the copy.
    captures: Arc<Vec<MonitorImage>>,
    monitors: Vec<Rect>,
    windows: RefCell<Vec<HWND>>,
    /// The window that shows the toolbar and answers UI Automation for it: the one the
    /// pointer last moved over.
    toolbar_window: Cell<Option<HWND>>,
    /// The toolbar's monitor and its physical pixels per DIP.
    toolbar: Cell<Option<(RECT, f32)>>,
    toolbar_position: ToolbarPosition,
    /// What a region drawn or a window picked with the pointer leads to at once.
    after_selecting: AfterCapture,
    focus: Cell<ToolbarControl>,
    mirror: Mirror,
    palette: Palette,
    /// The Options menu as it stands, read each time it opens.
    options: Box<dyn Fn() -> Vec<OptionsEntry>>,
    /// The shortcuts of each action another program left with no key, as `take_keys` names them.
    unavailable: RefCell<Vec<String>>,
}

impl Shared {
    fn send(&self, event: OverlayEvent) {
        if let Ok(mut listener) = self.listener.try_borrow_mut() {
            listener(event);
        }
    }

    fn select(&self, selected: Option<RECT>) {
        self.reselect(selected, None);
    }

    /// Sets the selection and repaints only what it shows on: the monitors the old or the new
    /// selection, or the pointer now or at `pointer_before` while it drags, reach, and the
    /// toolbar's. Every other monitor draws the same dimmed capture before and after.
    fn reselect(&self, selected: Option<RECT>, pointer_before: Option<POINT>) {
        let before = self.selected.replace(selected);
        let pointer = self.gesture.get().map(|gesture| gesture.pointer);
        let at = |point: POINT| RECT {
            left: point.x,
            top: point.y,
            right: point.x + 1,
            bottom: point.y + 1,
        };
        let reached: Vec<RECT> = [before, selected]
            .into_iter()
            .flatten()
            .chain([pointer_before, pointer].into_iter().flatten().map(at))
            .collect();
        self.repaint(Some(&reached));
    }

    /// Repaints every window and tells UI Automation what the toolbar now shows.
    fn changed(&self) {
        self.repaint(None);
    }

    /// Tells UI Automation what the toolbar now shows and repaints the toolbar's window and
    /// each window whose monitor comes within a selection handle of one of `reached`, or every
    /// window when it is None.
    fn repaint(&self, reached: Option<&[RECT]>) {
        self.mirror
            .show(self.toolbar().map(|placed| (placed, self.focus.get())));
        self.mirror.show_pick(match self.mode.get() {
            Mode::Window {
                hovered: Some(pick),
            } => Some((self.spoken(pick), self.frame(pick))),
            Mode::Window { hovered: None } | Mode::Region { .. } => None,
        });
        let toolbar = self.toolbar_window.get();
        for (&window, capture) in self.windows.borrow().iter().zip(self.captures.iter()) {
            let shown = Some(window) == toolbar
                || reached.is_none_or(|reached| {
                    reached.iter().any(|&area| {
                        screen_rect(grown(area, PAST_SELECTION))
                            .overlap(screen_rect(capture.bounds))
                            .is_some()
                    })
                });
            if shown {
                // SAFETY: invalidating this thread's own window; a failure only skips one
                // repaint.
                let _ = unsafe { InvalidateRect(Some(window), None, false) };
            }
        }
    }

    /// Where the toolbar sits for the current selection, if its monitor can hold it.
    fn toolbar(&self) -> Option<Layout> {
        let (monitor, scale) = self.toolbar.get()?;
        toolbar::layout(
            Toolbar::Overlay,
            monitor,
            self.selected.get(),
            scale,
            self.toolbar_position,
        )
    }

    /// Moves the toolbar to `window`, which shows `monitor` at `scale`, unless it is there.
    fn host_toolbar(&self, window: HWND, monitor: RECT, scale: f32) {
        let before = self.toolbar_window.replace(Some(window));
        if before == Some(window) {
            return;
        }
        // A screen reader holding the old window's toolbar asks the new one instead.
        if let Some(before) = before {
            automation::forget(before);
        }
        self.toolbar.set(Some((monitor, scale)));
        self.changed();
    }

    /// A selection made with the pointer is copied or edited at once when After capture says so.
    fn selected_with_pointer(&self) {
        match self.after_selecting {
            AfterCapture::ShowToolbar => {}
            AfterCapture::Copy => self.choose(ToolbarControl::Copy),
            AfterCapture::OpenEditor => self.choose(ToolbarControl::Edit),
        }
    }

    fn press(&self, key: Key) {
        if let Mode::Window { hovered } = self.mode.get() {
            return self.press_picking(key, hovered);
        }
        match (key, self.selected.get()) {
            (Key::SwitchMode, _) => {
                self.mode.set(Mode::Window { hovered: None });
                self.select(None);
            }
            (Key::Choose(control), _) => self.choose(control),
            (Key::Press, _) => self.choose(self.focus.get()),
            (Key::Focus(direction), _) => {
                let off = |control| self.mirror.off(control).is_some();
                self.focus(Toolbar::Overlay.step(self.focus.get(), direction, off));
            }
            (Key::Nudge(dx, dy), Some(selected)) => self.select(Some(nudged(selected, dx, dy))),
            (Key::Nudge(..) | Key::SaveAs, None) => {}
            (Key::SaveAs, Some(selected)) => self.send(OverlayEvent::SaveAs(selected)),
        }
    }

    fn focus(&self, control: ToolbarControl) {
        self.focus.set(control);
        self.changed();
        if let Some(window) = self.toolbar_window.get() {
            // A change not raised is safe to drop: the tree already holds the focus for a
            // screen reader that looks.
            let _unraised = automation::raise(window, &self.mirror, Change::Focus(control));
            // The overlay never holds the system focus, so a focus event alone may go
            // unspoken; a notification is voiced without it.
            let _unannounced = automation::announce(
                window,
                &self.mirror,
                &format!("{}, button", toolbar::name(control)),
                "Flickmark.ToolbarFocus",
            );
        }
    }

    /// The Options menu over the toolbar. The overlay's keys are hotkeys, which would
    /// take Esc, Enter, Tab and the arrows from the menu, so they are let go while it shows.
    fn options_menu(&self) {
        let Some(button) = self
            .toolbar()
            .map(|layout| layout.area(ToolbarControl::Options))
        else {
            return;
        };
        let entries = (self.options)();
        match self.without_keys(|| options::pick(button, &entries).map_err(Error::Window)) {
            Ok(Some(item)) => self.send(OverlayEvent::Options(item)),
            Ok(None) => {}
            Err(error) => self.send(OverlayEvent::OptionsFailed(error)),
        }
    }

    /// Runs `modal` with the overlay's keys given back to Windows, and takes them again after.
    fn without_keys<T>(&self, modal: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let first = self
            .windows
            .borrow()
            .first()
            .copied()
            .ok_or(Error::NoCaptures)?;
        free_keys(first);
        let done = modal();
        *self.unavailable.borrow_mut() = take_keys(first)?;
        done
    }

    /// Cancel always closes; the others need a selection to act on.
    fn choose(&self, control: ToolbarControl) {
        match (control, self.selected.get()) {
            (ToolbarControl::Cancel, _) => self.send(OverlayEvent::Cancelled),
            (ToolbarControl::Copy, Some(selected)) => self.send(OverlayEvent::Copy(selected)),
            (ToolbarControl::Save, Some(selected)) => self.send(OverlayEvent::Save(selected)),
            (ToolbarControl::Edit, Some(selected)) => self.send(OverlayEvent::Edit(selected)),
            (ToolbarControl::Copy | ToolbarControl::Save | ToolbarControl::Edit, None) => {}
            (ToolbarControl::Options, _) => self.options_menu(),
            (ToolbarControl::Mode(_) | ToolbarControl::Timer | ToolbarControl::Capture, _) => {
                unreachable!("the overlay toolbar shows no capture panel control")
            }
        }
    }
}

/// How the overlay opens on the frozen screen: the selection it starts with, the windows W
/// can pick, whether Save is off, where the toolbar sits and what a selection made with the
/// pointer does. The default is none of them, the toolbar at the bottom, and nothing.
#[derive(Default)]
pub struct Opening {
    /// The selection the overlay opens with.
    pub selected: Option<RECT>,
    /// The windows W switches to picking from, as [`crate::capture::pickable_windows`] listed
    /// them at the freeze.
    pub pickable: Vec<Pickable>,
    /// With saving off, the toolbar shows Save greyed, out of Tab order, with
    /// [`flickmark_core::saving_off_notice`] for this reason as its accessible help text;
    /// choosing it still sends [`OverlayEvent::Save`].
    pub saving_off: Option<SavingOff>,
    pub toolbar_position: ToolbarPosition,
    pub after_selecting: AfterCapture,
}

/// One topmost, never-activated window per monitor, each showing that monitor's frozen
/// capture dimmed by 40%, with one selection drawn, moved and resized across them.
/// Its keys are hotkeys only while it is up, because a window that never activates
/// gets no key input.
///
/// Dropping it closes every window and gives its keys back.
pub struct Overlay {
    windows: Vec<HWND>,
    shared: Rc<Shared>,
    stages: Stages,
}

impl Overlay {
    /// Makes and drops what the first overlay on this thread would otherwise pay to start
    /// Direct2D and DirectWrite, with no window ever shown.
    ///
    /// # Errors
    ///
    /// [`Error::Window`] if Direct2D, DirectWrite or the hidden window cannot be made; the
    /// overlay then most likely cannot open either.
    pub fn prewarm() -> Result<(), Error> {
        Self::prewarm_marked(|_| ())
    }

    /// [`Overlay::prewarm`], calling `mark` with each part's name as it ends.
    pub(crate) fn prewarm_marked(mut mark: impl FnMut(&'static str)) -> Result<(), Error> {
        register_class()?;
        mark("class");
        let factory = crate::render_target::factory().map_err(Error::Window)?;
        mark("factory");
        let palette = Palette::current().map_err(Error::Window)?;
        mark("palette");
        window::prewarm(&factory, &palette, &mut mark).map_err(Error::Window)
    }

    /// Shows `captures`, one window per monitor at that monitor's physical bounds, opened as
    /// `opening` says.
    ///
    /// # Errors
    ///
    /// [`Error::Window`] if a window or its Direct2D surface cannot be made;
    /// [`Error::Monitor`] if the pointer's position or its monitor's DPI cannot be read;
    /// [`Error::NoCaptures`] if `captures` is empty; [`Error::KeyRefused`] if Windows refuses a
    /// key for a reason other than another program holding it. A key another program holds
    /// does not stop it opening: see [`Overlay::unavailable_shortcuts`].
    pub fn show(
        captures: &Arc<Vec<MonitorImage>>,
        Opening {
            selected,
            pickable,
            saving_off,
            toolbar_position,
            after_selecting,
        }: Opening,
        options: impl Fn() -> Vec<OptionsEntry> + 'static,
        on_event: impl FnMut(OverlayEvent) + 'static,
    ) -> Result<Self, Error> {
        let mut stages = Stages::new();
        register_class()?;
        let factory = crate::render_target::factory().map_err(Error::Window)?;
        stages.mark("factory");
        let host = toolbar_monitor(captures).map_err(Error::Monitor)?;
        let toolbar = match host {
            Some(capture) => Some((
                capture.bounds,
                dpi_scale(capture.bounds).map_err(Error::Monitor)?,
            )),
            None => None,
        };
        let shared = Rc::new(Shared {
            listener: RefCell::new(Box::new(on_event)),
            selected: Cell::new(selected),
            gesture: Cell::new(None),
            mode: Cell::new(Mode::Region { hovered: None }),
            pickable,
            captures: Arc::clone(captures),
            monitors: captures
                .iter()
                .map(|capture| screen_rect(capture.bounds))
                .collect(),
            windows: RefCell::new(Vec::with_capacity(captures.len())),
            toolbar_window: Cell::new(None),
            toolbar: Cell::new(toolbar),
            toolbar_position,
            after_selecting,
            focus: Cell::new(toolbar::primary(Toolbar::Overlay)),
            mirror: Mirror::new(Toolbar::Overlay, saving_off),
            palette: Palette::current().map_err(Error::Window)?,
            options: Box::new(options),
            unavailable: RefCell::new(Vec::new()),
        });
        shared.changed();
        stages.mark("shared");
        let mut overlay = Self {
            windows: Vec::with_capacity(captures.len()),
            shared: Rc::clone(&shared),
            stages,
        };
        for (index, capture) in captures.iter().enumerate() {
            let hosts_toolbar = host.is_some_and(|host| std::ptr::eq(host, capture));
            let window = open_window(&factory, index, &shared, hosts_toolbar, &mut overlay.stages)?;
            if hosts_toolbar {
                shared.toolbar_window.set(Some(window));
            }
            overlay.windows.push(window);
            shared.windows.borrow_mut().push(window);
        }
        let first = *overlay.windows.first().ok_or(Error::NoCaptures)?;
        *shared.unavailable.borrow_mut() = take_keys(first)?;
        overlay.stages.mark("keys");
        for &window in &overlay.windows {
            // SAFETY: `window` was created above.
            let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
            overlay.stages.mark("shown");
            // Show paints the first frame before it returns, so timing show times visibility.
            // SAFETY: `window` was created above on this thread.
            unsafe { UpdateWindow(window) }
                .ok()
                .map_err(Error::Window)?;
            overlay.stages.mark("window_shown");
        }
        Ok(overlay)
    }

    /// How long each step of opening took.
    #[must_use]
    pub fn stages(&self) -> &Stages {
        &self.stages
    }

    /// Starts picking a window, as W does: the window capture hotkey opens the overlay
    /// this way.
    pub fn pick_window(&self) {
        self.shared.press(Key::SwitchMode);
    }

    /// Closes the overlay with a 120 ms fade that this thread's message loop runs, or at once
    /// when Windows' Animation effects is off, and returns at once. `failed` gets the error
    /// that stopped the fade; the overlay is closed either way. Dropping it instead closes it
    /// at once, as a handoff to the editor should.
    pub fn close(self, failed: impl FnOnce(windows::core::Error) + 'static) {
        self.free_hotkeys();
        let windows = self.windows.clone();
        fade::fade_and_drop(self, windows, failed);
    }

    fn free_hotkeys(&self) {
        if let Some(&first) = self.windows.first() {
            free_keys(first);
        }
    }

    /// Save folder...: the folder dialog, owned by the toolbar's window, and the folder
    /// chosen, or None when it was cancelled. The overlay's keys are let go while it shows.
    ///
    /// # Errors
    ///
    /// [`Error::Window`] if the dialog cannot show; [`Error::KeyRefused`] if Windows refuses a
    /// key taken back after it for a reason other than another program holding it.
    pub fn choose_folder(&self) -> Result<Option<PathBuf>, Error> {
        let owner = self
            .shared
            .toolbar_window
            .get()
            .or_else(|| self.windows.first().copied());
        let owner = owner.ok_or(Error::NoCaptures)?;
        self.shared
            .without_keys(|| options::choose_folder(owner).map_err(Error::Window))
    }

    /// The shortcuts that do nothing while this overlay is up because another program holds
    /// every key of their action, such as `Shift+S or Ctrl+Shift+S`; empty when each works.
    #[must_use]
    pub fn unavailable_shortcuts(&self) -> Vec<String> {
        self.shared.unavailable.borrow().clone()
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.free_hotkeys();
        for &window in &self.windows {
            // SAFETY: each window belongs to this thread and is destroyed once, here.
            let destroyed = unsafe { DestroyWindow(window) };
            debug_assert!(destroyed.is_ok(), "an overlay window is destroyed once");
        }
    }
}

/// The capture under the pointer, or the first when the pointer is on none.
fn toolbar_monitor(captures: &[MonitorImage]) -> windows::core::Result<Option<&MonitorImage>> {
    let mut pointer = POINT::default();
    // SAFETY: `pointer` is writable.
    unsafe { GetCursorPos(&raw mut pointer) }?;
    let found = captures
        .iter()
        .find(|capture| screen_rect(capture.bounds).holds(screen_point(pointer)));
    Ok(found.or(captures.first()))
}

#[cfg(test)]
pub(crate) mod tests;
