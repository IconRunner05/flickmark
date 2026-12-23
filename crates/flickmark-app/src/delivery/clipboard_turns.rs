use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use flickmark_core::DeliveryError;
use flickmark_win::clipboard::{ClipboardBitmap, copy_image};
use flickmark_win::log::LogFailure;

/// Copies' turns at the clipboard. Workers make copies ready side by side, and each copy
/// writes only once every copy asked before it has written or failed, so the newest copy
/// asked is the one left on the clipboard.
pub(crate) struct ClipboardTurns(Arc<Turns>);

type WriteClipboard =
    Box<dyn Fn(ClipboardBitmap, &[u8], LogFailure) -> Result<(), DeliveryError> + Send + Sync>;

struct Turns {
    issued: AtomicU64,
    line: Mutex<Line>,
    turned: Condvar,
    write: WriteClipboard,
}

#[derive(Default)]
struct Line {
    served: u64,
    /// Turns after `served` already over: written, or given up before their turn came.
    over: BTreeSet<u64>,
    waiting: usize,
}

impl Default for ClipboardTurns {
    fn default() -> Self {
        Self::writing_with(Box::new(|bitmap, png, log| {
            copy_image(bitmap, png, log).map_err(|cause| {
                log("clipboard not_copied", &cause);
                DeliveryError::ClipboardBusy
            })
        }))
    }
}

impl ClipboardTurns {
    pub(super) fn writing_with(write: WriteClipboard) -> Self {
        Self(Arc::new(Turns {
            issued: AtomicU64::new(0),
            line: Mutex::default(),
            turned: Condvar::new(),
            write,
        }))
    }

    /// The turn of a copy being asked for now, after every copy asked before it.
    pub(crate) fn ticket(&self) -> ClipboardTurn {
        ClipboardTurn {
            number: self.0.issued.fetch_add(1, Ordering::Relaxed),
            turns: Arc::clone(&self.0),
        }
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.0
            .line
            .lock()
            .expect("no thread panics in line")
            .waiting
    }
}

/// A copy's place in line at the clipboard. Dropped, its turn is over at once, written or not,
/// so a copy that fails before writing never holds up the copies after it and never waits.
pub(crate) struct ClipboardTurn {
    number: u64,
    turns: Arc<Turns>,
}

impl ClipboardTurn {
    pub(super) fn write(
        self,
        bitmap: ClipboardBitmap,
        png: &[u8],
        log: LogFailure,
    ) -> Result<(), DeliveryError> {
        self.wait_for_turn();
        (self.turns.write)(bitmap, png, log)
    }

    // An earlier turn always ends: its turn is dropped once its copy writes or fails, and a
    // panic ends the process, so this waits with no deadline. The thread pool adds a thread for
    // the earlier copy while this one waits
    // (<https://learn.microsoft.com/windows/win32/procthread/thread-pools#best-practices>).
    fn wait_for_turn(&self) {
        let mut line = self.turns.line.lock().expect("no thread panics in line");
        line.waiting += 1;
        while line.served != self.number {
            line = self
                .turns
                .turned
                .wait(line)
                .expect("no thread panics in line");
        }
        line.waiting -= 1;
    }
}

impl Drop for ClipboardTurn {
    fn drop(&mut self) {
        let mut guard = self.turns.line.lock().expect("no thread panics in line");
        let line = &mut *guard;
        line.over.insert(self.number);
        while line.over.remove(&line.served) {
            line.served += 1;
        }
        drop(guard);
        self.turns.turned.notify_all();
    }
}
