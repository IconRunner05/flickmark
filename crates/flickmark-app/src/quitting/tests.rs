use std::cell::Cell;

use super::*;

/// A stand-in for the rest of Flickmark that records what Exit did to it, and holds the jobs
/// Exit left for later so a test runs them when it chooses.
#[derive(Default)]
struct Stage {
    out: RefCell<Vec<Output>>,
    quits: Cell<u32>,
    abandons: Cell<u32>,
    closes: Rc<Cell<u32>>,
    waits: RefCell<Vec<(Duration, Job)>>,
    once_landed: RefCell<Option<Job>>,
    asked: RefCell<Vec<Question>>,
    answer: RefCell<Option<Answered>>,
}

impl Stage {
    fn exit(self: &Rc<Self>) -> Rc<Exit> {
        let (quit, after, out, landed, ask, abandon) = (
            Rc::clone(self),
            Rc::clone(self),
            Rc::clone(self),
            Rc::clone(self),
            Rc::clone(self),
            Rc::clone(self),
        );
        Exit::new(World {
            quit: Box::new(move || quit.quits.set(quit.quits.get() + 1)),
            after: Box::new(move |wait, job| after.waits.borrow_mut().push((wait, job))),
            out: Box::new(move || out.out.borrow().clone()),
            once_all_landed: Box::new(move |then| {
                if landed.out.borrow().is_empty() {
                    then();
                } else {
                    *landed.once_landed.borrow_mut() = Some(then);
                }
            }),
            ask: Box::new(move |question, answered| {
                ask.asked.borrow_mut().push(question);
                *ask.answer.borrow_mut() = Some(answered);
                let closes = Rc::clone(&ask.closes);
                Box::new(move || closes.set(closes.get() + 1))
            }),
            abandon: Box::new(move || abandon.abandons.set(abandon.abandons.get() + 1)),
        })
    }

    fn out(self: &Rc<Self>, out: &[Output]) -> Rc<Self> {
        *self.out.borrow_mut() = out.to_vec();
        Rc::clone(self)
    }

    fn wait_passes(&self) {
        let waits: Vec<_> = self.waits.borrow_mut().drain(..).collect();
        for (wait, job) in waits {
            assert_eq!(wait, PATIENCE);
            job();
        }
    }

    fn all_land(&self) {
        self.out.borrow_mut().clear();
        let then = self.once_landed.borrow_mut().take();
        then.expect("Exit waits for the deliveries out")();
    }

    fn answer(&self, answer: Answer) {
        let answered = self.answer.borrow_mut().take();
        answered.expect("the question shows")(answer);
    }
}

fn shown(stage: &Stage) -> Vec<(&'static str, &'static str)> {
    stage
        .asked
        .borrow()
        .iter()
        .map(|question| (question.instruction, question.content))
        .collect()
}

#[test]
fn exit_with_nothing_out_quits_at_once_and_waits_for_nothing() {
    let stage = Rc::new(Stage::default());
    stage.exit().asked();
    assert_eq!(stage.quits.get(), 1, "it did not quit");
    assert!(
        stage.waits.borrow().is_empty(),
        "it waited with nothing out"
    );
}

#[test]
fn everything_landing_within_the_wait_quits_without_asking() {
    let stage = Rc::new(Stage::default()).out(&[Output::Save]);
    let exit = stage.exit();
    exit.asked();
    assert_eq!(stage.quits.get(), 0, "it quit with a save out");
    stage.all_land();
    assert_eq!(stage.quits.get(), 1, "it did not quit once the save landed");
    stage.wait_passes();
    assert!(shown(&stage).is_empty(), "it asked after quitting");
}

#[test]
fn still_out_after_the_wait_it_asks_and_quit_anyway_abandons_the_saves_and_quits() {
    let stage = Rc::new(Stage::default()).out(&[Output::Save, Output::Copy]);
    let exit = stage.exit();
    exit.asked();
    stage.wait_passes();
    assert_eq!(
        shown(&stage),
        [(
            "A save and a copy are still in progress.",
            "If you quit now, they will be lost."
        )],
        "it did not ask, or named what is out wrongly"
    );
    stage.answer(Answer::QuitAnyway);
    assert_eq!(stage.abandons.get(), 1, "the partial files were left");
    assert_eq!(stage.quits.get(), 1, "Quit anyway did not quit");
    stage.all_land();
    assert_eq!(
        stage.quits.get(),
        1,
        "the deliveries landing after Quit anyway quit again"
    );
}

#[test]
fn keep_waiting_quits_once_everything_lands_and_abandons_nothing() {
    let stage = Rc::new(Stage::default()).out(&[Output::Copy]);
    let exit = stage.exit();
    exit.asked();
    stage.wait_passes();
    assert_eq!(
        shown(&stage),
        [(
            "A copy is still in progress.",
            "If you quit now, it will be lost."
        )]
    );
    stage.answer(Answer::KeepWaiting);
    assert_eq!(stage.quits.get(), 0, "Keep waiting quit");
    stage.all_land();
    assert_eq!(stage.quits.get(), 1, "it did not quit once the copy landed");
    assert_eq!(stage.abandons.get(), 0, "Keep waiting abandoned the saves");
}

#[test]
fn everything_landing_while_it_asks_closes_the_question_and_quits() {
    let stage = Rc::new(Stage::default()).out(&[Output::Save]);
    let exit = stage.exit();
    exit.asked();
    stage.wait_passes();
    assert_eq!(
        shown(&stage),
        [(
            "A save is still in progress.",
            "If you quit now, it will be lost."
        )]
    );
    stage.all_land();
    assert_eq!(stage.closes.get(), 1, "the question stayed up");
    assert_eq!(stage.quits.get(), 1, "it did not quit");
    stage.answer(Answer::KeepWaiting);
    assert_eq!(
        stage.quits.get(),
        1,
        "the closed question's answer did something"
    );
}

#[test]
fn exit_again_changes_nothing_while_it_waits_or_asks_but_asks_at_once_after_keep_waiting() {
    let stage = Rc::new(Stage::default()).out(&[Output::Save]);
    let exit = stage.exit();
    exit.asked();
    exit.asked();
    assert_eq!(
        stage.waits.borrow().len(),
        1,
        "Exit again waited a second time"
    );
    stage.wait_passes();
    exit.asked();
    assert_eq!(shown(&stage).len(), 1, "Exit again asked a second question");
    stage.answer(Answer::KeepWaiting);
    exit.asked();
    assert_eq!(
        shown(&stage).len(),
        2,
        "Exit after Keep waiting did not ask at once"
    );
    assert!(
        stage.waits.borrow().is_empty(),
        "Exit after Keep waiting waited again"
    );
}
