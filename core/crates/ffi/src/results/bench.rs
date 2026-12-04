// The store and a run's sink as `benches/result_store.rs` drives them from outside the crate.

use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::{ByteLimit, ResultBatch, ResultEvent, ResultSink, SinkFlow};

use super::ResultStore;
use crate::run::{RunListener, RunSink, RunState};

pub struct StoreBench(ResultStore);

impl StoreBench {
    pub fn new(columns: Arc<[ResultColumn]>) -> Self {
        Self(ResultStore::new(columns))
    }

    pub fn append(&self, batch: ResultBatch) -> u64 {
        self.0.append(batch)
    }

    pub fn held_bytes(&self) -> u64 {
        self.0.held_bytes()
    }
}

pub struct SinkBench(RunSink);

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

impl Default for SinkBench {
    fn default() -> Self {
        Self(RunSink::new(
            Arc::new(RunState::new(Box::new(Quiet))),
            ByteLimit::EDITOR_DEFAULT,
        ))
    }
}

impl SinkBench {
    // The sink never waits, so the future is ready at its first poll.
    pub fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        futures::executor::block_on(self.0.accept(event))
    }
}
