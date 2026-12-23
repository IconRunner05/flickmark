use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

use super::*;
use crate::overlay::tests::screen;

const DEADLINE: Duration = Duration::from_secs(5);

/// A question shown, and where its answer arrives.
struct Question {
    closer: Closer,
    answers: Receiver<windows::core::Result<Answer>>,
}

fn show_question(done: Box<dyn Fn() -> u16 + Send>) -> Question {
    let (answer, answers) = channel();
    let closer = show(
        String::from("A save is still in progress."),
        String::from("If you quit now, it will be lost."),
        done,
        Box::new(move |answered| {
            // The test may have failed and stopped listening.
            let _ = answer.send(answered);
        }),
    );
    Question { closer, answers }
}

/// The question, shown with its bar at `done`, and a line that hears each time the dialog reads
/// the bar, from its creation on.
fn shown_reading(done: Arc<AtomicU16>) -> (Question, Receiver<()>) {
    let (read, reads) = channel();
    let question = show_question(Box::new(move || {
        // The test may stop listening once it has its answer.
        let _ = read.send(());
        done.load(Ordering::Relaxed)
    }));
    (question, reads)
}

/// The question once its dialog is up.
fn shown() -> Question {
    let (question, reads) = shown_reading(Arc::default());
    // The first read comes as the dialog is created, before it records its window; the second
    // is the first timer's, after creation has finished.
    for _ in 0..2 {
        if let Err(error) = reads.recv_timeout(DEADLINE) {
            panic!(
                "the dialog is up within the deadline: {error:?}, answered {:?}",
                question.answers.try_recv()
            );
        }
    }
    question
}

fn answered(question: &Question) -> Answer {
    question
        .answers
        .recv_timeout(DEADLINE)
        .expect("the question is answered within the deadline")
        .expect("the dialog shows")
}

fn post(question: &Question, message: u32, wparam: usize) {
    let window = question.closer.window().expect("the dialog is up");
    // SAFETY: the dialog's window, live until it is answered; the message carries no pointers.
    unsafe { PostMessageW(Some(window), message, WPARAM(wparam), LPARAM(0)) }
        .expect("the dialog takes the message");
}

#[test]
fn closing_ends_the_question_before_or_after_it_shows() {
    let _screen = screen();
    // The dialog reads the bar before it records its window, so holding the first read holds
    // the question just short of showing.
    let (release, released) = channel::<()>();
    let early = show_question(Box::new(move || {
        // Released, or the test is over.
        let _ = released.recv_timeout(DEADLINE);
        0
    }));
    early.closer.close().expect("the close is held");
    drop(release);
    assert_eq!(
        answered(&early),
        Answer::KeepWaiting,
        "closed before it showed"
    );
    let late = shown();
    late.closer.close().expect("the dialog takes the close");
    assert_eq!(
        answered(&late),
        Answer::KeepWaiting,
        "closed while it showed"
    );
}

#[test]
fn enter_and_esc_answer_keep_waiting() {
    let _screen = screen();
    for key in [VK_RETURN, VK_ESCAPE] {
        let question = shown();
        post(&question, WM_KEYDOWN, usize::from(key.0));
        assert_eq!(answered(&question), Answer::KeepWaiting, "{key:?}");
    }
}

#[test]
fn quit_anyway_answers_quit_anyway() {
    let _screen = screen();
    let question = shown();
    post(&question, TDM_CLICK_BUTTON.0 as u32, QUIT_ANYWAY as usize);
    assert_eq!(answered(&question), Answer::QuitAnyway);
}

#[test]
fn the_bar_moves_to_the_work_done_as_it_grows() {
    let _screen = screen();
    let done = Arc::new(AtomicU16::new(0));
    let (question, reads) = shown_reading(Arc::clone(&done));
    reads.recv_timeout(DEADLINE).expect("the dialog is created");
    done.store(400, Ordering::Relaxed);
    // The second read is a timer's, done with 400; once a third starts, the second is on the bar.
    for _ in 0..2 {
        reads
            .recv_timeout(DEADLINE)
            .expect("the dialog's timer reads the bar");
    }
    let window = question.closer.window().expect("the dialog is up");
    // SAFETY: the dialog's window; the message carries no pointers. It returns the bar's position
    // before this one, which is the same 400.
    let before = unsafe {
        SendMessageW(
            window,
            TDM_SET_PROGRESS_BAR_POS.0 as u32,
            Some(WPARAM(400)),
            None,
        )
    };
    question.closer.close().expect("the dialog takes the close");
    answered(&question);
    assert_eq!(before.0, 400, "the bar did not follow the work done");
}
