//! The question Exit asks while a copy or save is still running: quit anyway, or keep waiting,
//! over a bar of the work done so far. A task dialog on a thread of its own, so the UI thread
//! goes on landing deliveries while it shows, and so it can be closed from there.

use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::UI::Controls::{
    TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS, TASKDIALOGCONFIG, TD_WARNING_ICON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_SHOW_PROGRESS_BAR, TDM_CLICK_BUTTON,
    TDM_SET_PROGRESS_BAR_POS, TDM_SET_PROGRESS_BAR_RANGE, TDN_CREATED, TDN_DESTROYED, TDN_TIMER,
    TaskDialogIndirect,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SendMessageW, SetForegroundWindow};
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

use crate::struct_size;

/// The bar's full length: [`show`]'s `done` is the work done in thousandths.
const BAR_END: u16 = 1000;

const QUIT_ANYWAY: i32 = 100;
const KEEP_WAITING: i32 = 101;

/// What the user answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    QuitAnyway,
    /// Keep waiting, Enter, Esc or the close box, or the question closed by [`Closer::close`].
    KeepWaiting,
}

#[derive(Default)]
struct Shown {
    /// The dialog's window, from its creation to its destruction.
    window: Option<isize>,
    close_asked: bool,
}

/// What the dialog's callback reads, on the dialog's thread.
struct Callback {
    shown: Arc<Mutex<Shown>>,
    done: Box<dyn Fn() -> u16 + Send>,
}

/// Shows `instruction` and `content` with Quit anyway and Keep waiting, Keep waiting the
/// default, on a thread of its own that gives the answer to `answered`, or the Windows error if
/// the dialog could not be shown. About every 200 ms the bar moves to `done`, the share of the
/// work done in thousandths.
///
/// # Panics
///
/// If Windows cannot start a thread, as for any thread.
#[must_use]
pub fn show(
    instruction: String,
    content: String,
    done: Box<dyn Fn() -> u16 + Send>,
    answered: Box<dyn FnOnce(windows::core::Result<Answer>) + Send>,
) -> Closer {
    let shown = Arc::new(Mutex::new(Shown::default()));
    let callback = Callback {
        shown: Arc::clone(&shown),
        done,
    };
    // Not joined: the thread ends once it has handed its answer to `answered`.
    std::thread::Builder::new()
        .name(String::from("exit question"))
        .spawn(move || answered(ask(&instruction, &content, &callback)))
        .expect("Windows starts a thread for the exit question");
    Closer(shown)
}

/// Closes the question [`show`] put up, from any thread.
#[derive(Clone)]
pub struct Closer(Arc<Mutex<Shown>>);

impl Closer {
    /// Closes the question as Keep waiting would, now if it shows, or as soon as it does.
    ///
    /// # Errors
    ///
    /// The Windows error if the showing dialog would not take the message.
    pub fn close(&self) -> windows::core::Result<()> {
        let mut shown = lock(&self.0);
        if let Some(window) = shown.window {
            return click_keep_waiting(window);
        }
        shown.close_asked = true;
        Ok(())
    }

    #[cfg(test)]
    fn window(&self) -> Option<HWND> {
        lock(&self.0).window.map(window_handle)
    }
}

fn ask(instruction: &str, content: &str, callback: &Callback) -> windows::core::Result<Answer> {
    let (instruction, content) = (HSTRING::from(instruction), HSTRING::from(content));
    let (quit, wait) = (HSTRING::from("Quit anyway"), HSTRING::from("Keep waiting"));
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: QUIT_ANYWAY,
            pszButtonText: PCWSTR(quit.as_ptr()),
        },
        TASKDIALOG_BUTTON {
            nButtonID: KEEP_WAITING,
            pszButtonText: PCWSTR(wait.as_ptr()),
        },
    ];
    let mut config = TASKDIALOGCONFIG {
        cbSize: struct_size::<TASKDIALOGCONFIG>(),
        // Esc, Alt+F4 and the close box answer IDCANCEL with no Cancel button.
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SHOW_PROGRESS_BAR | TDF_CALLBACK_TIMER,
        pszWindowTitle: w!("Flickmark"),
        pszMainInstruction: PCWSTR(instruction.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: u32::try_from(buttons.len()).expect("two buttons"),
        pButtons: buttons.as_ptr(),
        nDefaultButton: KEEP_WAITING,
        pfCallback: Some(notified),
        lpCallbackData: std::ptr::from_ref(callback) as isize,
        ..Default::default()
    };
    config.Anonymous1.pszMainIcon = TD_WARNING_ICON;
    let mut pressed = 0;
    // SAFETY: the strings, the buttons and `callback` outlive the call, which returns only once
    // the dialog is destroyed, so the callback never reads them after they go.
    unsafe { TaskDialogIndirect(&raw const config, Some(&raw mut pressed), None, None) }?;
    Ok(if pressed == QUIT_ANYWAY {
        Answer::QuitAnyway
    } else {
        Answer::KeepWaiting
    })
}

unsafe extern "system" fn notified(
    window: HWND,
    notification: TASKDIALOG_NOTIFICATIONS,
    _: WPARAM,
    _: LPARAM,
    data: isize,
) -> HRESULT {
    // SAFETY: `data` is the `Callback` `ask` passed, which outlives the dialog.
    let callback = unsafe { &*(data as *const Callback) };
    match notification {
        TDN_CREATED => {
            // SAFETY: the dialog's own window, on its thread; MAKELPARAM(0, BAR_END).
            unsafe {
                SendMessageW(
                    window,
                    TDM_SET_PROGRESS_BAR_RANGE.0 as u32,
                    None,
                    Some(LPARAM(
                        isize::try_from(u32::from(BAR_END) << 16)
                            .expect("MAKELPARAM fits a pointer"),
                    )),
                );
            }
            set_bar(window, (callback.done)());
            // With no owner it would open behind whatever has focus. A refusal leaves it behind,
            // still answerable from the taskbar.
            // SAFETY: the dialog's own window.
            let _ = unsafe { SetForegroundWindow(window) };
            let mut shown = lock(&callback.shown);
            shown.window = Some(window.0 as isize);
            if shown.close_asked {
                // A dialog fails a message to itself only once it is destroyed, and then it has
                // closed anyway.
                let _ = click_keep_waiting(window.0 as isize);
            }
        }
        TDN_TIMER => set_bar(window, (callback.done)()),
        TDN_DESTROYED => lock(&callback.shown).window = None,
        _ => {}
    }
    S_OK
}

fn set_bar(window: HWND, position: u16) {
    // SAFETY: the dialog's own window, on its thread; the position is a plain number.
    unsafe {
        SendMessageW(
            window,
            TDM_SET_PROGRESS_BAR_POS.0 as u32,
            Some(WPARAM(usize::from(position.min(BAR_END)))),
            None,
        );
    }
}

fn click_keep_waiting(window: isize) -> windows::core::Result<()> {
    // SAFETY: the window is live: the caller holds the lock that TDN_DESTROYED takes before it
    // clears it. The message carries no pointers.
    unsafe {
        PostMessageW(
            Some(window_handle(window)),
            TDM_CLICK_BUTTON.0 as u32,
            WPARAM(KEEP_WAITING as usize),
            LPARAM(0),
        )
    }
}

fn window_handle(window: isize) -> HWND {
    HWND(window as *mut _)
}

fn lock(shown: &Mutex<Shown>) -> MutexGuard<'_, Shown> {
    shown
        .lock()
        .expect("no thread panics holding the exit question")
}

#[cfg(test)]
mod tests;
