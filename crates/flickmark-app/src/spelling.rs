use std::cell::{Cell, RefCell};
use std::rc::Rc;

use flickmark_core::Misspelling;
use flickmark_editor::Reply;
use flickmark_win::spelling::{Answer, Checked, SpellingThread};

use crate::Session;
use crate::settings_window::remember_ignored_words;

/// Checks the spelling of each editor's text box with Windows' spell checker for the user's
/// language, keeping each word the user ignores in the settings. The checker starts on the
/// first check and stops when the last window closes. Its failures are logged, never shown.
pub(super) fn use_spelling(cx: &mut flickmark_editor::App, session: &Rc<Session>) {
    let checker = Rc::new(Checker::new(session, SpellingThread::for_user_language));
    let (checking, suggesting) = (Rc::clone(&checker), Rc::clone(&checker));
    let (check_app, suggest_app) = (cx.to_async(), cx.to_async());
    flickmark_editor::use_spelling(
        cx,
        move |text: &str, reply: Reply<Vec<Misspelling>>| {
            let (answer, arrived) = flickmark_editor::request();
            let Some(logged) = checking.ask(|thread| thread.check(text, |done| answer.send(done)))
            else {
                return;
            };
            let session = Rc::clone(&checking.session);
            check_app
                .spawn(async move |_| {
                    if let Some(found) = checked(arrived.await, &logged, &session) {
                        reply.send(found);
                    }
                })
                .detach();
        },
        move |word: &str, reply: Reply<Vec<String>>| {
            let (answer, arrived) = flickmark_editor::request();
            let Some(logged) =
                suggesting.ask(|thread| thread.suggest(word, |done| answer.send(done)))
            else {
                return;
            };
            let session = Rc::clone(&suggesting.session);
            suggest_app
                .spawn(async move |_| {
                    if let Some(suggestions) = answered(arrived.await, &logged, &session) {
                        reply.send(suggestions);
                    }
                })
                .detach();
        },
        session.settings.borrow().ignored_words.clone(),
        remember_ignored_words(session),
    );
    flickmark_editor::on_graphics_released(cx, move |cx| {
        checker.stop();
        if checker.session.log.borrow().is_some() {
            Rc::clone(&checker.session).sample_graphics_released(cx);
        }
    });
}

type Start = fn() -> Result<Option<SpellingThread>, flickmark_win::Error>;

/// The spell checker, made when first asked and dropped with the last window.
struct Checker {
    session: Rc<Session>,
    start: Start,
    state: RefCell<State>,
}

enum State {
    /// Not started yet, or stopped with the last window.
    Stopped,
    Running {
        thread: SpellingThread,
        logged: Rc<Logged>,
    },
    /// Windows has no dictionary for the user's language, or the thread could not start; not
    /// tried again this session.
    Off,
}

/// What a running checker has logged already, so each is logged once.
#[derive(Default)]
struct Logged {
    refused: Cell<bool>,
    stopped: Cell<bool>,
}

impl Checker {
    fn new(session: &Rc<Session>, start: Start) -> Self {
        Self {
            session: Rc::clone(session),
            start,
            state: RefCell::new(State::Stopped),
        }
    }

    /// Hands the request to the running checker, starting it first if it is stopped, and gives
    /// what it has logged; `None` when there is no checker to ask.
    fn ask(&self, request: impl FnOnce(&SpellingThread)) -> Option<Rc<Logged>> {
        let mut state = self.state.borrow_mut();
        if matches!(*state, State::Stopped) {
            *state = self.started();
        }
        match &*state {
            State::Running { thread, logged } => {
                request(thread);
                Some(Rc::clone(logged))
            }
            State::Stopped | State::Off => None,
        }
    }

    fn started(&self) -> State {
        match (self.start)() {
            Ok(Some(thread)) => State::Running {
                thread,
                logged: Rc::default(),
            },
            Ok(None) => {
                self.session
                    .log_line("spelling", |_| "not_available".to_owned());
                State::Off
            }
            Err(error) => {
                self.session.log_failure("spelling", "not_started", &error);
                State::Off
            }
        }
    }

    fn stop(&self) {
        let mut state = self.state.borrow_mut();
        if matches!(*state, State::Running { .. }) {
            *state = State::Stopped;
        }
    }
}

/// The misspellings to show for a check's answer, logging the first unusable flag count of
/// this checker; `None` when there is nothing to show.
fn checked(
    answer: Option<Answer<Checked>>,
    logged: &Logged,
    session: &Session,
) -> Option<Vec<Misspelling>> {
    let checked = answered(answer, logged, session)?;
    if checked.refused > 0 && !logged.refused.replace(true) {
        session.log_line("spelling", |_| format!("refused {}", checked.refused));
    }
    Some(checked.misspelled)
}

/// What a request's answer holds, logging the first failure of this checker; `None` for a
/// failed, superseded or dropped request.
fn answered<T>(answer: Option<Answer<T>>, logged: &Logged, session: &Session) -> Option<T> {
    match answer? {
        Answer::Done(Ok(value)) => Some(value),
        Answer::Done(Err(error)) => {
            if !logged.stopped.replace(true) {
                session.log_failure("spelling", "stopped", &error);
            }
            None
        }
        Answer::Superseded => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::tests::{events_logged, logging_session};

    static STARTED: AtomicUsize = AtomicUsize::new(0);

    fn counted() -> Result<Option<SpellingThread>, flickmark_win::Error> {
        STARTED.fetch_add(1, Ordering::SeqCst);
        SpellingThread::for_user_language()
    }

    fn running(checker: &Checker) -> bool {
        matches!(*checker.state.borrow(), State::Running { .. })
    }

    fn finding(refused: usize) -> Answer<Checked> {
        Answer::Done(Ok(Checked {
            misspelled: Vec::new(),
            refused,
        }))
    }

    #[test]
    fn the_checker_starts_when_first_asked_and_again_after_the_last_window_closes() {
        let (session, folder) = logging_session("spelling-start");
        let checker = Checker::new(&session, counted);
        assert_eq!(STARTED.load(Ordering::SeqCst), 0);
        if checker.ask(|_| {}).is_none() {
            println!("skipped: Windows has no dictionary for this user's language");
            drop(checker);
            events_logged(session, &folder);
            return;
        }
        checker.ask(|_| {});
        assert_eq!(STARTED.load(Ordering::SeqCst), 1);
        checker.stop();
        assert!(!running(&checker));
        checker.ask(|_| {});
        assert_eq!(STARTED.load(Ordering::SeqCst), 2);
        drop(checker);
        assert_eq!(events_logged(session, &folder), Vec::<String>::new());
    }

    #[test]
    fn no_dictionary_is_logged_once_and_never_tried_again() {
        let (session, folder) = logging_session("spelling-none");
        let checker = Checker::new(&session, || Ok(None));
        assert!(checker.ask(|_| {}).is_none());
        assert!(checker.ask(|_| {}).is_none());
        drop(checker);
        assert_eq!(events_logged(session, &folder), ["spelling not_available"]);
    }

    #[test]
    fn a_checker_that_cannot_start_is_logged_once_and_never_tried_again() {
        let (session, folder) = logging_session("spelling-fail");
        let checker = Checker::new(&session, || Err(flickmark_win::Error::SpellingStopped));
        assert!(checker.ask(|_| {}).is_none());
        assert!(checker.ask(|_| {}).is_none());
        drop(checker);
        assert_eq!(events_logged(session, &folder), ["spelling not_started"]);
    }

    #[test]
    fn unusable_flags_are_logged_once_with_their_count() {
        let (session, folder) = logging_session("spelling-refused");
        let logged = Logged::default();
        assert_eq!(
            checked(Some(finding(0)), &logged, &session),
            Some(Vec::new())
        );
        assert_eq!(
            checked(Some(finding(2)), &logged, &session),
            Some(Vec::new())
        );
        assert_eq!(
            checked(Some(finding(3)), &logged, &session),
            Some(Vec::new())
        );
        assert_eq!(events_logged(session, &folder), ["spelling refused 2"]);
    }

    #[test]
    fn a_failed_request_shows_nothing_and_is_logged_once() {
        let (session, folder) = logging_session("spelling-stopped");
        let logged = Logged::default();
        let failed = || {
            Some(Answer::<()>::Done(Err(
                flickmark_win::Error::SpellingStopped,
            )))
        };
        assert_eq!(answered(failed(), &logged, &session), None);
        assert_eq!(answered(failed(), &logged, &session), None);
        assert_eq!(events_logged(session, &folder), ["spelling stopped"]);
    }

    #[test]
    fn a_superseded_or_dropped_request_shows_nothing_and_logs_nothing() {
        let (session, folder) = logging_session("spelling-superseded");
        let logged = Logged::default();
        assert_eq!(
            answered(Some(Answer::<()>::Superseded), &logged, &session),
            None
        );
        assert_eq!(answered(None::<Answer<()>>, &logged, &session), None);
        assert_eq!(events_logged(session, &folder), Vec::<String>::new());
    }
}
