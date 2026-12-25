//! Server process listing and termination shared by the FFI and the Linux app.
//!
//! Listing runs as a pooled metadata read so a refresh timer opens no extra connection. Actions run on an editor
//! session of their own in autocommit, because `KILL` cannot run inside a transaction, and re-read the list on that
//! connection first so a reused id or a subsequent statement is left untouched (core ADR 0137).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessList, ProcessUnsupported, ServerProcess};
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{
    DriverError, EditorSession, EditorSessionOptions, QueryResult, QueryResultSink, ResultEvent, ResultSink, RowLimit,
    RunEnd, RunOptions, SafeModeLevel, SinkFlow, UserSql, WriteGate,
};
use thiserror::Error;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{DefaultDeadlines, OperationError, OperationKind, Session};

/// Whether an action on a server process may run right away, must ask first, or is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessGate {
    Allow,
    Confirm,
    Refuse,
}

/// Why listing server processes or running an action on one did not produce a result.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ProcessError {
    #[error("the session has no connection")]
    NotConnected,
    #[error("this engine has no process list")]
    NoProcessList,
    #[error(transparent)]
    Unsupported(#[from] ProcessUnsupported),
    #[error("the connection's Safe Mode changed after the action was planned")]
    SafeModeChanged,
    #[error("the process list carried no session id")]
    Unreadable,
    #[error("the connection is read-only")]
    ReadOnly,
    #[error("this action asks first and it was not answered")]
    NotConfirmed,
    #[error("this action already ran")]
    AlreadyRun,
    #[error("the connection would run another statement than the one planned")]
    NotAsPlanned,
    #[error("the statement ran past its deadline")]
    TimedOut,
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Operation(#[from] OperationError),
    #[error(transparent)]
    Driver(#[from] DriverError),
}

impl ProcessError {
    /// A stable identifier for this failure kind, matching the FFI contract.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConnected => "ffi.not_connected",
            Self::NoProcessList | Self::Unsupported(_) => "admin.unsupported",
            Self::SafeModeChanged => "admin.safe_mode_changed",
            Self::Unreadable => "admin.unreadable",
            Self::ReadOnly => "edit.read_only_connection",
            Self::NotConfirmed => "admin.not_confirmed",
            Self::AlreadyRun => "admin.already_run",
            Self::NotAsPlanned => "admin.not_as_planned",
            Self::TimedOut => "driver.timeout",
            Self::Cancelled => "cancelled",
            Self::Operation(error) => error.code(),
            Self::Driver(error) => error.code(),
        }
    }
}

/// `Changed` means the session ended or moved to another statement since it was listed, so the action did nothing.
/// `Unknown` means the statement never answered, and only a new list tells what became of the session.
#[derive(Debug, Clone, PartialEq)]
pub enum ProcessOutcome {
    Done,
    Changed,
    Failed(ProcessError),
    Unknown(ProcessError),
}

/// Ending a session cannot be undone and rolls back any open transaction, so it confirms even at `Silent`.
pub fn process_gate(level: SafeModeLevel, read_only: bool, action: ProcessAction) -> ProcessGate {
    if read_only {
        return ProcessGate::Refuse;
    }
    match level.gate(StatementAccess::Write) {
        WriteGate::Run if action == ProcessAction::Terminate => ProcessGate::Confirm,
        WriteGate::Run => ProcessGate::Allow,
        WriteGate::Confirm => ProcessGate::Confirm,
        WriteGate::Refuse => ProcessGate::Refuse,
    }
}

fn gate_of(session: &Session, action: ProcessAction) -> ProcessGate {
    process_gate(session.safe_mode(), session.read_only(), action)
}

/// The actions the session's current engine offers, empty when it has no process list.
pub fn server_process_actions(session: &Session) -> &'static [ProcessAction] {
    session
        .current_dialect()
        .and_then(|dialect| dialect.activity().map(|activity| activity.process_actions()))
        .unwrap_or(&[])
}

/// Read the server's sessions through the pool, longest in their state first.
pub async fn server_processes(session: &Session, cancel: &CancellationToken) -> Result<ProcessList, ProcessError> {
    let dialect = session.current_dialect().ok_or(ProcessError::NotConnected)?;
    let activity = dialect.activity().ok_or(ProcessError::NoProcessList)?;
    let mut builder = StatementBuilder::new();
    builder.push_sql(&activity.processes_sql());
    let statement = builder.finish();
    let result = session
        .run_cancellable(OperationKind::Metadata, cancel, |lease, options| {
            let statement = statement.clone();
            async move { Ok(lease.query_bound(&statement, RowLimit::LARGEST, options).await?) }
        })
        .await?;
    listed(activity, &result)
}

/// A planned action on one listed session. It runs at most once, under the Safe Mode gate captured at plan time.
pub struct ProcessActionPlan {
    session: Arc<Session>,
    action: ProcessAction,
    process: ServerProcess,
    statement: String,
    gate: ProcessGate,
    started: AtomicBool,
}

impl ProcessActionPlan {
    pub fn action(&self) -> ProcessAction {
        self.action
    }

    pub fn process(&self) -> &ServerProcess {
        &self.process
    }

    pub fn statement(&self) -> &str {
        &self.statement
    }

    pub fn gate(&self) -> ProcessGate {
        self.gate
    }

    /// Check the gate, confirmation, Safe Mode stability and single-use guard, then return an owned step ready to run.
    pub fn prepare(&self, confirmed: bool) -> Result<ProcessActionStep, ProcessError> {
        match self.gate {
            ProcessGate::Refuse => return Err(ProcessError::ReadOnly),
            ProcessGate::Confirm if !confirmed => return Err(ProcessError::NotConfirmed),
            ProcessGate::Allow | ProcessGate::Confirm => {}
        }
        if gate_of(&self.session, self.action) != self.gate {
            return Err(ProcessError::SafeModeChanged);
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(ProcessError::AlreadyRun);
        }
        Ok(ProcessActionStep {
            session: self.session.clone(),
            action: self.action,
            process: self.process.clone(),
            statement: self.statement.clone(),
            gate: self.gate,
        })
    }
}

/// An authorized single-use action step that opens an autocommit editor session, rechecks identity, and runs.
pub struct ProcessActionStep {
    session: Arc<Session>,
    action: ProcessAction,
    process: ServerProcess,
    statement: String,
    gate: ProcessGate,
}

impl ProcessActionStep {
    pub async fn run(self, cancel: &CancellationToken) -> Result<ProcessOutcome, ProcessError> {
        let editor = self
            .session
            .open_editor_session(EditorSessionOptions::default(), cancel)
            .await?;
        let outcome = self.run_on(&*editor, cancel).await;
        editor.close().await;
        outcome
    }

    async fn run_on(
        &self,
        editor: &dyn EditorSession,
        cancel: &CancellationToken,
    ) -> Result<ProcessOutcome, ProcessError> {
        // A connection replaced since the plan can word the action differently than the user reviewed.
        let dialect = self.session.current_dialect().ok_or(ProcessError::NotConnected)?;
        let activity = dialect.activity().ok_or(ProcessError::NoProcessList)?;
        let replanned = activity.process_action_sql(self.action, &self.process)?;
        if replanned != self.statement {
            return Err(ProcessError::NotAsPlanned);
        }
        // Confirmation can stay open for minutes, and a server can hand a freed id to a newer session.
        let (ran, result) = answer(editor, activity.processes_sql(), cancel).await;
        match ran? {
            RunEnd::Completed => {}
            RunEnd::Failed(error) => return Err(ProcessError::Driver(error)),
            RunEnd::Cancelled => return Err(ProcessError::Cancelled),
            RunEnd::TimedOut { .. } => return Err(ProcessError::TimedOut),
        }
        let now = listed(activity, &result)?.processes;
        if !now.iter().any(|process| process.is_still(&self.process, self.action)) {
            return Ok(ProcessOutcome::Changed);
        }
        if gate_of(&self.session, self.action) != self.gate {
            return Err(ProcessError::SafeModeChanged);
        }
        if cancel.is_cancelled() {
            return Err(ProcessError::Cancelled);
        }
        let (ran, result) = answer(editor, self.statement.clone(), cancel).await;
        Ok(match ran {
            Ok(RunEnd::Completed) if activity.process_action_reached(result.cell(0, 0)) => ProcessOutcome::Done,
            Ok(RunEnd::Completed) => ProcessOutcome::Changed,
            Ok(RunEnd::Failed(error)) if activity.process_action_missed(&error) => ProcessOutcome::Changed,
            Ok(RunEnd::Failed(error)) => ProcessOutcome::Failed(ProcessError::Driver(error)),
            Ok(RunEnd::Cancelled) => ProcessOutcome::Unknown(ProcessError::Cancelled),
            Ok(RunEnd::TimedOut { .. }) => ProcessOutcome::Unknown(ProcessError::TimedOut),
            Err(error) => ProcessOutcome::Unknown(error),
        })
    }
}

/// Plan `action` on `process`, capturing its SQL and Safe Mode gate.
pub fn plan_process_action(
    session: Arc<Session>,
    action: ProcessAction,
    process: ServerProcess,
) -> Result<ProcessActionPlan, ProcessError> {
    let dialect = session.current_dialect().ok_or(ProcessError::NotConnected)?;
    let activity = dialect.activity().ok_or(ProcessError::NoProcessList)?;
    let statement = activity.process_action_sql(action, &process)?;
    let gate = gate_of(&session, action);
    Ok(ProcessActionPlan {
        session,
        action,
        process,
        statement,
        gate,
        started: AtomicBool::new(false),
    })
}

/// Run a planned action once, verifying its gate, confirmation and target identity before sending.
pub async fn run_process_action(
    plan: &ProcessActionPlan,
    confirmed: bool,
    cancel: &CancellationToken,
) -> Result<ProcessOutcome, ProcessError> {
    plan.prepare(confirmed)?.run(cancel).await
}

fn listed(activity: &dyn ActivityDialect, result: &QueryResult) -> Result<ProcessList, ProcessError> {
    ProcessList::read(activity, result).ok_or(ProcessError::Unreadable)
}

async fn answer(
    editor: &dyn EditorSession,
    statement: String,
    cancel: &CancellationToken,
) -> (Result<RunEnd, ProcessError>, QueryResult) {
    let sink = SharedSink::default();
    let options = RunOptions::new(cancel.child_token())
        .with_row_limit(RowLimit::LARGEST)
        .with_deadline(Some(DefaultDeadlines::METADATA));
    let ran = editor
        .run(UserSql::new(statement), options, Box::new(sink.clone()))
        .await;
    let result = std::mem::take(&mut *sink.0.lock().await).into_result();
    (ran.map(|summary| summary.end).map_err(ProcessError::from), result)
}

// The run owns its sink, so the rows it collected are read through a second handle.
#[derive(Clone, Default)]
struct SharedSink(Arc<Mutex<QueryResultSink>>);

#[async_trait]
impl ResultSink for SharedSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.lock().await.accept(event).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_follows_safe_mode_terminate_always_confirms_and_read_only_refuses_both() {
        assert_eq!(
            process_gate(SafeModeLevel::Silent, false, ProcessAction::Cancel),
            ProcessGate::Allow
        );
        assert_eq!(
            process_gate(SafeModeLevel::Silent, false, ProcessAction::Terminate),
            ProcessGate::Confirm
        );
        for level in [
            SafeModeLevel::Alert,
            SafeModeLevel::AlertFull,
            SafeModeLevel::SafeMode,
            SafeModeLevel::SafeModeFull,
        ] {
            for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                assert_eq!(
                    process_gate(level, false, action),
                    ProcessGate::Confirm,
                    "{level:?} {action:?}"
                );
            }
        }
        for level in SafeModeLevel::ALL {
            for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                assert_eq!(
                    process_gate(level, true, action),
                    ProcessGate::Refuse,
                    "read-only {level:?} {action:?}"
                );
            }
        }
        assert_eq!(
            process_gate(SafeModeLevel::ReadOnly, false, ProcessAction::Cancel),
            ProcessGate::Refuse
        );
        assert_eq!(
            process_gate(SafeModeLevel::ReadOnly, false, ProcessAction::Terminate),
            ProcessGate::Refuse
        );
    }
}
