use std::rc::Rc;

use flickmark_core::{IgnoredWords, Misspelling};
use futures::channel::oneshot;
use gpui::{App, Global};

/// Where the answer to one spelling request goes, from any thread. Dropping it unsent means the
/// request has no answer, and the editor shows nothing new.
pub struct Reply<T>(oneshot::Sender<T>);

impl<T> Reply<T> {
    /// Hands `value` to the editor that asked.
    pub fn send(self, value: T) {
        // An editor no longer waiting has moved on to newer text or closed the box, and wants
        // nothing from an older request.
        let _ = self.0.send(value);
    }
}

/// A request and the receiver its answer arrives on.
pub(crate) fn request<T>() -> (Reply<T>, oneshot::Receiver<T>) {
    let (sender, receiver) = oneshot::channel();
    (Reply(sender), receiver)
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
