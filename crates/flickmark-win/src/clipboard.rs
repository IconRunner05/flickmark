use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
#[cfg(any(test, feature = "field-test"))]
use windows::Win32::System::DataExchange::GetClipboardData;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
#[cfg(any(test, feature = "field-test"))]
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_DIBV5;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{PCWSTR, w};

use crate::allocator::{leave_out_of_dumps, put_back_in_dumps, wipe};
use crate::log::LogFailure;

/// How many times a copy tries to open the clipboard while another program holds it, and the
/// wait between tries: 10 tries over 90 ms, inside the copy budget's 150 ms.
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_RETRY: Duration = Duration::from_millis(10);

/// A packed `CF_DIBV5` written straight into the movable global block the clipboard takes,
/// so a copy makes no second copy of it. Until [`copy_image`] hands it to the clipboard it is
/// left out of crash dumps, and if it is dropped instead it is wiped before it is freed, as
/// the allocator does for its own large blocks.
pub struct ClipboardBitmap {
    block: HGLOBAL,
    /// The block's bytes, locked for as long as this owns them, so the block never moves.
    bytes: NonNull<u8>,
    size: usize,
}

// SAFETY: the global functions are wrappers over the heap functions on the process's default
// heap ("Global and Local Functions",
// https://learn.microsoft.com/windows/win32/memory/global-and-local-functions), and that heap
// serializes access, so threads may allocate, lock and free its blocks at once (HeapCreate
// remarks, https://learn.microsoft.com/windows/win32/api/heapapi/nf-heapapi-heapcreate). A
// `ClipboardBitmap` is not `Sync`, so one thread at a time holds the block. Only the UI
// thread, which opened the clipboard, calls SetClipboardData with it; once that succeeds the
// system owns the block and nothing of ours frees it.
unsafe impl Send for ClipboardBitmap {}

impl ClipboardBitmap {
    /// A bitmap of `size` zero bytes, for its caller to write through [`Self::bytes_mut`].
    ///
    /// # Errors
    ///
    /// The Windows error if the block cannot be allocated or locked.
    pub fn zeroed(size: usize) -> windows::core::Result<Self> {
        // SAFETY: the block is allocated for `size` bytes and freed if it cannot be locked.
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size)?;
            let Some(bytes) = NonNull::new(GlobalLock(block).cast::<u8>()) else {
                return Err(freed(block, windows::core::Error::from_thread()));
            };
            leave_out_of_dumps(bytes.as_ptr(), size);
            Ok(Self { block, bytes, size })
        }
    }

    /// The bitmap's bytes, all of them.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `bytes` is the locked start of a block of `size` bytes this owns alone.
        unsafe { std::slice::from_raw_parts_mut(self.bytes.as_ptr(), self.size) }
    }

    /// Puts the bitmap on the open clipboard as `CF_DIBV5`; a bitmap the clipboard refuses is
    /// wiped and freed.
    fn set(self) -> windows::core::Result<()> {
        let size = self.size;
        let block = self.into_unlocked_block();
        // SAFETY: the clipboard is open on this thread; the block is ours until
        // SetClipboardData takes it, and wiped and freed here if it does not.
        unsafe {
            SetClipboardData(u32::from(CF_DIBV5.0), Some(HANDLE(block.0)))
                .map(|_| ())
                .map_err(|error| wiped_and_freed(block, size, error))
        }
    }

    /// Gives up the block, unlocked and back in crash dumps, still allocated: whoever takes it,
    /// the clipboard or `wiped_and_freed`, frees it, and this bitmap no longer can.
    fn into_unlocked_block(self) -> HGLOBAL {
        let bitmap = ManuallyDrop::new(self);
        put_back_in_dumps(bitmap.bytes.as_ptr(), bitmap.size);
        // SAFETY: the block is ours and locked once, by `zeroed`; SetClipboardData needs it
        // unlocked. GlobalUnlock reports an error when the lock count reaches zero, which is
        // the expected outcome here.
        let _ = unsafe { GlobalUnlock(bitmap.block) };
        bitmap.block
    }
}

impl Drop for ClipboardBitmap {
    fn drop(&mut self) {
        put_back_in_dumps(self.bytes.as_ptr(), self.size);
        // SAFETY: the block is ours, locked once by `zeroed`, and no clipboard holds it; it is
        // wiped while still locked, then unlocked and freed once, here.
        unsafe {
            wipe(self.bytes.as_ptr(), self.size);
            // GlobalUnlock reports an error when the lock count reaches zero, which is the
            // expected outcome here.
            let _ = GlobalUnlock(self.block);
            let freed = free(self.block);
            debug_assert!(freed.is_ok(), "a clipboard bitmap of ours frees");
        }
    }
}

/// Replaces the clipboard's contents with one image in two formats: `bitmap`, a
/// packed `CF_DIBV5`, and `png`, a PNG file under the registered "PNG" format.
///
/// # Errors
///
/// The Windows error if another program holds the clipboard or Windows refuses the data.
pub fn copy_image(
    bitmap: ClipboardBitmap,
    png: &[u8],
    log: LogFailure,
) -> windows::core::Result<()> {
    let png_format = png_format()?;
    while_open(log, || {
        // SAFETY: the clipboard is open on this thread for the whole call.
        unsafe { EmptyClipboard() }?;
        bitmap.set()?;
        set(png_format, png)
    })
}

pub(crate) fn png_format() -> windows::core::Result<u32> {
    registered(w!("PNG"))
}

/// The clipboard format Windows registers under `name`, the same in every program.
pub(crate) fn registered(name: PCWSTR) -> windows::core::Result<u32> {
    // SAFETY: the caller's name is a 'static NUL-terminated string.
    match unsafe { RegisterClipboardFormatW(name) } {
        0 => Err(windows::core::Error::from_thread()),
        format => Ok(format),
    }
}

/// Empties the clipboard and puts each `(format, bytes)` on it. A format that fails leaves
/// the ones before it on the clipboard.
#[cfg(feature = "field-test")]
pub(crate) fn replace_with(formats: &[(u32, &[u8])], log: LogFailure) -> windows::core::Result<()> {
    while_open(log, || {
        // SAFETY: the clipboard is open on this thread for the whole call.
        unsafe { EmptyClipboard() }?;
        formats
            .iter()
            .try_for_each(|&(format, bytes)| set(format, bytes))
    })
}

/// Runs `work` with the clipboard open on a message-only window of this thread's, then
/// closes it. A clipboard opened on no window has no owner after `EmptyClipboard`, so another
/// program can open it in the middle of the write and `SetClipboardData` fails; opened on a
/// window, the other program is refused until it is closed. A clipboard another program
/// holds is tried [`OPEN_ATTEMPTS`] times.
fn while_open<T>(
    log: LogFailure,
    work: impl FnOnce() -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    // SAFETY: STATIC is a system class, and a message-only window needs no instance.
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }?;
    let done = open_on(window).and_then(|()| {
        let worked = work();
        // SAFETY: the clipboard was opened on this thread by open_on.
        let closed = unsafe { CloseClipboard() };
        after_cleanup(worked, closed, "clipboard not_closed", log)
    });
    // SAFETY: the window was created above on this thread and is destroyed once, here.
    let destroyed = unsafe { DestroyWindow(window) };
    after_cleanup(done, destroyed, "clipboard_window not_destroyed", log)
}

/// `done`, or `cleanup`'s failure if only that failed. With both failed the caller gets `done`'s
/// failure and `cleanup`'s goes to `log` under `event`.
fn after_cleanup<T>(
    done: windows::core::Result<T>,
    cleanup: windows::core::Result<()>,
    event: &'static str,
    log: LogFailure,
) -> windows::core::Result<T> {
    match (done, cleanup) {
        (Err(failed), Err(cleanup_failed)) => {
            log(event, &cleanup_failed);
            Err(failed)
        }
        (done, cleanup) => done.and_then(|value| cleanup.map(|()| value)),
    }
}

fn open_on(window: HWND) -> windows::core::Result<()> {
    let mut attempt = 1;
    loop {
        // SAFETY: `window` is a live window of this thread.
        match unsafe { OpenClipboard(Some(window)) } {
            Ok(()) => return Ok(()),
            Err(_) if attempt < OPEN_ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(OPEN_RETRY);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Puts `bytes` on the open clipboard as `format`. The clipboard owns the block only once
/// `SetClipboardData` takes it, so a failure frees it here.
fn set(format: u32, bytes: &[u8]) -> windows::core::Result<()> {
    let block = global(bytes)?;
    // SAFETY: `block` is ours until SetClipboardData takes it, and freed here if it does not.
    unsafe {
        SetClipboardData(format, Some(HANDLE(block.0)))
            .map(|_| ())
            .map_err(|error| freed(block, error))
    }
}

/// A movable global block holding a copy of `bytes`, owned by the caller.
pub(crate) fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    // SAFETY: the block is allocated for `bytes.len()` bytes and written only through a
    // non-null lock of it; it is freed if it cannot be locked.
    unsafe {
        let block: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let target = GlobalLock(block).cast::<u8>();
        if target.is_null() {
            return Err(freed(block, windows::core::Error::from_thread()));
        }
        target.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        // GlobalUnlock reports an error when the lock count reaches zero, which is
        // the expected outcome here.
        let _ = GlobalUnlock(block);
        Ok(block)
    }
}

/// The block the clipboard holds as `format`, whole: Windows may round it up past the bytes
/// that were put there.
#[cfg(any(test, feature = "field-test"))]
pub(crate) fn read(format: u32) -> windows::core::Result<Vec<u8>> {
    while_open(&|_, _| {}, || {
        // SAFETY: the clipboard is open on this thread; the block is read only while locked
        // and only within its own size.
        unsafe {
            let block = HGLOBAL(GetClipboardData(format)?.0);
            let start = GlobalLock(block).cast::<u8>();
            if start.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            let bytes = std::slice::from_raw_parts(start, GlobalSize(block)).to_vec();
            // GlobalUnlock reports an error when the lock count reaches zero, which is
            // the expected outcome here.
            let _ = GlobalUnlock(block);
            Ok(bytes)
        }
    })
}

/// Wipes the `size` bytes of `block`, frees it and gives back `error`, the failure that kept
/// the clipboard from taking it. A block that will not lock is freed unwiped.
unsafe fn wiped_and_freed(
    block: HGLOBAL,
    size: usize,
    error: windows::core::Error,
) -> windows::core::Error {
    // SAFETY: the caller owns `block`, unlocked, of `size` bytes, and no clipboard holds it.
    unsafe {
        if let Some(bytes) = NonNull::new(GlobalLock(block).cast::<u8>()) {
            wipe(bytes.as_ptr(), size);
            // GlobalUnlock reports an error when the lock count reaches zero, which is the
            // expected outcome here.
            let _ = GlobalUnlock(block);
        }
        freed(block, error)
    }
}

/// Frees `block` and gives back `error`, the failure that kept the clipboard from taking it.
unsafe fn freed(block: HGLOBAL, error: windows::core::Error) -> windows::core::Error {
    // SAFETY: the caller owns `block`, unlocked, and no clipboard holds it. A block that will
    // not free is lost whatever is done, so `error` is the one the caller can act on.
    let _ = unsafe { free(block) };
    error
}

/// Frees `block`. `GlobalFree` gives back NULL when it frees and the handle when it cannot
/// (<https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-globalfree>), and the
/// binding reads that NULL as an error and the handle as a value, so they are swapped back here.
unsafe fn free(block: HGLOBAL) -> windows::core::Result<()> {
    // SAFETY: the caller owns `block` and frees it once.
    match unsafe { GlobalFree(Some(block)) } {
        Err(_freed) => Ok(()),
        Ok(_still_held) => Err(windows::core::Error::from_thread()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use windows::Win32::Foundation::{E_ABORT, E_FAIL};

    use super::*;

    #[test]
    fn a_cleanup_that_fails_after_a_failed_step_is_logged_and_the_step_is_the_error() {
        let events = RefCell::new(Vec::new());
        let log: LogFailure = &|event, _| events.borrow_mut().push(event);
        let step = Err::<(), _>(windows::core::Error::from(E_FAIL));
        let cleanup = Err(windows::core::Error::from(E_ABORT));
        let answer = after_cleanup(step, cleanup, "cleanup not_done", log);
        assert_eq!(answer.err().map(|error| error.code()), Some(E_FAIL));
        assert_eq!(*events.borrow(), ["cleanup not_done"]);
    }

    #[test]
    fn a_bitmap_given_up_for_the_clipboard_is_left_allocated_and_unwiped() {
        let mut bitmap = ClipboardBitmap::zeroed(4096).expect("a 4096-byte block");
        bitmap.bytes_mut().fill(0xAB);
        let block = bitmap.into_unlocked_block();
        // SAFETY: the block was given up above and is ours to read and free; it is read only
        // while locked and within the 4096 bytes asked for.
        unsafe {
            let bytes = NonNull::new(GlobalLock(block).cast::<u8>()).expect("the block locks");
            let kept = std::slice::from_raw_parts(bytes.as_ptr(), 4096).to_vec();
            // GlobalUnlock reports an error when the lock count reaches zero, which is the
            // expected outcome here.
            let _ = GlobalUnlock(block);
            assert!(free(block).is_ok(), "the block was still ours to free");
            assert!(
                kept.iter().all(|&byte| byte == 0xAB),
                "the bytes are as written"
            );
        }
    }

    #[test]
    fn copy_puts_the_bitmap_and_the_png_on_the_clipboard_unchanged() {
        let bitmap: Vec<u8> = (0..=255).collect();
        let png: Vec<u8> = (0..=255).rev().collect();
        let mut written = ClipboardBitmap::zeroed(bitmap.len()).expect("a 256-byte block");
        written.bytes_mut().copy_from_slice(&bitmap);
        copy_image(written, &png, &|_, _| {}).expect("the clipboard takes the image");
        let bitmap_read = read(u32::from(CF_DIBV5.0)).expect("the bitmap is on the clipboard");
        let png_read = read(png_format().expect("PNG registers")).expect("the PNG is too");
        assert_eq!(bitmap_read[..bitmap.len()], bitmap);
        assert_eq!(png_read[..png.len()], png);
    }
}
