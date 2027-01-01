//! What undo holds across every tab's history. A step keeps its values
//! on both sides, so files loaded into cells would take gigabytes.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};

use super::undo_op::{HeldStep, UndoOp};

pub(super) const UNDO_LIMIT: usize = 50;
const UNDO_BYTE_LIMIT: usize = 128_000_000;

static APP: LazyLock<Arc<UndoMemory>> = LazyLock::new(|| Arc::new(UndoMemory::new(UNDO_BYTE_LIMIT)));

#[derive(Debug)]
pub(super) struct UndoMemory {
    limit: usize,
    next_age: AtomicU64,
    histories: Mutex<Vec<Weak<Mutex<Steps>>>>,
}

#[derive(Debug, Default)]
pub(super) struct Steps {
    pub(super) undo: VecDeque<HeldStep>,
    pub(super) redo: VecDeque<HeldStep>,
}

impl Steps {
    fn bytes(&self) -> usize {
        self.undo.iter().chain(&self.redo).map(|step| step.bytes).sum()
    }

    // The step furthest from where the tab is now. The last one each way stays, so what the app shows as undoable is.
    fn furthest(&mut self) -> Option<&mut VecDeque<HeldStep>> {
        [&mut self.undo, &mut self.redo]
            .into_iter()
            .find(|steps| steps.len() > 1)
    }
}

impl UndoMemory {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            next_age: AtomicU64::new(0),
            histories: Mutex::default(),
        }
    }

    // Drops the oldest steps of all the histories until the rest fits.
    fn trim(&self) {
        let mut histories = lock(&self.histories);
        histories.retain(|history| history.strong_count() > 0);
        let live: Vec<_> = histories.iter().filter_map(Weak::upgrade).collect();
        let mut held: usize = live.iter().map(|history| lock(history).bytes()).sum();
        while held > self.limit {
            let oldest = live
                .iter()
                .filter_map(|history| {
                    let age = lock(history).furthest()?.front()?.age;
                    Some((age, history))
                })
                .min_by_key(|(age, _)| *age);
            let Some((_, history)) = oldest else {
                return;
            };
            let dropped = lock(history).furthest().and_then(VecDeque::pop_front);
            held = held.saturating_sub(dropped.map_or(0, |step| step.bytes));
        }
    }
}

/// One tab's steps back and forth, which count toward `UndoMemory`.
#[derive(Debug)]
pub(super) struct History {
    steps: Arc<Mutex<Steps>>,
    memory: Arc<UndoMemory>,
}

impl Default for History {
    fn default() -> Self {
        Self::sharing(Arc::new(UndoMemory::new(UNDO_BYTE_LIMIT)))
    }
}

impl History {
    pub(super) fn in_app() -> Self {
        Self::sharing(APP.clone())
    }

    pub(super) fn sharing(memory: Arc<UndoMemory>) -> Self {
        let steps = Arc::default();
        lock(&memory.histories).push(Arc::downgrade(&steps));
        Self { steps, memory }
    }

    pub(super) fn steps(&self) -> MutexGuard<'_, Steps> {
        lock(&self.steps)
    }

    pub(super) fn push(&self, op: UndoOp) {
        let age = self.memory.next_age.fetch_add(1, Ordering::Relaxed);
        {
            let mut steps = self.steps();
            steps.redo.clear();
            steps.undo.push_back(HeldStep::new(op, age));
            if steps.undo.len() > UNDO_LIMIT {
                steps.undo.pop_front();
            }
        }
        self.memory.trim();
    }

    pub(super) fn clear(&self) {
        *self.steps() = Steps::default();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
