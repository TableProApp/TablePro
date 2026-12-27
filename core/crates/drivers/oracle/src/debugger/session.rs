use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::debug::{
    DebugBreakpoint, DebugCommand, DebugError, DebugFrame, DebugMechanism, DebugNotice, DebugSession, DebugStop,
    DebugStopOutcome, DebugVariable,
};

use super::engine::Engine;
use super::unit::Unit;

pub(super) struct RoutineSession {
    engine: Arc<dyn Engine>,
}

impl RoutineSession {
    pub(super) fn new(engine: Arc<dyn Engine>) -> Self {
        Self { engine }
    }

    // A person who gave up on a step gave up on the routine: nothing would read where it stops.
    async fn step(&self, step: impl Future<Output = Result<DebugStop, DebugError>>) -> Result<DebugStop, DebugError> {
        let abandoned = StopWhenDropped(Some(self.engine.clone()));
        let stop = step.await;
        abandoned.disarm();
        stop
    }
}

struct StopWhenDropped(Option<Arc<dyn Engine>>);

impl StopWhenDropped {
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for StopWhenDropped {
    fn drop(&mut self) {
        let Some(engine) = self.0.take().filter(|engine| !engine.has_ended()) else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { engine.stop().await });
        }
    }
}

impl Drop for RoutineSession {
    fn drop(&mut self) {
        drop(StopWhenDropped(Some(self.engine.clone())));
    }
}

fn unit(identity: &str) -> Result<Unit, DebugError> {
    Unit::from_identity(identity).ok_or_else(|| DebugError::UnitUnreadable {
        name: identity.to_owned(),
    })
}

#[async_trait]
impl DebugSession for RoutineSession {
    fn mechanism(&self) -> DebugMechanism {
        self.engine.mechanism()
    }

    fn supported_commands(&self) -> &'static [DebugCommand] {
        self.engine.supported_commands()
    }

    async fn next_notice(&self) -> Option<DebugNotice> {
        self.engine.notices().next().await
    }

    async fn first_stop(&self) -> Result<DebugStop, DebugError> {
        self.step(self.engine.first_stop()).await
    }

    async fn perform(&self, command: DebugCommand) -> Result<DebugStop, DebugError> {
        self.step(self.engine.perform(command)).await
    }

    async fn source(&self, unit_identity: &str) -> Result<String, DebugError> {
        self.engine.source(&unit(unit_identity)?).await
    }

    async fn stack(&self) -> Result<Vec<DebugFrame>, DebugError> {
        self.engine.stack().await
    }

    async fn variables(&self, frame_level: u32) -> Result<Vec<DebugVariable>, DebugError> {
        self.engine.variables(frame_level).await
    }

    async fn set_breakpoint(&self, breakpoint: &DebugBreakpoint) -> Result<Option<DebugBreakpoint>, DebugError> {
        let landed = self
            .engine
            .set_breakpoint(&unit(&breakpoint.unit_identity)?, breakpoint.line)
            .await?;
        Ok(landed.map(|line| DebugBreakpoint {
            unit_identity: breakpoint.unit_identity.clone(),
            line,
        }))
    }

    async fn remove_breakpoint(&self, breakpoint: &DebugBreakpoint) -> Result<(), DebugError> {
        self.engine
            .remove_breakpoint(&unit(&breakpoint.unit_identity)?, breakpoint.line)
            .await
    }

    // On a task of its own, so that a caller that went away does not leave the routine half stopped.
    async fn stop(&self) -> DebugStopOutcome {
        let engine = self.engine.clone();
        let stopping = tokio::spawn(async move { engine.stop().await });
        stopping
            .await
            .unwrap_or(DebugStopOutcome::Unconfirmed { session: None })
    }
}
