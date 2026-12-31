use std::collections::VecDeque;

use crate::change::Change;
use crate::limits::{MAX_UNDO_STEPS, MAX_UNDO_UNITS, MAX_UNDO_WORK};
use crate::shape::{First, Shape};

// The person's own steps, inverted. The newest undo step and the newest redo step each fit the text as it is. Every
// older one fits the text after the one above it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Steps {
    undo: VecDeque<Change>,
    redo: VecDeque<Change>,
    open: bool,
}

impl Steps {
    pub fn record(&mut self, inverse: Change, joined: bool) {
        self.redo.clear();
        match self.undo.back_mut() {
            Some(last) if joined && self.open => *last = inverse.then(last),
            _ => self.undo.push_back(inverse),
        }
        self.open = true;
        self.trim();
    }

    pub fn pass(&mut self, change: &Shape) {
        for steps in [&mut self.undo, &mut self.redo] {
            let mut change = change.clone();
            let mut left = MAX_UNDO_WORK;
            let mut too_old = 0;
            for (index, step) in steps.iter_mut().enumerate().rev() {
                if change.is_empty() {
                    break;
                }
                let work = change.ops().len() + step.shape.ops().len();
                if work > left {
                    too_old = index + 1;
                    break;
                }
                left -= work;
                let (own, other) = Shape::rebase(&step.shape, &change, First::Left);
                step.shape = own;
                change = other;
            }
            steps.drain(..too_old);
        }
        // Someone deleted all of the newest step, so the next key press starts a new one.
        self.open &= self.undo.back().is_some_and(|step| !step.is_empty());
        self.undo.retain(|step| !step.is_empty());
        self.redo.retain(|step| !step.is_empty());
    }

    pub fn take_undo(&mut self) -> Option<Change> {
        self.open = false;
        self.undo.pop_back()
    }

    pub fn take_redo(&mut self) -> Option<Change> {
        self.open = false;
        self.redo.pop_back()
    }

    pub fn put_undo(&mut self, inverse: Change) {
        self.undo.push_back(inverse);
    }

    pub fn put_redo(&mut self, inverse: Change) {
        self.redo.push_back(inverse);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn trim(&mut self) {
        let mut units: usize = self.undo.iter().map(|step| step.inserted.len()).sum();
        while self.undo.len() > MAX_UNDO_STEPS || units > MAX_UNDO_UNITS {
            match self.undo.pop_front() {
                Some(step) => units -= step.inserted.len(),
                None => break,
            }
        }
    }
}
