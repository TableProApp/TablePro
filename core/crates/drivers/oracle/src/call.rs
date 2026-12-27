use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use deadpool::managed::{Object, Timeouts};
use tablepro_core::{CallResource, DriverError, ResultSink, SinkFlow, StopRequest};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::endpoint::OracleEndpoint;
use crate::errors::map_pool_error;
use crate::link::OracleLink;
use crate::pool::{LinkManager, OraclePool};
use crate::session::{Events, Handed, Session, Streamed};
use crate::stop::{OracleStop, StopGate, unsent};

enum Held {
    Nothing,
    Pooled(Object<LinkManager>),
    Own(OracleLink),
}

// The connection one call runs on.
pub(crate) struct OracleCall {
    held: Held,
    abandon: Arc<AtomicBool>,
}

impl OracleCall {
    pub(crate) fn new() -> Self {
        Self {
            held: Held::Nothing,
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) async fn acquire(
        &mut self,
        pool: &OraclePool,
        timeouts: &Timeouts,
        request: &StopRequest,
    ) -> Result<(), DriverError> {
        self.held = Held::Pooled(tokio::select! {
            biased;
            () = request.requested() => return Err(unsent(request)),
            object = pool.timeout_get(timeouts) => object.map_err(map_pool_error)?,
        });
        Ok(())
    }

    // For a read that runs long, which would keep a pool slot from everything else.
    pub(crate) async fn open(&mut self, endpoint: &OracleEndpoint, request: &StopRequest) -> Result<(), DriverError> {
        let never = CancellationToken::new();
        self.held = Held::Own(tokio::select! {
            biased;
            () = request.requested() => return Err(unsent(request)),
            link = endpoint.open_workspace(&never) => link?,
        });
        Ok(())
    }

    fn link(&self) -> Result<&OracleLink, DriverError> {
        match &self.held {
            Held::Pooled(object) => Ok(object),
            Held::Own(link) => Ok(link),
            Held::Nothing => Err(DriverError::Protocol("the call holds no connection".to_owned())),
        }
    }

    fn arm(&self, stop: &OracleStop) -> Result<Arc<StopGate>, DriverError> {
        let gate = Arc::new(self.link()?.gate()?);
        stop.arm(gate.clone());
        Ok(gate)
    }

    pub(crate) async fn read<T, W>(
        &mut self,
        stop: &OracleStop,
        request: &StopRequest,
        work: W,
    ) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let gate = self.arm(stop)?;
        // A stop that came before the gate was there reached nothing.
        if request.is_requested() {
            return Err(unsent(request));
        }
        self.run_behind(gate, work).await
    }

    // The work asks for a stop itself, before each of its steps.
    pub(crate) async fn write<T, W>(&mut self, stop: &OracleStop, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let gate = self.arm(stop)?;
        self.run_behind(gate, work).await
    }

    async fn run_behind<T, W>(&mut self, gate: Arc<StopGate>, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let outcome = self.link()?.work(gate.clone(), work).await;
        if gate.is_unanswered() {
            self.release();
        }
        outcome
    }

    // Runs work that sends rows, and hands them to the sink at the sink's pace.
    pub(crate) async fn stream<W>(
        &mut self,
        stop: &OracleStop,
        request: &StopRequest,
        sink: &mut dyn ResultSink,
        work: W,
    ) -> Result<u64, DriverError>
    where
        W: FnOnce(&Session<'_>, &Events) -> Result<Streamed, DriverError> + Send + 'static,
    {
        let gate = self.arm(stop)?;
        if request.is_requested() {
            return Err(unsent(request));
        }
        let (sender, receiver) = mpsc::channel(1);
        let running = self.run_behind(gate.clone(), move |session| work(session, &Events::new(sender)));
        let (outcome, gone) = tokio::join!(running, forward(receiver, sink, &gate));
        // The sink may have gone after the read ended, and its break then waits for the next one.
        if gate.is_unanswered() {
            self.release();
        }
        match outcome? {
            Streamed::Finished { rows } if !gone => Ok(rows),
            Streamed::Finished { .. } | Streamed::ConsumerGone { .. } => Err(DriverError::Cancelled),
        }
    }

    fn release(&mut self) {
        if let Held::Pooled(object) = std::mem::replace(&mut self.held, Held::Nothing) {
            drop(Object::take(object));
        }
    }
}

// True when the sink went away, which stops the read on the server too.
pub(crate) async fn forward(mut events: mpsc::Receiver<Handed>, sink: &mut dyn ResultSink, gate: &StopGate) -> bool {
    while let Some((event, taken)) = events.recv().await {
        if sink.accept(event).await == SinkFlow::ConsumerGone {
            drop((events, taken));
            gate.stop();
            return true;
        }
        // The reader has gone when its run was given up.
        let _ = taken.send(());
    }
    false
}

impl CallResource for OracleCall {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    fn discard(mut self) {
        self.release();
    }
}

impl Drop for OracleCall {
    fn drop(&mut self) {
        if self.abandon.load(Ordering::SeqCst) {
            self.release();
        }
    }
}
