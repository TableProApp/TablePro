use std::future::Future;
use std::sync::Arc;

use tablepro_core::debug::{
    DebugError, DebugFailure, DebugFrame, DebugLocation, DebugMechanism, DebugMember, DebugNotice, DebugServerSession,
    DebugSession, DebugStop, DebugStopOutcome, DebugValue, DebugVariable, DebugVariableKind, MechanismReason,
};
use tablepro_session::runtime::Tasks;

use super::debug_error::{EngineConnectBackFailure, EngineDebugError};
use super::debugger::{EngineDebugBreakpoint, EngineDebugCommand, EngineDebugUnit};
use crate::error::CoreError;
use crate::runtime::on_runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugMechanism {
    // A second session drives the first through the server.
    ServerSessions,
    // The server connects back to a port of this computer.
    ConnectBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugMechanismReason {
    Chosen,
    NoDebuggerHost,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugLocation {
    pub unit: EngineDebugUnit,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugStop {
    Paused { location: EngineDebugLocation },
    // The function's result first, then each output parameter whose value reads as text.
    Finished { values: Vec<EngineDebugResultValue> },
    Failed { failure: EngineDebugFailure },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugResultValue {
    pub name: String,
    pub type_name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugFailure {
    // The routine raised, and its changes are rolled back.
    RoutineFailed { server_message: String },
    Stopped,
    StillRunning { session: Option<EngineDebugServerSession> },
    ConnectionLost { server_message: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugStopOutcome {
    // The routine's call ended and its uncommitted work rolls back.
    Ended,
    // Nothing confirmed the end in time. The server's session may still run and hold locks.
    Unconfirmed { session: Option<EngineDebugServerSession> },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugServerSession {
    pub id: i64,
    pub serial: Option<i64>,
    pub instance: Option<i64>,
    // What a user with the right to do so can run to end it.
    pub end_statement: Option<String>,
}

// `level` 0 is the frame that runs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugFrame {
    pub level: u32,
    pub location: Option<EngineDebugLocation>,
    pub subprogram: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugVariableKind {
    Argument,
    Local,
    Package,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugVariable {
    pub name: String,
    pub kind: EngineDebugVariableKind,
    pub type_name: Option<String>,
    pub value: EngineDebugValue,
    pub is_constant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugValue {
    // None is SQL NULL.
    Text { text: Option<String> },
    Record { members: Vec<EngineDebugMember> },
    // None when the server does not say how many elements it holds.
    Collection { count: Option<u64> },
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugMember {
    pub name: String,
    pub value: Option<String>,
}

// What a person should read in the debugger's output.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugNotice {
    ConnectedBack {
        host: String,
        port: u16,
    },
    FellBack {
        failure: EngineConnectBackFailure,
        host: String,
        port: Option<u16>,
    },
    UsingServerSessions {
        reason: EngineDebugMechanismReason,
    },
    BreakpointHasNoCode {
        unit: EngineDebugUnit,
        line: u32,
    },
    BreakpointMoved {
        unit: EngineDebugUnit,
        from: u32,
        to: u32,
    },
    ServerOutput {
        text: String,
    },
}

// One routine held under the server's debugger. No two calls overlap, except `stop` and `next_notice`. A call that `stop`
// overlaps ends at once: a step comes back finished or failed, never paused, and a read fails with `Ended`.
#[derive(uniffi::Object)]
pub struct EngineDebugSession {
    session: Arc<dyn DebugSession>,
    tasks: Tasks,
}

impl EngineDebugSession {
    pub(super) fn new(session: Arc<dyn DebugSession>, tasks: Tasks) -> Self {
        Self { session, tasks }
    }

    async fn call<T, Running>(&self, work: impl FnOnce(Arc<dyn DebugSession>) -> Running) -> Result<T, EngineDebugError>
    where
        T: Send + 'static,
        Running: Future<Output = Result<T, DebugError>> + Send + 'static,
    {
        let running = work(self.session.clone());
        on_runtime(&self.tasks, async move { Ok(running.await) })
            .await?
            .map_err(EngineDebugError::from)
    }
}

#[uniffi::export]
impl EngineDebugSession {
    pub fn mechanism(&self) -> EngineDebugMechanism {
        match self.session.mechanism() {
            DebugMechanism::ServerSessions => EngineDebugMechanism::ServerSessions,
            DebugMechanism::ConnectBack => EngineDebugMechanism::ConnectBack,
        }
    }

    pub fn commands(&self) -> Vec<EngineDebugCommand> {
        self.session
            .supported_commands()
            .iter()
            .copied()
            .map(Into::into)
            .collect()
    }

    // The next line for the debugger's output, once there is one. None once the session has ended and all are read.
    pub async fn next_notice(&self) -> Option<EngineDebugNotice> {
        let session = self.session.clone();
        let read = on_runtime(&self.tasks, async move { Ok(session.next_notice().await) }).await;
        read.unwrap_or_else(|error: CoreError| {
            tracing::warn!(%error, "the debugger's output ended early");
            None
        })
        .map(Into::into)
    }

    // Runs to the routine's first line. Called once, before any other step.
    pub async fn first_stop(&self) -> Result<EngineDebugStop, EngineDebugError> {
        self.call(|session| async move { Ok(session.first_stop().await?.into()) })
            .await
    }

    pub async fn perform(&self, command: EngineDebugCommand) -> Result<EngineDebugStop, EngineDebugError> {
        self.call(move |session| async move { Ok(session.perform(command.into()).await?.into()) })
            .await
    }

    pub async fn source(&self, unit_identity: String) -> Result<String, EngineDebugError> {
        self.call(|session| async move { session.source(&unit_identity).await })
            .await
    }

    // The frame that runs comes first.
    pub async fn stack(&self) -> Result<Vec<EngineDebugFrame>, EngineDebugError> {
        self.call(|session| async move { Ok(session.stack().await?.into_iter().map(Into::into).collect()) })
            .await
    }

    pub async fn variables(&self, frame_level: u32) -> Result<Vec<EngineDebugVariable>, EngineDebugError> {
        self.call(move |session| async move {
            let variables = session.variables(frame_level).await?;
            Ok(variables.into_iter().map(Into::into).collect())
        })
        .await
    }

    // Where the server placed it, which may be a later line. None when the unit has no code from that line on.
    pub async fn set_breakpoint(
        &self,
        breakpoint: EngineDebugBreakpoint,
    ) -> Result<Option<EngineDebugBreakpoint>, EngineDebugError> {
        self.call(|session| async move { Ok(session.set_breakpoint(&breakpoint.into()).await?.map(Into::into)) })
            .await
    }

    pub async fn remove_breakpoint(&self, breakpoint: EngineDebugBreakpoint) -> Result<(), EngineDebugError> {
        self.call(|session| async move { session.remove_breakpoint(&breakpoint.into()).await })
            .await
    }

    // Ends the routine whatever it is doing, rolls its open transaction back and closes both connections. Answers within
    // 3 seconds.
    pub async fn stop(&self) -> EngineDebugStopOutcome {
        let session = self.session.clone();
        match on_runtime(&self.tasks, async move { Ok(session.stop().await) }).await {
            Ok(outcome) => outcome.into(),
            Err(error) => {
                tracing::warn!(%error, "the debugger's stop was interrupted");
                EngineDebugStopOutcome::Unconfirmed { session: None }
            }
        }
    }
}

// An app lets go of it on a thread with no runtime, and a read of its notices may still hold the core's session.
impl Drop for EngineDebugSession {
    fn drop(&mut self) {
        let session = self.session.clone();
        drop(self.tasks.spawn_task(async move { session.stop().await }));
    }
}

impl std::fmt::Debug for EngineDebugSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineDebugSession")
            .field("mechanism", &self.session.mechanism())
            .finish_non_exhaustive()
    }
}

impl From<DebugLocation> for EngineDebugLocation {
    fn from(location: DebugLocation) -> Self {
        Self {
            unit: location.unit.into(),
            line: location.line,
        }
    }
}

impl From<DebugStop> for EngineDebugStop {
    fn from(stop: DebugStop) -> Self {
        match stop {
            DebugStop::Paused(location) => Self::Paused {
                location: location.into(),
            },
            DebugStop::Finished(values) => Self::Finished {
                values: values
                    .into_iter()
                    .map(|value| EngineDebugResultValue {
                        name: value.name,
                        type_name: value.type_name,
                        value: value.value,
                    })
                    .collect(),
            },
            DebugStop::Failed(failure) => Self::Failed {
                failure: failure.into(),
            },
        }
    }
}

impl From<DebugFailure> for EngineDebugFailure {
    fn from(failure: DebugFailure) -> Self {
        match failure {
            DebugFailure::RoutineFailed { message } => Self::RoutineFailed {
                server_message: message,
            },
            DebugFailure::Stopped => Self::Stopped,
            DebugFailure::StillRunning { session } => Self::StillRunning {
                session: session.map(Into::into),
            },
            DebugFailure::ConnectionLost { message } => Self::ConnectionLost {
                server_message: message,
            },
        }
    }
}

impl From<DebugStopOutcome> for EngineDebugStopOutcome {
    fn from(outcome: DebugStopOutcome) -> Self {
        match outcome {
            DebugStopOutcome::Ended => Self::Ended,
            DebugStopOutcome::Unconfirmed { session } => Self::Unconfirmed {
                session: session.map(Into::into),
            },
        }
    }
}

impl From<DebugServerSession> for EngineDebugServerSession {
    fn from(session: DebugServerSession) -> Self {
        Self {
            id: session.id,
            serial: session.serial,
            instance: session.instance,
            end_statement: session.end_statement,
        }
    }
}

impl From<DebugFrame> for EngineDebugFrame {
    fn from(frame: DebugFrame) -> Self {
        Self {
            level: frame.level,
            location: frame.location.map(Into::into),
            subprogram: frame.subprogram,
        }
    }
}

impl From<DebugVariable> for EngineDebugVariable {
    fn from(variable: DebugVariable) -> Self {
        Self {
            name: variable.name,
            kind: match variable.kind {
                DebugVariableKind::Argument => EngineDebugVariableKind::Argument,
                DebugVariableKind::Local => EngineDebugVariableKind::Local,
                DebugVariableKind::Package => EngineDebugVariableKind::Package,
            },
            type_name: variable.type_name,
            value: variable.value.into(),
            is_constant: variable.is_constant,
        }
    }
}

impl From<DebugValue> for EngineDebugValue {
    fn from(value: DebugValue) -> Self {
        match value {
            DebugValue::Text(text) => Self::Text { text },
            DebugValue::Record(members) => Self::Record {
                members: members
                    .into_iter()
                    .map(|DebugMember { name, value }| EngineDebugMember { name, value })
                    .collect(),
            },
            DebugValue::Collection(count) => Self::Collection { count },
            DebugValue::Unreadable => Self::Unreadable,
        }
    }
}

impl From<DebugNotice> for EngineDebugNotice {
    fn from(notice: DebugNotice) -> Self {
        match notice {
            DebugNotice::ConnectedBack { host, port } => Self::ConnectedBack { host, port },
            DebugNotice::FellBack { failure, host, port } => Self::FellBack {
                failure: failure.into(),
                host,
                port,
            },
            DebugNotice::UsingServerSessions { reason } => Self::UsingServerSessions {
                reason: match reason {
                    MechanismReason::Chosen => EngineDebugMechanismReason::Chosen,
                    MechanismReason::NoDebuggerHost => EngineDebugMechanismReason::NoDebuggerHost,
                },
            },
            DebugNotice::BreakpointHasNoCode { unit, line } => Self::BreakpointHasNoCode {
                unit: unit.into(),
                line,
            },
            DebugNotice::BreakpointMoved { unit, from, to } => Self::BreakpointMoved {
                unit: unit.into(),
                from,
                to,
            },
            DebugNotice::ServerOutput { text } => Self::ServerOutput { text },
        }
    }
}
