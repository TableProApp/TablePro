use std::path::PathBuf;

// One file, table or connection of an export, import, backup or restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferItem<E> {
    pub name: String,
    pub state: TransferItemState<E>,
    // Where the item was written or read, once known.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferItemState<E> {
    Waiting,
    // `total` is None where the size is not known ahead, as for a query's rows.
    Running { done: u64, total: Option<u64> },
    Succeeded { bytes: Option<u64> },
    Failed(E),
    // Left out on purpose, such as an empty table the person chose not to write.
    Skipped,
    Cancelled,
}

impl<E> TransferItemState<E> {
    pub fn is_finished(&self) -> bool {
        !matches!(self, Self::Waiting | Self::Running { .. })
    }
}

// The whole transfer, for its title and its one sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransferOverall {
    Waiting,
    Running,
    Succeeded,
    // Some items landed and some failed: the result names each failure, and what landed stays.
    PartlySucceeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TransferCounts {
    pub waiting: u64,
    pub running: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub skipped: u64,
    pub cancelled: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferOutcome<E> {
    pub items: Vec<TransferItem<E>>,
}

impl<E> TransferOutcome<E> {
    pub fn counts(&self) -> TransferCounts {
        let mut counts = TransferCounts::default();
        for item in &self.items {
            let count = match item.state {
                TransferItemState::Waiting => &mut counts.waiting,
                TransferItemState::Running { .. } => &mut counts.running,
                TransferItemState::Succeeded { .. } => &mut counts.succeeded,
                TransferItemState::Failed(_) => &mut counts.failed,
                TransferItemState::Skipped => &mut counts.skipped,
                TransferItemState::Cancelled => &mut counts.cancelled,
            };
            *count = count.saturating_add(1);
        }
        counts
    }

    // A failure decides over a cancel: what failed has to be named even when the person stopped the rest.
    pub fn overall(&self) -> TransferOverall {
        let counts = self.counts();
        let finished = self.items.iter().filter(|item| item.state.is_finished()).count();
        if counts.running > 0 || (counts.waiting > 0 && finished > 0) {
            return TransferOverall::Running;
        }
        if counts.waiting > 0 {
            return TransferOverall::Waiting;
        }
        match (counts.failed, counts.succeeded, counts.cancelled) {
            (0, _, 0) => TransferOverall::Succeeded,
            (0, _, _) => TransferOverall::Cancelled,
            (_, 0, _) => TransferOverall::Failed,
            _ => TransferOverall::PartlySucceeded,
        }
    }

    // Done and total in each item's own unit, summed only where every running or waiting item knows its total.
    pub fn progress(&self) -> Option<(u64, u64)> {
        let mut done = 0u64;
        let mut total = 0u64;
        for item in &self.items {
            match &item.state {
                TransferItemState::Running {
                    done: item_done,
                    total: Some(item_total),
                } => {
                    done = done.saturating_add(*item_done);
                    total = total.saturating_add(*item_total);
                }
                TransferItemState::Running { total: None, .. } | TransferItemState::Waiting => return None,
                TransferItemState::Succeeded { .. }
                | TransferItemState::Failed(_)
                | TransferItemState::Skipped
                | TransferItemState::Cancelled => {}
            }
        }
        (total > 0).then_some((done, total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(states: Vec<TransferItemState<&'static str>>) -> TransferOutcome<&'static str> {
        TransferOutcome {
            items: states
                .into_iter()
                .enumerate()
                .map(|(index, state)| TransferItem {
                    name: format!("item {index}"),
                    state,
                    path: None,
                })
                .collect(),
        }
    }

    fn landed() -> TransferItemState<&'static str> {
        TransferItemState::Succeeded { bytes: Some(10) }
    }

    #[test]
    fn nothing_started_waits_and_anything_started_runs() {
        assert_eq!(
            outcome(vec![TransferItemState::Waiting]).overall(),
            TransferOverall::Waiting
        );
        assert_eq!(
            outcome(vec![landed(), TransferItemState::Waiting]).overall(),
            TransferOverall::Running
        );
        assert_eq!(
            outcome(vec![TransferItemState::Running { done: 1, total: None }]).overall(),
            TransferOverall::Running
        );
    }

    #[test]
    fn a_finished_transfer_reads_from_its_items() {
        assert_eq!(
            outcome(vec![landed(), TransferItemState::Skipped]).overall(),
            TransferOverall::Succeeded
        );
        assert_eq!(
            outcome(vec![landed(), TransferItemState::Failed("driver.file_io")]).overall(),
            TransferOverall::PartlySucceeded
        );
        assert_eq!(
            outcome(vec![
                TransferItemState::Failed("driver.file_io"),
                TransferItemState::Cancelled
            ])
            .overall(),
            TransferOverall::Failed
        );
        assert_eq!(
            outcome(vec![landed(), TransferItemState::Cancelled]).overall(),
            TransferOverall::Cancelled
        );
        assert_eq!(outcome(Vec::new()).overall(), TransferOverall::Succeeded);
    }

    #[test]
    fn counts_name_every_state() {
        let counts = outcome(vec![
            landed(),
            landed(),
            TransferItemState::Failed("driver.file_io"),
            TransferItemState::Skipped,
            TransferItemState::Cancelled,
            TransferItemState::Waiting,
            TransferItemState::Running { done: 0, total: None },
        ])
        .counts();

        assert_eq!(
            counts,
            TransferCounts {
                waiting: 1,
                running: 1,
                succeeded: 2,
                failed: 1,
                skipped: 1,
                cancelled: 1,
            }
        );
    }

    #[test]
    fn progress_needs_every_open_item_to_know_its_total() {
        let known = outcome(vec![
            landed(),
            TransferItemState::Running {
                done: 5,
                total: Some(10),
            },
            TransferItemState::Running {
                done: 1,
                total: Some(30),
            },
        ]);
        assert_eq!(known.progress(), Some((6, 40)));

        let unknown = outcome(vec![
            TransferItemState::Running {
                done: 5,
                total: Some(10),
            },
            TransferItemState::Running { done: 1, total: None },
        ]);
        assert_eq!(unknown.progress(), None);
        assert_eq!(outcome(vec![landed()]).progress(), None);
    }
}
