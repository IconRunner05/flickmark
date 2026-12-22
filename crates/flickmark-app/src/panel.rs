use std::rc::Rc;
use std::time::{Duration, Instant};

use flickmark_core::{PanelOutcome, RgbaImage, Timer};
use flickmark_win::panel::{Countdown, CountdownEvent, Panel, PanelEvent};

use crate::capture::{Defer, Handoff, Offload, PassOn, Prepared, Shot, capture};
use crate::settings_window;
use crate::{Session, Warning};

/// Shows the capture panel with the session's mode and timer, or brings it
/// forward when it already shows. A capture or countdown under way leaves it shut.
pub(super) fn open(
    session: &Rc<Session>,
    defer: impl Fn(Duration, Box<dyn FnOnce()>) + 'static,
    pass_on: impl Fn(RgbaImage, Handoff) + 'static,
    offload: impl Fn(Box<dyn FnOnce() -> Prepared + Send>, Box<dyn FnOnce(Prepared)>) + 'static,
) {
    if let Some(panel) = &*session.panel.borrow() {
        return panel.bring_forward();
    }
    if session.overlay.borrow().is_some() || session.countdown.borrow().is_some() {
        return;
    }
    let defer: Rc<Defer> = Rc::new(defer);
    let pass_on: Rc<PassOn> = Rc::new(pass_on);
    let offload: Rc<Offload> = Rc::new(offload);
    let closing = Rc::clone(session);
    let options = settings_window::options_for(session);
    let shown = Panel::show(
        session.capture_panel.get(),
        options,
        move |event| match event {
            PanelEvent::Closed { panel, outcome } => {
                closing.capture_panel.set(panel);
                // The event arrives inside the panel's window procedure, so the window goes, and
                // the countdown or capture starts, after it returns.
                let after = Rc::clone(&closing);
                let defer_again = Rc::clone(&defer);
                let pass_on = Rc::clone(&pass_on);
                let offload = Rc::clone(&offload);
                defer(
                    Duration::ZERO,
                    Box::new(move || {
                        after.panel.borrow_mut().take();
                        match outcome {
                            PanelOutcome::Capture { mode, timer } => {
                                let ways = (defer_again, pass_on, offload);
                                wait(&after, Shot::Mode(mode), timer, ways);
                            }
                            PanelOutcome::Stay | PanelOutcome::Cancel => {}
                        }
                    }),
                );
            }
            PanelEvent::DrawFailed(error) => {
                closing.warn(Warning::Failed(
                    "The capture panel could not be drawn",
                    &error,
                ));
            }
            PanelEvent::Options(item) => {
                let panel = closing.panel.borrow();
                let folder = || panel.as_ref().map_or(Ok(None), Panel::choose_folder);
                settings_window::apply_option(&closing, item, folder);
            }
            PanelEvent::OptionsFailed(error) => {
                closing.warn(Warning::Failed("The Options menu could not open", &error));
            }
        },
    );
    match shown {
        Ok(shown) => *session.panel.borrow_mut() = Some(shown),
        Err(error) => session.warn(Warning::Failed("The capture panel could not open", &error)),
    }
}

/// Captures `shot` once `timer` has counted down, or at once when it is Off.
fn wait(
    session: &Rc<Session>,
    shot: Shot,
    timer: Timer,
    (defer, pass_on, offload): (Rc<Defer>, Rc<PassOn>, Rc<Offload>),
) {
    if timer == Timer::Off {
        return start(session, shot, &defer, &pass_on, &offload);
    }
    let ending = Rc::clone(session);
    let counted = Countdown::start(timer, move |event| {
        if let CountdownEvent::DrawFailed(error) = &event {
            return ending.warn(Warning::Failed("The countdown could not be drawn", error));
        }
        let ended = Rc::clone(&ending);
        let defer_again = Rc::clone(&defer);
        let pass_on = Rc::clone(&pass_on);
        let offload = Rc::clone(&offload);
        // The event arrives inside the countdown's window procedure, so the window goes, and
        // the capture starts, after it returns.
        defer(
            Duration::ZERO,
            Box::new(move || {
                ended.countdown.borrow_mut().take();
                match event {
                    CountdownEvent::Elapsed => {
                        start(&ended, shot, &defer_again, &pass_on, &offload);
                    }
                    CountdownEvent::Cancelled | CountdownEvent::DrawFailed(_) => {}
                    CountdownEvent::TimerFailed(error) => ended.warn(Warning::Failed(
                        "The countdown stopped, so nothing was captured",
                        &error,
                    )),
                }
            }),
        );
    });
    match counted {
        Ok(counted) => {
            session.tell_unavailable(
                counted.unavailable_shortcuts(),
                "countdown",
                "Click the countdown to cancel it.",
            );
            *session.countdown.borrow_mut() = Some(counted);
        }
        Err(error) => session.warn(Warning::Failed("The countdown could not start", &error)),
    }
}

fn start(
    session: &Rc<Session>,
    shot: Shot,
    defer: &Rc<Defer>,
    pass_on: &Rc<PassOn>,
    offload: &Rc<Offload>,
) {
    let defer = Rc::clone(defer);
    let pass_on = Rc::clone(pass_on);
    let offload = Rc::clone(offload);
    capture(
        session,
        shot,
        Instant::now(),
        move |after, job| defer(after, job),
        move |image, to| pass_on(image, to),
        move |work, landed| offload(work, landed),
    );
}
