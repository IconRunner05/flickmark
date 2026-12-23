use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use flickmark_core::{Delivered, DeliveryError, Document, Output, RgbaImage};
use flickmark_editor::Landed;
use flickmark_win::capture::{RECT, monitor_of};

use crate::capture::{Offload, deliver_on_worker};
use crate::delivery::{save_as_start, save_to};
use crate::{ALLOCATOR, Session, Warning, large_allocations_since, offloader, to_front};

/// Opens `image`, captured from `from`, in the editor on that monitor, or says in
/// the tray why it could not. A monitor Windows cannot describe leaves the primary display.
pub(super) fn open_editor(
    cx: &mut flickmark_editor::App,
    image: RgbaImage,
    from: RECT,
    session: &Rc<Session>,
) {
    let monitor = monitor_of(from)
        .inspect_err(|error| session.log_failure("editor", "monitor_unread", error))
        .ok();
    let opening = Rc::clone(session);
    flickmark_editor::open(
        cx,
        flickmark_editor::Captured { image, monitor },
        flickmark_editor::Outputs::new(
            editor_deliver(session, Rc::new(offloader(cx.to_async()))),
            {
                let warning = Rc::clone(session);
                move |error| warning.warn(Warning::Refused(&error))
            },
            editor_save_as_start(session),
            editor_save_to(session),
        ),
        {
            let logging = Rc::clone(session);
            move |document: &Document| {
                flickmark_win::text::masks(document)
                    .inspect_err(|error| logging.log_failure("editor", "text_masks_failed", error))
                    .ok()
            }
        },
        editor_first_frame(session),
        {
            let logging = Rc::clone(session);
            move |event| logging.log_line("editor", |_| event.to_owned())
        },
        move |opened, cx| {
            let session = opening;
            match opened {
                Ok(editor) => {
                    if session.log.borrow().is_some() {
                        let sampling = Rc::clone(&session);
                        editor.on_closed(cx, move |cx| sampling.sample_after_editor(cx));
                    }
                    to_front(&session, "editor", editor.win32_handle());
                }
                Err(error) => session.warn(Warning::Failed("The editor could not open", &error)),
            }
        },
    );
}

/// The editor's Copy and Save deliver as the overlay does: made ready on a worker, landed on
/// GPUI's thread in the order they were asked for.
fn editor_deliver(
    session: &Rc<Session>,
    offload: Rc<Offload>,
) -> impl Fn(Output, &Document, Landed) + 'static {
    let session = Rc::clone(session);
    move |output, document, landed| {
        let asked = Instant::now();
        let counted = ALLOCATOR.large_allocations();
        let timing = Rc::clone(&session);
        let document = document.clone();
        // Time this thread spends on the delivery, set against `asked` in the copy line.
        let before_worker = asked.elapsed();
        deliver_on_worker(
            &session,
            &*offload,
            output,
            Box::new(move |_| Ok(document)),
            Box::new(move |delivered, landing_started| {
                let delivered = delivered.map(|(delivered, _)| delivered);
                if let Ok(Delivered::Copied) = delivered {
                    let on_this_thread = before_worker + landing_started.elapsed();
                    timing.perf(|_| {
                        format!(
                            "editor_copy copied_ms={} ui_ms={}{}",
                            asked.elapsed().as_millis(),
                            on_this_thread.as_millis(),
                            large_allocations_since(counted)
                        )
                    });
                }
                landed(delivered);
            }),
        );
    }
}

fn editor_save_as_start(
    session: &Rc<Session>,
) -> impl Fn() -> Result<(PathBuf, String), DeliveryError> + 'static {
    let session = Rc::clone(session);
    move || save_as_start(&session.saving_settings(), session.policy.saving())
}

fn editor_save_to(
    session: &Rc<Session>,
) -> impl Fn(&Path, &Document) -> Result<Delivered, DeliveryError> + 'static {
    let session = Rc::clone(session);
    move |path, document| {
        save_to(
            path,
            document,
            &session.saving_settings(),
            session.policy.saving(),
            &|event, error| session.log_failure("delivery", event, error),
        )
    }
}

/// Logs the time from now, as the editor opens, to the frame after its first draw.
fn editor_first_frame(session: &Rc<Session>) -> impl FnOnce(Instant) + 'static {
    let session = Rc::clone(session);
    let opened = Instant::now();
    let counted = ALLOCATOR.large_allocations();
    move |shown| {
        session.perf(|_| {
            format!(
                "editor_open first_frame_ms={}{}",
                (shown - opened).as_millis(),
                large_allocations_since(counted)
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use super::*;
    use crate::capture::{Landing, Work};
    use crate::tests::{events_logged, logging_session};

    #[test]
    fn an_editor_delivery_runs_its_work_off_this_thread_and_lands_only_after_it() {
        let (session, folder) = logging_session("editor-delivery");
        let handed: Rc<RefCell<Vec<(Work, Landing)>>> = Rc::default();
        let holding = Rc::clone(&handed);
        let offload: Rc<Offload> =
            Rc::new(move |work, landing| holding.borrow_mut().push((work, landing)));
        let outcome = Rc::new(RefCell::new(None));
        let into = Rc::clone(&outcome);
        let image = RgbaImage::new(4, 4, vec![128; 4 * 4 * 4]).expect("a 4x4 image");
        editor_deliver(&session, offload)(
            Output::Copy,
            &Document::new(Arc::new(image)),
            Box::new(move |delivered| *into.borrow_mut() = Some(delivered)),
        );
        assert!(
            outcome.borrow().is_none(),
            "the copy landed before its work ran"
        );
        let (work, landing) = handed
            .borrow_mut()
            .pop()
            .expect("the copy's work is handed to a worker");
        landing(
            std::thread::spawn(work)
                .join()
                .expect("the work does not panic"),
        );
        assert!(
            outcome.borrow().is_some(),
            "the copy did not land once its work ran"
        );
        drop(events_logged(session, &folder));
    }
}
