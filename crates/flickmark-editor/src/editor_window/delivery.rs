use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use flickmark_core::{Delivered, DeliveryError, Document, Output, delivery_notice, save_as_notice};
use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures::future::poll_fn;
use gpui::{App, Context, Task, Window};

use super::EditorView;
use crate::Log;

type Outcome = Result<Delivered, DeliveryError>;
/// What a delivery calls with its outcome once it has landed.
pub type Landed = Box<dyn FnOnce(Result<Delivered, DeliveryError>)>;
type Deliver = Box<dyn Fn(Output, &Document, Landed)>;
type FailedAfterClose = Rc<dyn Fn(DeliveryError)>;
type SaveTo = Box<dyn Fn(&Path, &Document) -> Result<Delivered, DeliveryError>>;

/// Where Copy, Save and Save As send the edited screenshot, from the app.
pub struct Outputs {
    deliver: Deliver,
    failed_after_close: FailedAfterClose,
    save_as_start: Box<dyn Fn() -> Result<(PathBuf, String), DeliveryError>>,
    save_to: SaveTo,
}

impl Outputs {
    /// Ctrl+C and Ctrl+S hand the document to `deliver`, with what to call once the delivery
    /// has landed, at once or later on GPUI's thread; the editor shows each outcome in the
    /// order it lands. A delivery that fails once its editor has closed goes to
    /// `failed_after_close` instead, on GPUI's thread.
    /// Ctrl+Shift+S opens the save dialog on the folder and file name `save_as_start` gives at
    /// that moment, or shows why it cannot, and hands the document and the confirmed path to
    /// `save_to`.
    pub fn new(
        deliver: impl Fn(Output, &Document, Landed) + 'static,
        failed_after_close: impl Fn(DeliveryError) + 'static,
        save_as_start: impl Fn() -> Result<(PathBuf, String), DeliveryError> + 'static,
        save_to: impl Fn(&Path, &Document) -> Result<Delivered, DeliveryError> + 'static,
    ) -> Self {
        Self {
            deliver: Box::new(deliver),
            failed_after_close: Rc::new(failed_after_close),
            save_as_start: Box::new(save_as_start),
            save_to: Box::new(save_to),
        }
    }
}

/// Where the editor's screenshot goes, and the outcomes landing from there.
pub(super) struct Delivery {
    outputs: Outputs,
    landings: Landings,
}

impl Delivery {
    pub(super) fn new(outputs: Outputs, log: Log, cx: &mut Context<EditorView>) -> Self {
        let landings = Landings::new(log, Rc::clone(&outputs.failed_after_close), cx);
        Self { outputs, landings }
    }
}

/// Shows each delivery's outcome as it lands, in the editor that asked for it, and passes a
/// failure on once the editor has closed.
struct Landings {
    sender: UnboundedSender<Outcome>,
    waiting: Rc<RefCell<UnboundedReceiver<Outcome>>>,
    after_close: AfterClose,
    _shown: Task<()>,
}

impl Landings {
    fn new(log: Log, failed: FailedAfterClose, cx: &mut Context<EditorView>) -> Self {
        let (sender, waiting) = mpsc::unbounded();
        let waiting = Rc::new(RefCell::new(waiting));
        let after_close = AfterClose { log, failed };
        let (next, closed) = (Rc::clone(&waiting), after_close.clone());
        let shown = cx.spawn(async move |view, cx| {
            // Borrowed only while polled, so a close can take what is still waiting.
            while let Some(outcome) =
                poll_fn(|context| next.borrow_mut().poll_next_unpin(context)).await
            {
                let notice = delivery_notice(&outcome);
                let shown = view.update(cx, |view, cx| {
                    view.notice = Some(notice.into());
                    cx.notify();
                });
                if shown.is_err() {
                    closed.landed(outcome);
                }
            }
        });
        Self {
            sender,
            waiting,
            after_close,
            _shown: shown,
        }
    }

    fn landed(&self) -> Landed {
        let sender = self.sender.clone();
        let after_close = self.after_close.clone();
        Box::new(move |outcome| {
            if let Err(refused) = sender.unbounded_send(outcome) {
                after_close.landed(refused.into_inner());
            }
        })
    }
}

impl Drop for Landings {
    fn drop(&mut self) {
        let mut waiting = self.waiting.borrow_mut();
        waiting.close();
        while let Ok(outcome) = waiting.try_recv() {
            self.after_close.landed(outcome);
        }
    }
}

/// What becomes of an outcome that lands once its editor has closed.
#[derive(Clone)]
struct AfterClose {
    log: Log,
    failed: FailedAfterClose,
}

impl AfterClose {
    fn landed(&self, outcome: Outcome) {
        (self.log)("delivery window_closed");
        if let Err(error) = outcome {
            (self.failed)(error);
        }
    }
}

impl EditorView {
    pub(super) fn deliver(&mut self, output: Output) {
        if let Some(Delivery { outputs, landings }) = &self.delivery {
            (outputs.deliver)(output, &self.document, landings.landed());
        }
    }

    /// The dialog runs after this key's dispatch, as GPUI's own task, so it never
    /// re-enters GPUI from inside an event.
    pub(super) fn save_as(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Delivery { outputs, .. }) = &self.delivery else {
            return;
        };
        let (folder, name) = match (outputs.save_as_start)() {
            Ok(start) => start,
            Err(error) => {
                self.notice = Some(delivery_notice(&Err(error)).into());
                return;
            }
        };
        let log = Rc::clone(&self.log);
        let closed = Rc::clone(&self.log);
        let dialog = ask_save_path(cx, &folder, &name, move |event| log(event));
        self.save_as = Some(cx.spawn_in(window, async move |view, cx| {
            let chosen = dialog.await;
            if view
                .update(cx, |view, cx| view.save_to(chosen, cx))
                .is_err()
            {
                closed("save_as window_closed");
            }
        }));
    }

    fn save_to(&mut self, chosen: Option<Result<PathBuf, DeliveryError>>, cx: &mut Context<Self>) {
        self.save_as = None;
        let Some(Delivery { outputs, .. }) = &self.delivery else {
            return;
        };
        let document = &self.document;
        if let Some(notice) = save_as_notice(chosen, |path| (outputs.save_to)(path, document)) {
            self.notice = Some(notice.into());
            cx.notify();
        }
    }
}

/// Opens the Save As dialog on `folder`, offering `name`. The answer is the path the
/// user confirmed, [`DeliveryError::NoSaveDialog`] if the dialog failed, or `None` for a cancel.
/// Why it failed goes to `log`.
pub fn ask_save_path<L: Fn(&'static str) + 'static>(
    cx: &App,
    folder: &Path,
    name: &str,
    log: L,
) -> impl Future<Output = Option<Result<PathBuf, DeliveryError>>> + use<L> {
    let dialog = cx.prompt_for_new_path(folder, Some(name));
    async move {
        match dialog.await {
            Ok(Ok(chosen)) => chosen.map(Ok),
            Ok(Err(_)) => {
                log("save_dialog not_opened");
                Some(Err(DeliveryError::NoSaveDialog))
            }
            Err(_) => {
                log("save_dialog no_answer");
                Some(Err(DeliveryError::NoSaveDialog))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use flickmark_core::KeyAction;
    use gpui::TestAppContext;

    use super::*;
    use crate::editor_window::editor_on;

    #[gpui::test]
    fn a_copy_says_it_copied_only_once_it_has_landed(cx: &mut TestAppContext) {
        let waiting: Rc<RefCell<Vec<Landed>>> = Rc::default();
        let asked = Rc::clone(&waiting);
        let outputs = Outputs::new(
            move |_, _, landed| asked.borrow_mut().push(landed),
            |_| {},
            || Err(DeliveryError::NoSaveDialog),
            |_, _| Err(DeliveryError::NoSaveDialog),
        );
        let (view, cx) = editor_on(cx, Some(outputs));
        let notice =
            |cx: &mut gpui::VisualTestContext| view.read_with(cx, |view, _| view.notice.clone());
        for _ in 0..2 {
            view.update_in(cx, |view, window, cx| view.act(KeyAction::Copy, window, cx));
        }
        cx.run_until_parked();
        assert_eq!(
            notice(cx),
            None,
            "nothing is shown while the copies are on their way"
        );
        let first = waiting.borrow_mut().remove(0);
        first(Err(DeliveryError::ClipboardBusy));
        cx.run_until_parked();
        assert_eq!(
            notice(cx),
            Some(delivery_notice(&Err(DeliveryError::ClipboardBusy)).into()),
            "the first copy to land shows its outcome"
        );
        let second = waiting.borrow_mut().remove(0);
        second(Ok(Delivered::Copied));
        cx.run_until_parked();
        assert_eq!(
            notice(cx),
            Some("Copied to the clipboard".into()),
            "a second copy pressed while the first was on its way is delivered too"
        );
    }

    #[gpui::test]
    fn a_copy_that_fails_once_its_editor_has_closed_still_says_so(cx: &mut TestAppContext) {
        let waiting: Rc<RefCell<Vec<Landed>>> = Rc::default();
        let failed: Rc<RefCell<Vec<DeliveryError>>> = Rc::default();
        let (asked, told) = (Rc::clone(&waiting), Rc::clone(&failed));
        let outputs = Outputs::new(
            move |_, _, landed| asked.borrow_mut().push(landed),
            move |error| told.borrow_mut().push(error),
            || Err(DeliveryError::NoSaveDialog),
            |_, _| Err(DeliveryError::NoSaveDialog),
        );
        let (view, cx) = editor_on(cx, Some(outputs));
        for _ in 0..3 {
            view.update_in(cx, |view, window, cx| view.act(KeyAction::Copy, window, cx));
        }
        let mut landings = std::mem::take(&mut *waiting.borrow_mut()).into_iter();
        let mut land = |outcome| landings.next().expect("three copies asked")(outcome);
        land(Err(DeliveryError::ClipboardBusy));
        drop(view);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        land(Err(DeliveryError::ImageNotMade));
        land(Ok(Delivered::Copied));
        cx.run_until_parked();
        assert_eq!(
            *failed.borrow(),
            [DeliveryError::ClipboardBusy, DeliveryError::ImageNotMade],
            "a failure landed but not yet shown, and one landing after the close, each reach \
             the app; the copy that worked does not"
        );
    }
}
