use std::rc::Rc;

use flickmark_core::{IgnoredWords, Misspelling};
use futures::channel::oneshot;
use gpui::{App, Global};

/// Where the answer to one spelling request goes, from any thread. Dropping it unsent means the
/// request has no answer, and the editor shows nothing new.
pub struct Reply<T>(oneshot::Sender<T>);

impl<T> Reply<T> {
    /// Hands `value` to whoever awaits the request.
    pub fn send(self, value: T) {
        // One no longer waiting has moved on to a newer request or closed, and wants nothing
        // from an older one.
        let _ = self.0.send(value);
    }
}

/// A new request: the [`Reply`] to answer it on, which may go to another thread, and the answer,
/// to await on any thread: `Some` with what was sent, or `None` once the `Reply` is dropped
/// unsent.
pub fn request<T: Send>() -> (Reply<T>, impl Future<Output = Option<T>>) {
    let (sender, receiver) = oneshot::channel();
    // The receiver fails only when the sender was dropped, which is what None says.
    (Reply(sender), async move { receiver.await.ok() })
}

type Check = Rc<dyn Fn(&str, Reply<Vec<Misspelling>>)>;
type Suggest = Rc<dyn Fn(&str, Reply<Vec<String>>)>;
type OnIgnored = Rc<dyn Fn(&IgnoredWords, &mut App)>;

/// The spell checker the app gave, and the words the user chose to ignore.
pub(crate) struct Spelling {
    pub(crate) check: Check,
    pub(crate) suggest: Suggest,
    pub(crate) ignored: IgnoredWords,
    pub(crate) on_ignored: OnIgnored,
}

impl Global for Spelling {}

/// Checks the spelling of each open text box from now on: `check` is given the box's text and
/// replies with the misspellings in it, and `suggest` is given a flagged word and replies with
/// spellings to offer for it. Words in `ignored` are never flagged, and `on_ignored` is given
/// the new list each time the user ignores a word. With no call, nothing is checked.
pub fn use_spelling(
    cx: &mut App,
    check: impl Fn(&str, Reply<Vec<Misspelling>>) + 'static,
    suggest: impl Fn(&str, Reply<Vec<String>>) + 'static,
    ignored: IgnoredWords,
    on_ignored: impl Fn(&IgnoredWords, &mut App) + 'static,
) {
    cx.set_global(Spelling {
        check: Rc::new(check),
        suggest: Rc::new(suggest),
        ignored,
        on_ignored: Rc::new(on_ignored),
    });
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;

    use super::*;

    #[test]
    fn a_request_answers_what_was_sent_from_another_thread_or_none_once_the_reply_is_dropped() {
        let (reply, answer) = request();
        std::thread::spawn(move || reply.send(7)).join().unwrap();
        assert_eq!(block_on(answer), Some(7));
        let (reply, answer) = request::<u8>();
        drop(reply);
        assert_eq!(block_on(answer), None);
    }
}
