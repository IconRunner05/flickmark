use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flickmark_core::{
    AfterCapture, Base, CaptureMode, Delivered, DeliveryError, Document, Output, Pickable, Rect,
    RgbaImage, Saving,
};
use flickmark_win::capture::{
    Desktop, MonitorImage, RECT, capture_desktop, draw_pointer, monitor_under_cursor,
    pickable_windows, region, screen_rect,
};
use flickmark_win::log::LogFailure;
use flickmark_win::overlay::{Opening, Overlay, OverlayEvent, Stages};

use crate::delivery::{Ready, land, prepare};
use crate::{ALLOCATOR, Session, Warning, failure_line, large_allocations_since};
use crate::{settings_window, thumbnail};

/// Runs a job on GPUI's executor after a wait, outside any window procedure.
pub(super) type Defer = dyn Fn(Duration, Box<dyn FnOnce()>);
/// Hands an image on to the editor or the Save As dialog.
pub(super) type PassOn = dyn Fn(RgbaImage, Handoff);
/// A delivery made ready on a worker, with the failure lines it would have logged.
pub(super) type Prepared = (Result<(Ready, Document), DeliveryError>, Vec<String>);
/// Makes a delivery's document on its worker, logging a failure there.
pub(super) type MakeDocument =
    Box<dyn FnOnce(LogFailure) -> Result<Document, DeliveryError> + Send>;
/// What a delivery does on this thread once landed: its outcome with its document, and when
/// its landing began.
pub(super) type Delivering = Box<dyn FnOnce(Result<(Delivered, Document), DeliveryError>, Instant)>;
/// A delivery's work for a worker thread.
pub(super) type Work = Box<dyn FnOnce() -> Prepared + Send>;
/// What GPUI's thread does with a delivery once its work is done.
pub(super) type Landing = Box<dyn FnOnce(Prepared)>;
/// Runs the first job on a worker thread, then the second with its result on GPUI's thread.
pub(super) type Offload = dyn Fn(Work, Landing);

/// Where the overlay hands a selection on to GPUI: the editor, or the Save As dialog
/// once the overlay has closed.
#[derive(Clone, Copy, Debug)]
pub(super) enum Handoff {
    /// The editor opens on the monitor holding `from`, where the image was captured.
    Editor {
        from: RECT,
    },
    SaveAs,
}

/// What follows an overlay event once the overlay has closed.
enum Next {
    Nothing,
    /// The Save As dialog for this image.
    SaveAs(RgbaImage),
    /// Copy or save this selection, as the user asked at that moment.
    Deliver(RECT, Output, Instant),
}

/// What a capture takes: a capture mode, from its hotkey or the capture panel, or the
/// last region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shot {
    Mode(CaptureMode),
    LastRegion,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Plan {
    Copy(RECT),
    Edit(RECT),
    Overlay(Option<RECT>),
    /// The overlay, picking a window.
    PickWindow,
}

/// What a capture of `shot` does once the screen is copied, or None when the pointer's
/// monitor is unknown. A region capture preselects `remembered`; a screen capture follows
/// `after_capture`; a last-region capture copies the last selection with no overlay, or edits it
/// when `after_capture` says so, or opens the overlay when there is none yet.
fn plan(
    shot: Shot,
    after_capture: AfterCapture,
    last_selection: Option<RECT>,
    remembered: Option<RECT>,
    pointer_monitor: impl FnOnce() -> Option<RECT>,
) -> Option<Plan> {
    Some(match (shot, after_capture) {
        (Shot::Mode(CaptureMode::Region), _) => Plan::Overlay(remembered),
        (Shot::Mode(CaptureMode::FullScreen), AfterCapture::Copy) => Plan::Copy(pointer_monitor()?),
        (Shot::Mode(CaptureMode::FullScreen), AfterCapture::OpenEditor) => {
            Plan::Edit(pointer_monitor()?)
        }
        (Shot::Mode(CaptureMode::FullScreen), AfterCapture::ShowToolbar) => {
            Plan::Overlay(Some(pointer_monitor()?))
        }
        (Shot::LastRegion, AfterCapture::OpenEditor) => {
            last_selection.map_or(Plan::Overlay(None), Plan::Edit)
        }
        (Shot::LastRegion, AfterCapture::ShowToolbar | AfterCapture::Copy) => {
            last_selection.map_or(Plan::Overlay(None), Plan::Copy)
        }
        (Shot::Mode(CaptureMode::Window), _) => Plan::PickWindow,
    })
}

/// The selection the overlay opens with and whether it picks a window, for a plan that opens
/// it; a plan that copies or edits with no overlay is carried out here, and gives None.
fn overlay_or_at_once(
    session: &Rc<Session>,
    captures: &Arc<Vec<MonitorImage>>,
    planned: Plan,
    defer: &Rc<Defer>,
    pass_on: &Rc<PassOn>,
    offload: &Offload,
) -> Option<(Option<RECT>, bool)> {
    match planned {
        Plan::Overlay(selected) => return Some((selected, false)),
        Plan::PickWindow => return Some((None, true)),
        Plan::Copy(selected) => {
            let then = thumbnail_of(session, selected, defer, pass_on);
            let asked = Instant::now();
            finish(
                session,
                captures,
                selected,
                Output::Copy,
                asked,
                offload,
                then,
            );
        }
        Plan::Edit(selected) => match region(captures, selected) {
            Ok(image) => pass_on(image, Handoff::Editor { from: selected }),
            Err(error) => session.warn(Warning::Failed("The capture could not be edited", &error)),
        },
    }
    None
}

/// Remember last selection: the last selection, when the setting is on and every pixel
/// of it is still on one of `monitors`.
fn remembered(
    remember: bool,
    last_selection: Option<RECT>,
    monitors: impl IntoIterator<Item = RECT>,
) -> Option<RECT> {
    let area = |rect: Rect| i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
    // Windows reports a mirrored display as one monitor, so no two overlap and the sum is
    // the area covered.
    let covered = |selection: Rect| {
        monitors
            .into_iter()
            .filter_map(|monitor| selection.overlap(screen_rect(monitor)))
            .map(area)
            .sum::<i64>()
    };
    last_selection.filter(|&selection| {
        remember && covered(screen_rect(selection)) == area(screen_rect(selection))
    })
}

// The screen is copied before any window of ours appears, then frozen on every
// monitor until Esc. A screen capture selects the pointer's monitor, then runs the
// after-capture action. The last region is copied with no overlay; with none yet, the
// overlay opens as for a region.
pub(super) fn capture(
    session: &Rc<Session>,
    shot: Shot,
    asked: Instant,
    defer: impl Fn(Duration, Box<dyn FnOnce()>) + 'static,
    pass_on: impl Fn(RgbaImage, Handoff) + 'static,
    offload: impl Fn(Box<dyn FnOnce() -> Prepared + Send>, Box<dyn FnOnce(Prepared)>) + 'static,
) {
    if session.overlay.borrow().is_some() {
        return;
    }
    // The thumbnail is topmost, so it would be in the copy of the screen. The capture panel
    // and countdown are left out of every copy, and close here too, so another
    // hotkey's capture never relies on that alone.
    thumbnail::close_now(session);
    session.panel.borrow_mut().take();
    session.countdown.borrow_mut().take();
    session.captures_started.update(|started| started + 1);
    let stage = |name: &str| {
        session.perf(|_| format!("overlay {name}_ms={}", asked.elapsed().as_millis()));
    };
    stage("started");
    let defer: Rc<Defer> = Rc::new(defer);
    let pass_on: Rc<PassOn> = Rc::new(pass_on);
    let offload: Rc<Offload> = Rc::new(offload);
    let Some(Desktop {
        monitors: captures,
        copied,
        adapters,
        outputs,
        ..
    }) = copy_screen(session, &stage)
    else {
        return;
    };
    stage("screen_copied");
    let captures = Arc::new(captures);
    let under_pointer = || match monitor_under_cursor(&captures) {
        Ok(monitor) => Some(monitor),
        Err(error) => {
            session.warn(Warning::Failed(
                "Flickmark could not tell which screen the pointer is on",
                &error,
            ));
            None
        }
    };
    let last = session.last_selection.get();
    let remembered = remembered(
        session.settings.borrow().remember_last_selection,
        last,
        captures.iter().map(|capture| capture.bounds),
    );
    let planned = plan(
        shot,
        session.settings.borrow().after_capture,
        last,
        remembered,
        under_pointer,
    );
    let Some((selected, picking)) = planned.and_then(|planned| {
        overlay_or_at_once(session, &captures, planned, &defer, &pass_on, &*offload)
    }) else {
        session.log_capture(&copied, &adapters, &outputs, &captures);
        return session.after_use(&*defer);
    };
    // Listed before the overlay opens, so the list never holds it.
    let pickable = listed_windows(session, &captures);
    stage("windows_listed");
    let frozen = Arc::clone(&captures);
    let saving_off = match session.policy.saving() {
        Saving::Off(off) => Some(*off),
        Saving::Allowed { .. } => None,
    };
    let options = settings_window::options_for(session);
    let (toolbar_position, after_selecting) = {
        let settings = session.settings.borrow();
        (settings.toolbar_position, settings.after_capture)
    };
    let shown = Overlay::show(
        &captures,
        Opening {
            selected,
            pickable,
            saving_off,
            toolbar_position,
            after_selecting,
        },
        options,
        overlay_listener(session, frozen, defer, pass_on, offload),
    );
    match shown {
        Ok(shown) => {
            if picking {
                shown.pick_window();
            }
            let opened = opening_line(shown.stages());
            let first_show = shown.stages().first_show();
            tell_held(session, &shown);
            *session.overlay.borrow_mut() = Some(shown);
            stage("overlay_visible");
            if let Some(first_show) = first_show {
                session.perf(|_| format!("overlay first_show_ms={}", first_show.as_millis()));
            }
            session.log_line("capture", |_| opened);
        }
        Err(error) => session.warn(Warning::Failed("The overlay could not open", &error)),
    }
    // The black-share pass runs after the overlay is visible.
    session.log_capture(&copied, &adapters, &outputs, &captures);
}

/// Tells the user of the overlay shortcuts another program holds, the first time each is held.
fn tell_held(session: &Session, overlay: &Overlay) {
    session.tell_unavailable(
        overlay.unavailable_shortcuts(),
        "capture overlay",
        "Use the toolbar instead.",
    );
}

/// Each step of opening the overlay and when it ended, in ms from the start of opening.
fn opening_line(stages: &Stages) -> String {
    let marks: Vec<String> = stages
        .marks()
        .iter()
        .map(|(stage, at)| format!("{stage}={:.1}", at.as_secs_f64() * 1000.0))
        .collect();
    format!("overlay opened_ms {}", marks.join(" "))
}

/// What the overlay's events do: an Options pick applies and leaves it open; every
/// other event closes it once its window procedure has returned.
fn overlay_listener(
    session: &Rc<Session>,
    frozen: Arc<Vec<MonitorImage>>,
    defer: Rc<Defer>,
    pass_on: Rc<PassOn>,
    offload: Rc<Offload>,
) -> impl FnMut(OverlayEvent) + 'static {
    let finishing = Rc::clone(session);
    move |event| {
        // A pick on the Options menu leaves the overlay open.
        if let OverlayEvent::Options(item) = event {
            let overlay = finishing.overlay.borrow();
            let folder = || overlay.as_ref().map_or(Ok(None), Overlay::choose_folder);
            settings_window::apply_option(&finishing, item, folder);
            // A menu or dialog gave the keys back to Windows for a while, and another program
            // may have taken one meanwhile.
            if let Some(overlay) = overlay.as_ref() {
                tell_held(&finishing, overlay);
            }
            return;
        }
        // The editor takes over from the overlay with no fade between them.
        let handoff = matches!(event, OverlayEvent::Edit(_));
        let next = on_overlay_event(&finishing, &frozen, event, &*pass_on);
        // The event arrives inside an overlay window's procedure, so the windows close
        // after it returns, and the Save As dialog opens over the desktop, not the overlay.
        let closing = Rc::clone(&finishing);
        let pass_on = Rc::clone(&pass_on);
        let sampling = Rc::clone(&defer);
        let frozen = Arc::clone(&frozen);
        let offload = Rc::clone(&offload);
        defer(
            Duration::ZERO,
            Box::new(move || {
                // The worker encodes while the overlay fades, and the fade holds up nothing.
                if let Next::Deliver(selected, output, asked) = next {
                    let then = thumbnail_of(&closing, selected, &sampling, &pass_on);
                    finish(&closing, &frozen, selected, output, asked, &*offload, then);
                }
                let overlay = closing.overlay.borrow_mut().take();
                if let Some(overlay) = overlay {
                    if handoff {
                        drop(overlay);
                    } else {
                        let warned = Rc::clone(&closing);
                        overlay.close(move |error| {
                            warned.warn(Warning::Failed("The overlay could not fade out", &error));
                        });
                    }
                }
                match next {
                    Next::Nothing | Next::Deliver(..) => {}
                    Next::SaveAs(image) => pass_on(image, Handoff::SaveAs),
                }
                closing.after_use(&*sampling);
            }),
        );
    }
}

/// Copies every monitor, with the pointer drawn in when Show pointer is on, so the
/// overlay shows what is copied or saved. Warns and gives nothing if the copy fails.
fn copy_screen(session: &Session, stage: &dyn Fn(&str)) -> Option<Desktop> {
    let mut desktop = match capture_desktop(&mut session.devices.borrow_mut()) {
        Ok(desktop) => desktop,
        Err(error) => {
            session.warn(Warning::Failed("The screen could not be captured", &error));
            return None;
        }
    };
    stage("screen_duplicated");
    session.log_line("capture", |_| format!("factory {:?}", desktop.factory));
    if desktop.dropped > 0 {
        session.log_line("capture", |_| {
            format!("devices_dropped={}", desktop.dropped)
        });
    }
    if session.settings.borrow().show_pointer
        && let Err(error) = draw_pointer(&mut desktop.monitors)
    {
        session.warn(Warning::Failed(
            "The pointer could not be drawn into the capture",
            &error,
        ));
    }
    Some(desktop)
}

/// The windows a window capture can pick from `captures`, with how many and how long the
/// listing took logged; a failed listing leaves only the monitors to pick.
fn listed_windows(session: &Session, captures: &[MonitorImage]) -> Vec<Pickable> {
    let listing = Instant::now();
    let pickable = match pickable_windows(captures) {
        Ok(pickable) => pickable,
        Err(error) => {
            session.log_line("capture", |_| format!("windows not_listed {error}"));
            Vec::new()
        }
    };
    session.log_line("capture", |_| {
        format!(
            "windows listed={} ms={}",
            pickable.len(),
            listing.elapsed().as_millis()
        )
    });
    pickable
}

/// What the overlay's `event` does as it arrives: copy, save or edit the selection from
/// `frozen`, and what follows once the overlay has closed.
fn on_overlay_event(
    session: &Session,
    frozen: &[MonitorImage],
    event: OverlayEvent,
    pass_on: &PassOn,
) -> Next {
    match event {
        OverlayEvent::Cancelled => {}
        OverlayEvent::Copy(selected) => {
            session.last_selection.set(Some(selected));
            return Next::Deliver(selected, Output::Copy, Instant::now());
        }
        OverlayEvent::Save(selected) => {
            session.last_selection.set(Some(selected));
            return Next::Deliver(selected, Output::Save, Instant::now());
        }
        OverlayEvent::SaveAs(selected) => {
            session.last_selection.set(Some(selected));
            // No Save As dialog opens when the policy turns saving off.
            if let Saving::Off(off) = session.policy.saving() {
                session.warn(Warning::Refused(&DeliveryError::SavingOff(*off)));
                return Next::Nothing;
            }
            match region(frozen, selected) {
                Ok(image) => return Next::SaveAs(image),
                Err(error) => session.warn(Warning::Failed("The capture did not finish", &error)),
            }
        }
        OverlayEvent::Edit(selected) => match region(frozen, selected) {
            Ok(image) => pass_on(image, Handoff::Editor { from: selected }),
            Err(error) => session.warn(Warning::Failed("The capture could not be edited", &error)),
        },
        OverlayEvent::DrawFailed(error) => {
            session.warn(Warning::Failed("The overlay could not draw", &error));
        }
        OverlayEvent::Options(_) => unreachable!("the overlay's listener applies Options picks"),
        OverlayEvent::OptionsFailed(error) => {
            session.warn(Warning::Failed("The Options menu could not open", &error));
        }
    }
    Next::Nothing
}

/// What a delivered capture leads to: its thumbnail, for the `selected` region.
fn thumbnail_of(
    session: &Rc<Session>,
    selected: RECT,
    defer: &Rc<Defer>,
    pass_on: &Rc<PassOn>,
) -> Box<dyn FnOnce(Arc<RgbaImage>)> {
    let session = Rc::clone(session);
    let defer = Rc::clone(defer);
    let pass_on = Rc::clone(pass_on);
    Box::new(move |image| thumbnail::show(&session, image, selected, &defer, &pass_on))
}

// The selection becomes a document with nothing drawn on it, so the overlay delivers through
// the same path as the editor. The flatten, encodings and file write run on a worker; the
// clipboard write lands on this thread, after every delivery asked for before it, and then
// `then` gets the image delivered. The region is cut on the worker too, from the frozen
// frames the overlay shares with it. `asked` is when the user chose Copy or Save.
fn finish(
    session: &Rc<Session>,
    captures: &Arc<Vec<MonitorImage>>,
    selected: RECT,
    output: Output,
    asked: Instant,
    offload: &Offload,
    then: Box<dyn FnOnce(Arc<RgbaImage>)>,
) {
    let started = Instant::now();
    let counted = ALLOCATOR.large_allocations();
    let captures = Arc::clone(captures);
    let landing = Rc::clone(session);
    // Time this thread spends on the delivery, set against `asked` in the copy line.
    let before_worker = started.elapsed();
    deliver_on_worker(
        session,
        offload,
        output,
        Box::new(move |log| {
            let image = region(&captures, selected).map_err(|error| {
                log("capture not_cut", &error);
                DeliveryError::ImageNotMade
            })?;
            Ok(Document::new(Arc::new(image)))
        }),
        Box::new(move |delivered, landing_started| {
            let (event, document) = match delivered {
                Ok((Delivered::Copied, document)) => ("copy copied_ms", document),
                Ok((Delivered::Saved(_), document)) => ("save saved_ms", document),
                Err(error) => return landing.warn(Warning::Refused(&error)),
            };
            let image = match document.base() {
                Base::Rgba(image) => Arc::clone(image),
                Base::Bgra(_) => unreachable!("the overlay cuts its region as RGBA"),
            };
            let on_this_thread = before_worker + landing_started.elapsed();
            landing.perf(|_| {
                format!(
                    "{event}={} ui_ms={}{}",
                    asked.elapsed().as_millis(),
                    on_this_thread.as_millis(),
                    large_allocations_since(counted)
                )
            });
            then(image);
        }),
    );
}

/// Makes the document `made` gives on a worker, and `output` of it ready there, then lands it on
/// this thread after every delivery asked for before it, and gives `landed` the outcome with
/// the document, and when its landing began.
pub(super) fn deliver_on_worker(
    session: &Rc<Session>,
    offload: &Offload,
    output: Output,
    made: MakeDocument,
    landed: Delivering,
) {
    let settings = session.saving_settings();
    let saving = session.policy.saving().clone();
    let place = session.delivery_order.ask();
    let landing = Rc::clone(session);
    offload(
        Box::new(move || {
            let logged = RefCell::new(Vec::new());
            let log = |event, error: &_| logged.borrow_mut().push(failure_line(event, error));
            let ready = made(&log).and_then(|document| {
                let ready = prepare(output, &document, &settings, &saving, &log)?;
                Ok((ready, document))
            });
            (ready, logged.into_inner())
        }),
        Box::new(move |(ready, logged)| {
            let session = Rc::clone(&landing);
            landing.delivery_order.arrived(
                place,
                Box::new(move || {
                    let landing_started = Instant::now();
                    for line in logged {
                        session.log_line("delivery", |_| line);
                    }
                    let log = |event, error: &_| session.log_failure("delivery", event, error);
                    let delivered =
                        ready.and_then(|(ready, document)| Ok((land(ready, &log)?, document)));
                    landed(delivered, landing_started);
                }),
            );
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{events_logged, logging_session};

    const MONITOR: RECT = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    const LAST: RECT = RECT {
        left: 10,
        top: 20,
        right: 110,
        bottom: 220,
    };

    #[test]
    fn full_screen_copies_edits_or_preselects_the_pointer_monitor_by_after_capture() {
        let monitor = || Some(MONITOR);
        assert_eq!(
            plan(
                Shot::Mode(CaptureMode::FullScreen),
                AfterCapture::OpenEditor,
                None,
                None,
                monitor
            ),
            Some(Plan::Edit(MONITOR))
        );
        assert_eq!(
            plan(
                Shot::Mode(CaptureMode::FullScreen),
                AfterCapture::Copy,
                None,
                None,
                monitor
            ),
            Some(Plan::Copy(MONITOR))
        );
        assert_eq!(
            plan(
                Shot::Mode(CaptureMode::FullScreen),
                AfterCapture::ShowToolbar,
                None,
                None,
                monitor
            ),
            Some(Plan::Overlay(Some(MONITOR)))
        );
        assert_eq!(
            plan(
                Shot::Mode(CaptureMode::FullScreen),
                AfterCapture::Copy,
                None,
                None,
                || None
            ),
            None
        );
    }

    #[test]
    fn the_window_hotkey_opens_the_overlay_picking_a_window_whatever_was_last() {
        for after in [
            AfterCapture::Copy,
            AfterCapture::ShowToolbar,
            AfterCapture::OpenEditor,
        ] {
            assert_eq!(
                plan(
                    Shot::Mode(CaptureMode::Window),
                    after,
                    Some(LAST),
                    Some(LAST),
                    || Some(MONITOR)
                ),
                Some(Plan::PickWindow)
            );
        }
    }

    #[test]
    fn last_region_copies_or_edits_the_last_selection_or_opens_the_overlay_without_one() {
        let monitor = || Some(MONITOR);
        for after in [
            AfterCapture::Copy,
            AfterCapture::ShowToolbar,
            AfterCapture::OpenEditor,
        ] {
            let expected = match after {
                AfterCapture::OpenEditor => Plan::Edit(LAST),
                AfterCapture::Copy | AfterCapture::ShowToolbar => Plan::Copy(LAST),
            };
            assert_eq!(
                plan(Shot::LastRegion, after, Some(LAST), None, monitor),
                Some(expected)
            );
            assert_eq!(
                plan(Shot::LastRegion, after, None, None, monitor),
                Some(Plan::Overlay(None))
            );
        }
        assert_eq!(
            plan(
                Shot::Mode(CaptureMode::Region),
                AfterCapture::Copy,
                Some(LAST),
                None,
                monitor
            ),
            Some(Plan::Overlay(None))
        );
    }

    #[test]
    fn a_region_capture_opens_with_the_remembered_selection_preselected() {
        for after in [
            AfterCapture::Copy,
            AfterCapture::ShowToolbar,
            AfterCapture::OpenEditor,
        ] {
            assert_eq!(
                plan(
                    Shot::Mode(CaptureMode::Region),
                    after,
                    None,
                    Some(LAST),
                    || None
                ),
                Some(Plan::Overlay(Some(LAST)))
            );
        }
    }

    #[test]
    fn the_last_selection_is_remembered_only_when_on_and_still_on_the_monitors() {
        let right = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let across = RECT {
            left: -100,
            top: 100,
            right: 100,
            bottom: 200,
        };
        assert_eq!(
            remembered(true, Some(across), [MONITOR, right]),
            Some(across)
        );
        assert_eq!(remembered(false, Some(across), [MONITOR, right]), None);
        assert_eq!(remembered(true, None, [MONITOR, right]), None);
        assert_eq!(
            remembered(true, Some(across), [right]),
            None,
            "half of it was on a monitor no longer there"
        );
        let below = RECT {
            top: 1000,
            bottom: 1200,
            ..across
        };
        assert_eq!(remembered(true, Some(below), [MONITOR, right]), None);
    }

    const SMALL: RECT = RECT {
        left: 0,
        top: 0,
        right: 4,
        bottom: 4,
    };

    fn frozen_frame() -> MonitorImage {
        let frame = flickmark_win::capture::BgraFrame::new(4, 4, (0..64).collect());
        MonitorImage {
            bounds: SMALL,
            frame: frame.expect("a 4x4 frame"),
        }
    }

    /// Finishes a copy of `selected` from one 4x4 frozen frame with the work held back, and
    /// gives how many holders the frames had before the work ran, what the delivery handed on,
    /// and the log.
    fn finished_copy(test: &str, selected: RECT) -> (usize, Option<RgbaImage>, Vec<String>) {
        let (session, folder) = logging_session(test);
        let captures = Arc::new(vec![frozen_frame()]);
        let handed: Rc<RefCell<Vec<(Work, Landing)>>> = Rc::default();
        let holding = Rc::clone(&handed);
        let offload = move |work, landing| holding.borrow_mut().push((work, landing));
        let delivered = Rc::new(RefCell::new(None));
        let into = Rc::clone(&delivered);
        let then = Box::new(move |image: Arc<RgbaImage>| *into.borrow_mut() = Some(image));
        finish(
            &session,
            &captures,
            selected,
            Output::Copy,
            Instant::now(),
            &offload,
            then,
        );
        let holders = Arc::strong_count(&captures);
        let (work, landing) = handed.borrow_mut().pop().expect("the work is handed on");
        landing(
            std::thread::spawn(work)
                .join()
                .expect("the work does not panic"),
        );
        let image = delivered.borrow_mut().take().map(Arc::unwrap_or_clone);
        (holders, image, events_logged(session, &folder))
    }

    #[test]
    fn an_overlay_copy_cuts_its_region_on_the_worker_from_the_shared_frozen_frames() {
        let (holders, image, _) = finished_copy("region-on-worker", SMALL);
        assert_eq!(holders, 2, "the worker holds the frozen frames to cut from");
        let captures = [frozen_frame()];
        assert_eq!(
            image,
            Some(region(&captures, SMALL).expect("the region cuts"))
        );
    }

    #[test]
    fn an_overlay_copy_of_a_region_that_will_not_cut_is_refused_and_logged() {
        let empty = RECT { right: 0, ..SMALL };
        let (_, image, logged) = finished_copy("region-not-cut", empty);
        assert_eq!(image, None);
        assert!(
            logged
                .iter()
                .any(|line| line.starts_with("delivery capture not_cut")),
            "{logged:?}"
        );
        assert!(
            logged
                .iter()
                .any(|line| line == "warn refused ImageNotMade"),
            "{logged:?}"
        );
    }
}
