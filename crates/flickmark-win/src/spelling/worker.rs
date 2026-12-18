use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

use super::{Checked, Speller};
use crate::Error;

/// What the spelling thread answers a request with.
#[derive(Debug)]
pub enum Answer<T> {
    Done(Result<T, Error>),
    /// The request was never run: a newer check came in while it waited, or the thread closed.
    Superseded,
}

type Reply<T> = Box<dyn FnOnce(Answer<T>) + Send>;

/// The user's spell checker on a thread of its own, so a long check never holds up the caller.
/// Replies are called on that thread. A failed request stops the checker: every later one is
/// answered with [`Error::SpellingStopped`]. Dropping it answers what still waits as
/// superseded and ends the thread.
pub struct SpellingThread {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

#[derive(Default)]
struct Queue {
    check: Option<(String, Reply<Checked>)>,
    suggestions: VecDeque<(String, Reply<Vec<String>>)>,
    superseded: Vec<Reply<Checked>>,
    closing: bool,
}

enum Work {
    Check(String, Reply<Checked>),
    Suggest(String, Reply<Vec<String>>),
    Supersede(Vec<Reply<Checked>>),
    Close(Queue),
}

impl SpellingThread {
    /// The thread, once it has made the spell checker for the user's default language, or None
    /// when Windows has no dictionary for it.
    ///
    /// # Errors
    ///
    /// [`Error::SpellingThread`] if the thread cannot start, [`Error::Spelling`] if the language
    /// cannot be read or Windows will not make the checker.
    pub fn for_user_language() -> Result<Option<Self>, Error> {
        Self::start(Speller::for_user_language, Speller::check, Speller::suggest)
    }

    /// Checks `text` and calls `reply` with the result, unless a newer check comes in first.
    pub fn check(&self, text: &str, reply: impl FnOnce(Answer<Checked>) + Send + 'static) {
        let mut queue = self.shared.lock();
        if let Some((_, waiting)) = queue.check.replace((text.to_owned(), Box::new(reply))) {
            queue.superseded.push(waiting);
        }
        self.shared.changed.notify_one();
    }

    /// Asks for suggestions for `word` and calls `reply` with them. Every request is answered,
    /// in the order asked.
    pub fn suggest(&self, word: &str, reply: impl FnOnce(Answer<Vec<String>>) + Send + 'static) {
        let mut queue = self.shared.lock();
        queue
            .suggestions
            .push_back((word.to_owned(), Box::new(reply)));
        self.shared.changed.notify_one();
    }

    /// Starts the thread, which makes its checker with `make` in its own COM apartment and
    /// serves requests with `check` and `suggest`. The checker never leaves that thread.
    fn start<S: 'static>(
        make: impl FnOnce() -> Result<Option<S>, Error> + Send + 'static,
        check: fn(&S, &str) -> Result<Checked, Error>,
        suggest: fn(&S, &str) -> Result<Vec<String>, Error>,
    ) -> Result<Option<Self>, Error> {
        let shared = Arc::new(Shared::default());
        let (tell, told) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("spelling".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                move || {
                    // SAFETY: balanced below, after the checker is dropped.
                    let apartment = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok();
                    let initialised = apartment.is_ok();
                    let waited_on = "the starter waits for this answer";
                    match apartment.map_err(Error::Spelling).and_then(|()| make()) {
                        Ok(Some(checker)) => {
                            tell.send(Ok(true)).expect(waited_on);
                            serve(&shared, &checker, check, suggest);
                        }
                        Ok(None) => tell.send(Ok(false)).expect(waited_on),
                        Err(error) => tell.send(Err(error)).expect(waited_on),
                    }
                    if initialised {
                        // SAFETY: balances the CoInitializeEx above; the checker is dropped.
                        unsafe { CoUninitialize() };
                    }
                }
            })
            .map_err(Error::SpellingThread)?;
        let started = told
            .recv()
            .expect("the spelling thread answers before it ends");
        let thread = Self {
            shared,
            thread: Some(thread),
        };
        match started {
            Ok(true) => Ok(Some(thread)),
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Drop for SpellingThread {
    fn drop(&mut self) {
        self.shared.lock().closing = true;
        self.shared.changed.notify_one();
        if let Some(thread) = self.thread.take() {
            thread.join().expect("the spelling thread does not panic");
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue
            .lock()
            .expect("nothing panics while holding the spelling queue")
    }

    /// The next thing to do: answers for superseded checks first, then suggestions, which the
    /// user waits on with a menu open, then the latest check.
    fn next(&self) -> Work {
        let mut queue = self.lock();
        loop {
            if queue.closing {
                return Work::Close(std::mem::take(&mut *queue));
            }
            if !queue.superseded.is_empty() {
                return Work::Supersede(std::mem::take(&mut queue.superseded));
            }
            if let Some((word, reply)) = queue.suggestions.pop_front() {
                return Work::Suggest(word, reply);
            }
            if let Some((text, reply)) = queue.check.take() {
                return Work::Check(text, reply);
            }
            queue = self
                .changed
                .wait(queue)
                .expect("nothing panics while holding the spelling queue");
        }
    }
}

fn serve<S>(
    shared: &Shared,
    checker: &S,
    check: fn(&S, &str) -> Result<Checked, Error>,
    suggest: fn(&S, &str) -> Result<Vec<String>, Error>,
) {
    let mut stopped = false;
    loop {
        match shared.next() {
            Work::Check(text, reply) => reply(answered(&mut stopped, || check(checker, &text))),
            Work::Suggest(word, reply) => {
                reply(answered(&mut stopped, || suggest(checker, &word)));
            }
            Work::Supersede(replies) => replies
                .into_iter()
                .for_each(|reply| reply(Answer::Superseded)),
            Work::Close(queue) => {
                queue
                    .superseded
                    .into_iter()
                    .for_each(|reply| reply(Answer::Superseded));
                if let Some((_, reply)) = queue.check {
                    reply(Answer::Superseded);
                }
                for (_, reply) in queue.suggestions {
                    reply(Answer::Superseded);
                }
                return;
            }
        }
    }
}

/// The answer `run` gives, unless the checker has `stopped` after an earlier failure; a failure
/// now stops it.
fn answered<T>(stopped: &mut bool, run: impl FnOnce() -> Result<T, Error>) -> Answer<T> {
    if *stopped {
        return Answer::Done(Err(Error::SpellingStopped));
    }
    let result = run();
    *stopped = result.is_err();
    Answer::Done(result)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender};
    use std::time::Duration;

    use windows::Win32::Foundation::E_FAIL;
    use windows::core::h;

    use super::*;

    /// A checker that reports each text it is asked about, waits for the gate on "slow" and
    /// fails on "fail".
    struct Fake {
        seen: Sender<String>,
        gate: Receiver<()>,
    }

    fn run(fake: &Fake, text: &str) -> Result<(), Error> {
        fake.seen.send(text.to_owned()).unwrap();
        match text {
            "slow" => fake.gate.recv().unwrap(),
            "fail" => return Err(Error::Spelling(E_FAIL.into())),
            _ => {}
        }
        Ok(())
    }

    fn fake_check(fake: &Fake, text: &str) -> Result<Checked, Error> {
        run(fake, text).map(|()| Checked {
            misspelled: Vec::new(),
            refused: 0,
        })
    }

    fn fake_suggest(fake: &Fake, word: &str) -> Result<Vec<String>, Error> {
        run(fake, word).map(|()| Vec::new())
    }

    /// A thread over the fake, what it was asked, and the gate that lets "slow" finish.
    fn faked() -> (SpellingThread, Receiver<String>, Sender<()>) {
        let (seen, asked) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        let thread = SpellingThread::start(
            move || Ok(Some(Fake { seen, gate })),
            fake_check,
            fake_suggest,
        )
        .unwrap()
        .unwrap();
        (thread, asked, open)
    }

    /// A reply that sends `label` and how it was answered to `answers`.
    fn reply<T>(answers: &Sender<String>, label: &str) -> impl FnOnce(Answer<T>) + Send + use<T> {
        let (answers, label) = (answers.clone(), label.to_owned());
        move |answer| {
            let how = match answer {
                Answer::Done(Ok(_)) => "done".to_owned(),
                Answer::Done(Err(error)) => error.to_string(),
                Answer::Superseded => "superseded".to_owned(),
            };
            answers.send(format!("{label} {how}")).unwrap();
        }
    }

    fn next(receiver: &Receiver<String>) -> String {
        receiver.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn a_check_still_waiting_when_a_newer_one_comes_in_is_superseded_unrun() {
        let (thread, asked, open) = faked();
        let (answers, answered) = mpsc::channel();
        thread.check("slow", reply(&answers, "slow"));
        assert_eq!(next(&asked), "slow");
        thread.check("old", reply(&answers, "old"));
        thread.check("new", reply(&answers, "new"));
        open.send(()).unwrap();
        let answers: Vec<_> = (0..3).map(|_| next(&answered)).collect();
        assert_eq!(answers, ["slow done", "old superseded", "new done"]);
        assert_eq!(next(&asked), "new");
    }

    #[test]
    fn suggestions_are_all_answered_in_the_order_asked() {
        let (thread, asked, open) = faked();
        let (answers, answered) = mpsc::channel();
        thread.check("slow", reply(&answers, "slow"));
        assert_eq!(next(&asked), "slow");
        for word in ["a", "b", "c"] {
            thread.suggest(word, reply(&answers, word));
        }
        open.send(()).unwrap();
        let answers: Vec<_> = (0..4).map(|_| next(&answered)).collect();
        assert_eq!(answers, ["slow done", "a done", "b done", "c done"]);
    }

    #[test]
    fn a_failure_stops_the_checker_for_every_later_request() {
        let (thread, asked, _open) = faked();
        let (answers, answered) = mpsc::channel();
        thread.check("fail", reply(&answers, "fail"));
        assert_eq!(next(&answered), "fail Windows' spell checker failed");
        thread.suggest("word", reply(&answers, "word"));
        thread.check("text", reply(&answers, "text"));
        let mut later: Vec<_> = (0..2).map(|_| next(&answered)).collect();
        later.sort();
        let stopped = "the spell checker stopped after an earlier failure";
        assert_eq!(
            later,
            [format!("text {stopped}"), format!("word {stopped}")]
        );
        drop(thread);
        assert_eq!(asked.iter().collect::<Vec<_>>(), ["fail"]);
    }

    #[test]
    fn dropping_the_thread_answers_every_request_and_ends_it() {
        let (thread, asked, open) = faked();
        let (answers, answered) = mpsc::channel();
        thread.check("slow", reply(&answers, "slow"));
        assert_eq!(next(&asked), "slow");
        thread.check("text", reply(&answers, "text"));
        thread.suggest("word", reply(&answers, "word"));
        open.send(()).unwrap();
        drop(thread);
        assert_eq!(answered.try_iter().count(), 3);
        assert!(asked.recv().is_err(), "the thread has ended");
    }

    #[test]
    fn closing_answers_what_still_waits_as_superseded_without_running_it() {
        let shared = Shared::default();
        let (answers, answered) = mpsc::channel();
        {
            let mut queue = shared.lock();
            queue.check = Some(("text".to_owned(), Box::new(reply(&answers, "text"))));
            queue.superseded.push(Box::new(reply(&answers, "old")));
            queue
                .suggestions
                .push_back(("word".to_owned(), Box::new(reply(&answers, "word"))));
            queue.closing = true;
        }
        let (seen, asked) = mpsc::channel();
        let (_open, gate) = mpsc::channel();
        serve(&shared, &Fake { seen, gate }, fake_check, fake_suggest);
        let mut answers: Vec<_> = answered.try_iter().collect();
        answers.sort();
        assert_eq!(
            answers,
            ["old superseded", "text superseded", "word superseded"]
        );
        assert_eq!(asked.try_iter().count(), 0);
    }

    #[test]
    fn no_dictionary_means_no_thread() {
        let started = SpellingThread::start(|| Ok(None::<Fake>), fake_check, fake_suggest);
        assert!(started.unwrap().is_none());
    }

    #[test]
    fn the_windows_checker_answers_from_its_own_thread() {
        let english = || Speller::for_language(h!("en-US"));
        let Some(thread) =
            SpellingThread::start(english, Speller::check, Speller::suggest).unwrap()
        else {
            println!("skipped: Windows has no en-US dictionary here");
            return;
        };
        let (ranges, answered) = mpsc::channel();
        thread.check("teh quick", move |answer| {
            let Answer::Done(Ok(checked)) = answer else {
                panic!("the check was answered with {answer:?}");
            };
            let flagged: Vec<_> = checked
                .misspelled
                .iter()
                .map(flickmark_core::Misspelling::range)
                .collect();
            ranges.send(flagged).unwrap();
        });
        assert_eq!(
            answered.recv_timeout(Duration::from_secs(10)).unwrap(),
            vec![(0..3)]
        );
    }
}
