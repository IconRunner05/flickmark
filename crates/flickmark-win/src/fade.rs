use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, KillTimer, LWA_ALPHA, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW,
    SystemParametersInfoW, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

const FADE: Duration = Duration::from_millis(120);
const FRAME_MILLISECONDS: u32 = 8;
/// The timer each fade runs on its first window.
const FADE_TIMER: usize = 0xFADE;

/// Windows fading out together, and what ends them.
struct Fading {
    windows: Vec<HWND>,
    started: Instant,
    /// Drops what owns the windows, which destroys them; given the error that cut the fade
    /// short, if one did.
    end: Box<dyn FnOnce(Option<windows::core::Error>)>,
}

thread_local! {
    static FADING: RefCell<Vec<Fading>> = const { RefCell::new(Vec::new()) };
}

/// Whether Windows' Animation effects setting is on.
///
/// # Errors
///
/// The error `SystemParametersInfoW` reports.
pub fn animations_on() -> windows::core::Result<bool> {
    let mut on = BOOL::default();
    // SAFETY: `on` is a writable BOOL, the size this action writes.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }?;
    Ok(on.as_bool())
}

/// The opacity `elapsed` into a fade out, or `None` once it has finished.
fn opacity(elapsed: Duration) -> Option<u8> {
    let left = FADE.checked_sub(elapsed).filter(|left| !left.is_zero())?;
    Some(u8::try_from(left.as_micros() * 255 / FADE.as_micros()).expect("left <= FADE"))
}

/// Drops `owner`, which destroys `windows`, after fading them out together over 120 ms, or at
/// once when Windows' Animation effects is off, and returns at once; this thread's message
/// loop runs the fade, and the windows let clicks through meanwhile. `failed` gets the error
/// that stopped the fade; `owner` is dropped either way.
pub(crate) fn fade_and_drop<T: 'static>(
    owner: T,
    windows: Vec<HWND>,
    failed: impl FnOnce(windows::core::Error) + 'static,
) {
    match animations_on() {
        Ok(true) => fade_out(
            windows,
            Box::new(move |error| {
                drop(owner);
                if let Some(error) = error {
                    failed(error);
                }
            }),
        ),
        Ok(false) => drop(owner),
        Err(error) => {
            drop(owner);
            failed(error);
        }
    }
}

/// Starts fading `windows` out together, click-through meanwhile. `end` runs once they are
/// clear, or at once with the error that stopped the fade, and drops what owns the windows.
pub(crate) fn fade_out(windows: Vec<HWND>, end: Box<dyn FnOnce(Option<windows::core::Error>)>) {
    let Some(&first) = windows.first() else {
        return end(None);
    };
    if let Err(error) = windows.iter().try_for_each(|&window| click_through(window)) {
        return end(Some(error));
    }
    // SAFETY: `first` belongs to this thread; its timer dies with it at the latest.
    if unsafe { SetTimer(Some(first), FADE_TIMER, FRAME_MILLISECONDS, Some(tick)) } == 0 {
        return end(Some(windows::core::Error::from_thread()));
    }
    FADING.with_borrow_mut(|fading| {
        fading.push(Fading {
            windows,
            started: Instant::now(),
            end,
        });
    });
}

/// Ends every fade on this thread at once and waits for the desktop to be drawn without them,
/// so a capture that starts next copies none of their windows.
///
/// # Errors
///
/// The error `DwmFlush` reports.
pub(crate) fn end_fades() -> windows::core::Result<()> {
    let ended = FADING.take();
    if ended.is_empty() {
        return Ok(());
    }
    for fading in ended {
        stop(&fading);
        (fading.end)(None);
    }
    // SAFETY: DwmFlush has no preconditions.
    unsafe { DwmFlush() }
}

fn click_through(window: HWND) -> windows::core::Result<()> {
    let added = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
    // SAFETY: `window` belongs to this thread. A failed style change shows as the
    // SetLayeredWindowAttributes error below, which needs WS_EX_LAYERED.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(
            window,
            GWL_EXSTYLE,
            style | isize::try_from(added).expect("the two styles fit"),
        );
        SetLayeredWindowAttributes(window, COLORREF(0), u8::MAX, LWA_ALPHA)?;
        RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_UPDATENOW).ok()
    }
}

unsafe extern "system" fn tick(first: HWND, _: u32, _: usize, _: u32) {
    let ended = FADING.with_borrow_mut(|fading| {
        let index = fading.iter().position(|each| each.windows[0] == first)?;
        let step = match opacity(fading[index].started.elapsed()) {
            Some(alpha) => fading[index].windows.iter().try_for_each(|&window| {
                // SAFETY: `window` was made layered when its fade started.
                unsafe { SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA) }
            }),
            None => return Some((fading.swap_remove(index), None)),
        };
        step.err()
            .map(|error| (fading.swap_remove(index), Some(error)))
    });
    if let Some((fading, error)) = ended {
        stop(&fading);
        (fading.end)(error);
    }
}

fn stop(fading: &Fading) {
    // SAFETY: the timer was set on this thread's window when the fade started.
    let stopped = unsafe { KillTimer(Some(fading.windows[0]), FADE_TIMER) };
    debug_assert!(stopped.is_ok(), "a fade's timer is stopped once");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_out_runs_from_opaque_to_clear_in_120_ms() {
        let at = |millis| opacity(Duration::from_millis(millis));
        assert_eq!(at(0), Some(255));
        assert_eq!(at(60), Some(127));
        assert!(at(119).is_some_and(|alpha| alpha < 3), "{:?}", at(119));
        assert_eq!(at(120), None);
        assert_eq!(at(500), None);
    }
}
