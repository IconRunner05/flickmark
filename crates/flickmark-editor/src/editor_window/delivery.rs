use std::path::{Path, PathBuf};
use std::rc::Rc;

use flickmark_core::{Delivered, DeliveryError, Document, Output, delivery_notice, save_as_notice};
use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedSender};
use gpui::{App, Context, Task, Window};

use super::EditorView;
use crate::Log;

type Outcome = Result<Delivered, DeliveryError>;
/// What a delivery calls with its outcome once it has landed.
pub type Landed = Box<dyn FnOnce(Result<Delivered, DeliveryError>)>;
type Deliver = Box<dyn Fn(Output, &Document, Landed)>;
type SaveTo = Box<dyn Fn(&Path, &Document) -> Result<Delivered, DeliveryError>>;

/// Where Copy, Save and Save As send the edited screenshot, from the app.
pub struct Outputs {
    deliver: Deliver,
    save_as_start: Box<dyn Fn() -> Result<(PathBuf, String), DeliveryError>>,
    save_to: SaveTo,
}

impl Outputs {
    /// Ctrl+C and Ctrl+S hand the document to `deliver`, with what to call once the delivery
    /// has landed, at once or later on GPUI's thread; the editor shows each outcome in the
    /// order it lands.
    /// Ctrl+Shift+S opens the save dialog on the folder and file name `save_as_start` gives at
    /// that moment, or shows why it cannot, and hands the document and the confirmed path to
    /// `save_to`.
    pub fn new(
        deliver: impl Fn(Output, &Document, Landed) + 'static,
        save_as_start: impl Fn() -> Result<(PathBuf, String), DeliveryError> + 'static,
        save_to: impl Fn(&Path, &Document) -> Result<Delivered, DeliveryError> + 'static,
    ) -> Self {
        Self {
            deliver: Box::new(deliver),
            save_as_start: Box::new(save_as_start),
            save_to: Box::new(save_to),
        }
    }
}

/// Shows each delivery's outcome as it lands, in the editor that asked for it.
pub(super) struct Landings {
    sender: UnboundedSender<Outcome>,
    log: Log,
    _shown: Task<()>,
}

impl Landings {
    pub(super) fn new(log: Log, cx: &mut Context<EditorView>) -> Self {
        let (sender, mut landed) = mpsc::unbounded();
        let closed = Rc::clone(&log);
        let shown = cx.spawn(async move |view, cx| {
            while let Some(outcome) = landed.next().await {
                let shown = view.update(cx, |view, cx| {
                    view.notice = Some(delivery_notice(&outcome).into());
                    cx.notify();
                });
                if shown.is_err() {
                    closed("delivery window_closed");
                    return;
                }
            }
        });
        Self {
            sender,
            log,
            _shown: shown,
        }
    }

    fn landed(&self) -> Landed {
        let sender = self.sender.clone();
        let log = Rc::clone(&self.log);
        Box::new(move |outcome| {
            if sender.unbounded_send(outcome).is_err() {
                log("delivery window_closed");
            }
        })
    }
}

impl EditorView {
    pub(super) fn deliver(&mut self, output: Output) {
        if let Some(outputs) = &self.outputs {
            (outputs.deliver)(output, &self.document, self.landings.landed());
        }
    }

    /// The dialog runs after this key's dispatch, as GPUI's own task, so it never
    /// re-enters GPUI from inside an event.
    pub(super) fn save_as(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(outputs) = &self.outputs else {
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
        let Some(outputs) = &self.outputs else {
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
    use std::sync::Arc;

    use flickmark_core::{KeyAction, RgbaImage};
    use gpui::TestAppContext;

    use super::*;
    use crate::theme::WindowSurface;

    #[gpui::test]
    fn a_copy_says_it_copied_only_once_it_has_landed(cx: &mut TestAppContext) {
        let waiting: Rc<RefCell<Vec<Landed>>> = Rc::default();
        let asked = Rc::clone(&waiting);
        let outputs = Outputs::new(
            move |_, _, landed| asked.borrow_mut().push(landed),
            || Err(DeliveryError::NoSaveDialog),
            |_, _| Err(DeliveryError::NoSaveDialog),
        );
        let capture = RgbaImage::new(64, 48, vec![255; 64 * 48 * 4]).unwrap();
        let (view, cx) = cx.add_window_view(|window, cx| {
            EditorView::new(
                Document::new(Arc::new(capture)),
                None,
                Some(outputs),
                Rc::new(|_| None),
                Rc::new(|_| {}),
                WindowSurface::Solid,
                window,
                cx,
            )
        });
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
}
