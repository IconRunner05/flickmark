use futures::channel::oneshot;

/// Where the answer to one request goes, from any thread. Dropping it unsent means the request
/// has no answer, which the one awaiting it sees as `None`.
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
