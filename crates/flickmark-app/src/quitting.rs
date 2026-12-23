//! Exit: quit at once with nothing out, or else wait for every copy and save still out to land,
//! and after a short wait ask whether to quit anyway.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::Duration;

use flickmark_core::Output;
use flickmark_editor::AsyncApp;
use flickmark_win::exit_question::{self, Answer};

use crate::Session;

/// How long Exit waits for the deliveries still out before it asks.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long Quit anyway waits for the partial files to go: a folder on a network that has gone
/// can hold the removal much longer.
const ABANDON_LIMIT: Duration = Duration::from_secs(1);

/// What Exit asks, in words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Question {
    instruction: &'static str,
    content: &'static str,
}

/// Closes a question that shows.
type Close = Box<dyn Fn()>;
/// Work run later, once.
type Job = Box<dyn FnOnce()>;
/// What is done with the answer when it comes.
type Answered = Box<dyn FnOnce(Answer)>;

/// What Exit does to the rest of Flickmark: the app's own, or a test's stand-ins.
struct World {
    quit: Box<dyn Fn()>,
    /// Runs the job once the time has passed.
    after: Box<dyn Fn(Duration, Job)>,
    /// What the deliveries still out are.
    out: Box<dyn Fn() -> Vec<Output>>,
    /// Runs the job once every delivery out has landed, at once if none is.
    once_all_landed: Box<dyn Fn(Job)>,
    /// Shows the question and gives its answer to the job when it comes.
    ask: Box<dyn Fn(Question, Answered) -> Close>,
    /// Stops the saves still out and removes their partial files.
    abandon: Box<dyn Fn()>,
}

/// Exit's progress, from the first Exit asked on.
pub(crate) struct Exit {
    state: RefCell<State>,
    world: World,
}

enum State {
    Running,
    Waiting,
    Asking(Close),
    KeptWaiting,
    Quitting,
}

impl Exit {
    fn new(world: World) -> Rc<Self> {
        Rc::new(Self {
            state: RefCell::new(State::Running),
            world,
        })
    }

    /// The user chose Exit. Waiting or asking, it changes nothing; after Keep waiting it asks
    /// again at once.
    pub(crate) fn asked(self: &Rc<Self>) {
        let kept_waiting = match &*self.state.borrow() {
            State::Running => false,
            State::KeptWaiting => true,
            State::Waiting | State::Asking(_) | State::Quitting => return,
        };
        if kept_waiting {
            return self.ask();
        }
        if (self.world.out)().is_empty() {
            return self.quit();
        }
        self.set(State::Waiting);
        let landed = Rc::clone(self);
        (self.world.once_all_landed)(Box::new(move || landed.all_landed()));
        let waited = Rc::downgrade(self);
        (self.world.after)(
            PATIENCE,
            Box::new(move || {
                if let Some(exit) = waited.upgrade()
                    && matches!(*exit.state.borrow(), State::Waiting)
                {
                    exit.ask();
                }
            }),
        );
    }

    fn ask(self: &Rc<Self>) {
        let answering = Rc::downgrade(self);
        let close = (self.world.ask)(
            question(&(self.world.out)()),
            Box::new(move |answer| {
                if let Some(exit) = answering.upgrade() {
                    exit.answered(answer);
                }
            }),
        );
        self.set(State::Asking(close));
    }

    fn answered(&self, answer: Answer) {
        if !matches!(*self.state.borrow(), State::Asking(_)) {
            return;
        }
        match answer {
            Answer::QuitAnyway => {
                (self.world.abandon)();
                self.quit();
            }
            Answer::KeepWaiting => self.set(State::KeptWaiting),
        }
    }

    fn all_landed(&self) {
        match self.state.replace(State::Quitting) {
            State::Asking(close) => {
                close();
                (self.world.quit)();
            }
            State::Waiting | State::KeptWaiting => (self.world.quit)(),
            State::Running | State::Quitting => {}
        }
    }

    fn quit(&self) {
        self.set(State::Quitting);
        (self.world.quit)();
    }

    fn set(&self, state: State) {
        *self.state.borrow_mut() = state;
    }
}

/// What the question says of the deliveries `out`, which hold at least one.
fn question(out: &[Output]) -> Question {
    let (saves, copies) = (out.contains(&Output::Save), out.contains(&Output::Copy));
    let (instruction, one) = match (saves, copies) {
        (true, true) => ("A save and a copy are still in progress.", false),
        (true, false) => ("A save is still in progress.", true),
        (false, true) => ("A copy is still in progress.", true),
        (false, false) => unreachable!("Exit asks only while a delivery is out"),
    };
    Question {
        instruction,
        content: if one {
            "If you quit now, it will be lost."
        } else {
            "If you quit now, they will be lost."
        },
    }
}

/// Exit from the tray: the session's own [`Exit`], made at the first one.
pub(crate) fn exit_asked(
    app: &AsyncApp,
    session: &Rc<Session>,
    after: impl Fn(Duration, Job) + 'static,
) {
    let exit = Rc::clone(
        session
            .exit
            .get_or_init(|| Exit::new(world(app, Rc::downgrade(session), after))),
    );
    exit.asked();
}

fn world(app: &AsyncApp, session: Weak<Session>, after: impl Fn(Duration, Job) + 'static) -> World {
    let (quitter, asker) = (app.clone(), app.clone());
    let (out, landing, asking, abandoning) =
        (session.clone(), session.clone(), session.clone(), session);
    World {
        quit: Box::new(move || {
            quitter
                .spawn(async move |cx| cx.update(|cx| cx.quit()))
                .detach();
        }),
        after: Box::new(after),
        out: Box::new(move || {
            out.upgrade()
                .map_or_else(Vec::new, |session| session.delivery_order.out())
        }),
        once_all_landed: Box::new(move |then| {
            if let Some(session) = landing.upgrade() {
                session.delivery_order.once_all_landed(then);
            }
        }),
        ask: Box::new(move |question, answered| {
            let Some(session) = asking.upgrade() else {
                return Box::new(|| {});
            };
            show(&asker, &session, question, answered)
        }),
        abandon: Box::new(move || {
            if let Some(session) = abandoning.upgrade() {
                abandon(&session);
            }
        }),
    }
}

fn show(app: &AsyncApp, session: &Rc<Session>, question: Question, answered: Answered) -> Close {
    let share_done = session.delivery_order.share_done();
    let (reply, answer) = flickmark_editor::request();
    let closer = exit_question::show(
        question.instruction.to_owned(),
        question.content.to_owned(),
        Box::new(move || u16::try_from(share_done()).expect("a share done is at most 1000")),
        Box::new(move |answer| reply.send(answer)),
    );
    let logging = Rc::clone(session);
    app.spawn(async move |_| {
        let answer = answer
            .await
            .expect("the question's thread answers before it ends");
        let answer = answer.unwrap_or_else(|error| {
            // With no question shown, Exit goes on waiting; another Exit asks again.
            logging.log_failure("exit", "question not_shown", &error);
            Answer::KeepWaiting
        });
        answered(answer);
    })
    .detach();
    let logging = Rc::clone(session);
    Box::new(move || {
        if let Err(error) = closer.close() {
            logging.log_failure("exit", "question not_closed", &error);
        }
    })
}

/// Stops the saves still out and removes their partial files, waiting at most
/// [`ABANDON_LIMIT`].
fn abandon(session: &Session) {
    let partials = std::sync::Arc::clone(&session.partial_files);
    let (sent, refused) = mpsc::channel();
    // Not joined: a removal held by a folder that has gone ends with the process.
    std::thread::spawn(move || {
        // Past the limit Exit has stopped listening.
        let _ = sent.send(partials.abandon());
    });
    match refused.recv_timeout(ABANDON_LIMIT) {
        Ok(refused) => {
            for (_, error) in refused {
                session.log_failure("exit", "partial_file not_removed", &error);
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            session.log_line("exit", |_| String::from("partial_files removal_timed_out"));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            unreachable!("the removal thread sends before it ends")
        }
    }
}

#[cfg(test)]
mod tests;
