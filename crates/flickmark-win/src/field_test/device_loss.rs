//! Whether an open overlay draws on after Windows resets the graphics device under it: the field
//! test opens an overlay over a capture of the screen, waits for a reset forced from outside,
//! and keeps asking the overlay to repaint.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, TRUE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;
use windows::core::BOOL;

use super::pump_messages;
use crate::Error;
use crate::capture::{Method, capture_all};
use crate::overlay::{Opening, Overlay, OverlayEvent, taken_by_others};

/// How long the overlay is repainted after the device is lost, for the reset to finish and the
/// overlay's next paints to be seen.
const AFTER_LOSS: Duration = Duration::from_secs(5);
const REPAINT_EVERY: Duration = Duration::from_millis(100);

/// Why the overlay was not shown to survive a device reset.
#[derive(Debug, thiserror::Error)]
pub enum DeviceLossError {
    #[error("the screen could not be captured: {}", with_causes(.0))]
    NotCaptured(Error),
    #[error("the overlay could not open: {}", with_causes(.0))]
    NotOpened(Error),
    #[error("another program holds these overlay keys (modifiers+vk): {}", .0.join(", "))]
    KeysTaken(Vec<String>),
    #[error("the field test's own Direct3D device could not be made")]
    NoWitness(#[source] windows::core::Error),
    #[error("no device reset came within {0:?}")]
    NotLost(Duration),
    #[error("the overlay warned that it could not draw: {0}")]
    Warned(windows::core::Error),
}

/// Opens an overlay over a capture of every monitor, then repaints it until a Direct3D device
/// of the field test's own reports it was removed, which shows Windows reset the graphics
/// device, and for [`AFTER_LOSS`] after that. Returns how long after opening the reset came.
///
/// # Errors
///
/// [`DeviceLossError`] if the overlay does not open, no reset comes within `wait`, or the
/// overlay warns that it cannot draw at any point.
pub fn overlay_draws_on_after_a_device_reset(wait: Duration) -> Result<Duration, DeviceLossError> {
    let captures = capture_all(Method::GdiBitBlt).map_err(DeviceLossError::NotCaptured)?;
    let witness = witness_device().map_err(DeviceLossError::NoWitness)?;
    let warnings = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&warnings);
    let overlay = Overlay::show(
        &Rc::new(captures),
        Opening::default(),
        Vec::new,
        move |event| {
            if let OverlayEvent::DrawFailed(error) = event {
                heard.borrow_mut().push(error);
            }
        },
    )
    .map_err(|error| match error {
        Error::HotkeyTaken(_) => DeviceLossError::KeysTaken(taken_by_others()),
        other => DeviceLossError::NotOpened(other),
    })?;
    eprintln!("overlay open; reset the graphics device now");
    let repaint = || {
        repaint_this_threads_windows();
        pump_messages(REPAINT_EVERY);
        warnings
            .borrow_mut()
            .pop()
            .map_or(Ok(()), |error| Err(DeviceLossError::Warned(error)))
    };
    let opened = Instant::now();
    // SAFETY: the witness is a live device; the call only reads its state.
    while unsafe { witness.GetDeviceRemovedReason() }.is_ok() {
        if opened.elapsed() >= wait {
            return Err(DeviceLossError::NotLost(wait));
        }
        repaint()?;
    }
    let lost = Instant::now();
    while lost.elapsed() < AFTER_LOSS {
        repaint()?;
    }
    drop(overlay);
    Ok(lost - opened)
}

fn witness_device() -> windows::core::Result<ID3D11Device> {
    let mut device = None;
    // SAFETY: no adapter or software module is passed, and `device` is written once.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            None,
        )
    }?;
    Ok(device.expect("D3D11CreateDevice gives a device when it succeeds"))
}

fn repaint_this_threads_windows() {
    unsafe extern "system" fn invalidate(window: HWND, _: LPARAM) -> BOOL {
        // SAFETY: the window belongs to this thread; a failure only skips one repaint.
        let _ = unsafe { InvalidateRect(Some(window), None, false) };
        TRUE
    }
    // SAFETY: the callback only invalidates each window it is given.
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(invalidate), LPARAM(0)) };
}

/// `error` and each error under it, joined by ": ".
fn with_causes(error: &Error) -> String {
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(error);
    while let Some(next) = cause {
        write!(text, ": {next}").expect("writing to a String succeeds");
        cause = next.source();
    }
    text
}
