use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use flickmark_core::Output;

/// How far a delivery has got: its steps done, and a save's bytes written in its last step.
#[derive(Default)]
pub(crate) struct Progress {
    steps: AtomicU32,
    pub(super) written: AtomicU64,
    pub(super) to_write: AtomicU64,
}

/// A delivery's steps: its document made, flattened, encoded, and copied or saved.
const STEPS: u32 = 4;
/// A delivery done, in thousandths.
pub(super) const WHOLE: u64 = 1000;

impl Progress {
    /// One more of the delivery's steps is done.
    pub(crate) fn stepped(&self) {
        self.steps.fetch_add(1, Ordering::Relaxed);
    }

    /// The delivery's share done, in thousandths.
    pub(super) fn done(&self) -> u64 {
        let steps = u64::from(self.steps.load(Ordering::Relaxed).min(STEPS));
        let to_write = self.to_write.load(Ordering::Relaxed);
        let writing = if steps < u64::from(STEPS) && to_write > 0 {
            self.written.load(Ordering::Relaxed).min(to_write) * WHOLE / to_write
        } else {
            0
        };
        (steps * WHOLE + writing) / u64::from(STEPS)
    }
}

/// Deliveries finished on a worker, landed on the UI thread in the order they were asked
/// for, so their thumbnails and warnings come in that order.
#[derive(Default)]
pub(crate) struct DeliveryOrder {
    asked: Cell<u64>,
    landed: Cell<u64>,
    waiting: RefCell<BTreeMap<u64, Box<dyn FnOnce()>>>,
    once_all_landed: RefCell<Option<Box<dyn FnOnce()>>>,
    /// What each delivery still out is, by its place.
    out: RefCell<BTreeMap<u64, Output>>,
    /// How far each delivery asked since the last time all had landed has got, landed or not,
    /// so the share done never falls as one lands.
    progress: Arc<Mutex<Vec<Arc<Progress>>>>,
}

impl DeliveryOrder {
    /// The place in line of an `output` being asked for now, and where its worker counts how
    /// far it has got.
    pub(crate) fn ask(&self, output: Output) -> (u64, Arc<Progress>) {
        let place = self.asked.get();
        self.asked.set(place + 1);
        self.out.borrow_mut().insert(place, output);
        let progress = Arc::<Progress>::default();
        lock_progress(&self.progress).push(Arc::clone(&progress));
        (place, progress)
    }

    /// What the deliveries still out are, one entry each.
    pub(crate) fn out(&self) -> Vec<Output> {
        self.out.borrow().values().copied().collect()
    }

    /// Reads, from any thread, the share done of every delivery asked since the last time all
    /// had landed, in thousandths.
    pub(crate) fn share_done(&self) -> impl Fn() -> u64 + Send + 'static {
        let progress = Arc::clone(&self.progress);
        move || {
            let progress = lock_progress(&progress);
            let total: u64 = progress.iter().map(|delivery| delivery.done()).sum();
            total.checked_div(progress.len() as u64).unwrap_or(WHOLE)
        }
    }

    /// Lands the delivery at `place` once every earlier one has landed, and every later one
    /// that was waiting on it.
    pub(crate) fn arrived(&self, place: u64, land: Box<dyn FnOnce()>) {
        self.waiting.borrow_mut().insert(place, land);
        loop {
            let next = self.landed.get();
            let Some(land) = self.waiting.borrow_mut().remove(&next) else {
                break;
            };
            self.landed.set(next + 1);
            self.out.borrow_mut().remove(&next);
            land();
        }
        if self.all_landed() {
            lock_progress(&self.progress).clear();
            let then = self.once_all_landed.borrow_mut().take();
            if let Some(then) = then {
                then();
            }
        }
    }

    /// Runs `then` now if every delivery asked for has landed, or else once the last of them
    /// lands.
    pub(crate) fn once_all_landed(&self, then: Box<dyn FnOnce()>) {
        if self.all_landed() {
            then();
        } else {
            *self.once_all_landed.borrow_mut() = Some(then);
        }
    }

    fn all_landed(&self) -> bool {
        self.landed.get() == self.asked.get()
    }
}

fn lock_progress(
    progress: &Mutex<Vec<Arc<Progress>>>,
) -> std::sync::MutexGuard<'_, Vec<Arc<Progress>>> {
    progress
        .lock()
        .expect("no thread panics reading the deliveries' progress")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliveries_land_in_the_order_they_were_asked_for_whatever_order_they_finish_in() {
        let delivery_order = DeliveryOrder::default();
        let landed = std::rc::Rc::new(RefCell::new(Vec::new()));
        let places: Vec<u64> = (0..3).map(|_| delivery_order.ask(Output::Copy).0).collect();
        for place in [places[2], places[0], places[1]] {
            let into = std::rc::Rc::clone(&landed);
            delivery_order.arrived(place, Box::new(move || into.borrow_mut().push(place)));
            if place == places[2] {
                assert!(
                    landed.borrow().is_empty(),
                    "the last one waits for the first two"
                );
            }
        }
        assert_eq!(*landed.borrow(), places);
    }

    #[test]
    fn what_waits_for_every_delivery_runs_only_once_the_last_one_lands() {
        let delivery_order = DeliveryOrder::default();
        let ran = std::rc::Rc::new(Cell::new(0));
        let counted = std::rc::Rc::clone(&ran);
        let places: Vec<u64> = (0..2).map(|_| delivery_order.ask(Output::Copy).0).collect();
        delivery_order.once_all_landed(Box::new(move || counted.set(counted.get() + 1)));
        delivery_order.arrived(places[1], Box::new(|| {}));
        assert_eq!(ran.get(), 0, "it ran with the first delivery still out");
        delivery_order.arrived(places[0], Box::new(|| {}));
        assert_eq!(ran.get(), 1, "it did not run once both had landed");
        let counted = std::rc::Rc::clone(&ran);
        delivery_order.once_all_landed(Box::new(move || counted.set(counted.get() + 1)));
        assert_eq!(ran.get(), 2, "with nothing out it did not run at once");
    }

    #[test]
    fn the_share_done_counts_steps_and_bytes_and_never_falls_as_a_delivery_lands() {
        let order = DeliveryOrder::default();
        let share_done = order.share_done();
        let (save_place, save) = order.ask(Output::Save);
        let (copy_place, _) = order.ask(Output::Copy);
        assert_eq!(share_done(), 0);
        for _ in 0..3 {
            save.stepped();
        }
        save.to_write.store(100, Ordering::Relaxed);
        save.written.store(50, Ordering::Relaxed);
        assert_eq!(
            share_done(),
            875 / 2,
            "the bytes written did not move the share"
        );
        save.stepped();
        order.arrived(save_place, Box::new(|| {}));
        assert_eq!(order.out(), [Output::Copy], "the landed save is still out");
        assert_eq!(share_done(), WHOLE / 2, "the share fell as the save landed");
        order.arrived(copy_place, Box::new(|| {}));
        assert_eq!(order.out(), [], "the landed copy is still out");
        assert_eq!(
            share_done(),
            WHOLE,
            "with nothing out the share is not whole"
        );
        let (_, _) = order.ask(Output::Copy);
        assert_eq!(
            share_done(),
            0,
            "a new Exit counted deliveries that had landed"
        );
    }
}
