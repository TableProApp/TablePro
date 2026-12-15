//! The server's own sessions through the FFI: the list is a pooled read, and an action on one is planned from the row
//! the app shows, then run on an editor session of its own, since a `KILL` cannot run inside a transaction.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessColumn, ProcessList, ProcessUnsupported, ServerProcess,
};
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{
    EditorSession, QueryResult, QueryResultSink, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, SinkFlow,
    UserSql,
};
use tablepro_session::runtime::Tasks;
use tablepro_session::{DefaultDeadlines, LinkGeneration, OperationKind, Session};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::catalog_change::catalog_gate;
use crate::error::{BoxedErrorInfo, CoreError};
use crate::row_edits::SaveGate;
use crate::runtime::on_runtime;
use crate::session::{DatabaseSession, editor_in};

/// What a list says about a session, for the app to head its columns with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessColumnTag {
    Id,
    User,
    Database,
    Client,
    Application,
    Command,
    State,
    OpenTransactions,
    Seconds,
    Query,
}

impl From<ProcessColumn> for ProcessColumnTag {
    fn from(column: ProcessColumn) -> Self {
        match column {
            ProcessColumn::Id => Self::Id,
            ProcessColumn::User => Self::User,
            ProcessColumn::Database => Self::Database,
            ProcessColumn::Client => Self::Client,
            ProcessColumn::Application => Self::Application,
            ProcessColumn::Command => Self::Command,
            ProcessColumn::State => Self::State,
            ProcessColumn::OpenTransactions => Self::OpenTransactions,
            ProcessColumn::Seconds => Self::Seconds,
            ProcessColumn::Query => Self::Query,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessActivityTag {
    Running,
    Waiting,
    Idle,
    IdleInTransaction,
    Other,
}

impl From<ProcessActivity> for ProcessActivityTag {
    fn from(activity: ProcessActivity) -> Self {
        match activity {
            ProcessActivity::Running => Self::Running,
            ProcessActivity::Waiting => Self::Waiting,
            ProcessActivity::Idle => Self::Idle,
            ProcessActivity::IdleInTransaction => Self::IdleInTransaction,
            ProcessActivity::Other => Self::Other,
        }
    }
}

impl From<ProcessActivityTag> for ProcessActivity {
    fn from(activity: ProcessActivityTag) -> Self {
        match activity {
            ProcessActivityTag::Running => Self::Running,
            ProcessActivityTag::Waiting => Self::Waiting,
            ProcessActivityTag::Idle => Self::Idle,
            ProcessActivityTag::IdleInTransaction => Self::IdleInTransaction,
            ProcessActivityTag::Other => Self::Other,
        }
    }
}

/// Cancelling stops the statement and leaves the session open; terminating ends the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessActionTag {
    Cancel,
    Terminate,
}

impl From<ProcessActionTag> for ProcessAction {
    fn from(action: ProcessActionTag) -> Self {
        match action {
            ProcessActionTag::Cancel => Self::Cancel,
            ProcessActionTag::Terminate => Self::Terminate,
        }
    }
}

impl From<ProcessAction> for ProcessActionTag {
    fn from(action: ProcessAction) -> Self {
        match action {
            ProcessAction::Cancel => Self::Cancel,
            ProcessAction::Terminate => Self::Terminate,
        }
    }
}

/// One session, as the app lists it and hands it back to plan an action on it. The two keys are never shown: they
/// tell the session from a later one under the same id, and its statement from the next. Nor is
/// `link_generation`, the connection it was listed on: a server that restarted since numbers its sessions from the start.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerProcessInfo {
    pub id: i64,
    pub link_generation: u64,
    pub session_key: Option<String>,
    pub statement_key: Option<String>,
    pub user: Option<String>,
    pub database: Option<String>,
    pub client: Option<String>,
    pub application: Option<String>,
    pub command: Option<String>,
    pub state: Option<String>,
    pub open_transactions: Option<i64>,
    pub seconds: Option<i64>,
    pub query: Option<String>,
    pub activity: ProcessActivityTag,
    pub actions: Vec<ProcessActionTag>,
}

impl ServerProcessInfo {
    fn of(process: ServerProcess, listed_on: LinkGeneration, offered: &[ProcessAction]) -> Self {
        Self {
            actions: offered
                .iter()
                .filter(|action| process.takes(**action))
                .map(|action| (*action).into())
                .collect(),
            id: process.id,
            link_generation: listed_on.get(),
            session_key: process.session_key,
            statement_key: process.statement_key,
            user: process.user,
            database: process.database,
            client: process.client,
            application: process.application,
            command: process.command,
            state: process.state,
            open_transactions: process.open_transactions,
            seconds: process.seconds,
            query: process.query,
            activity: process.activity.into(),
        }
    }
}

impl From<ServerProcessInfo> for ServerProcess {
    fn from(info: ServerProcessInfo) -> Self {
        Self {
            id: info.id,
            session_key: info.session_key,
            statement_key: info.statement_key,
            user: info.user,
            database: info.database,
            client: info.client,
            application: info.application,
            command: info.command,
            state: info.state,
            open_transactions: info.open_transactions,
            seconds: info.seconds,
            query: info.query,
            activity: info.activity.into(),
        }
    }
}

/// `columns` holds what the engine keeps, in the order to show it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerProcessList {
    pub columns: Vec<ProcessColumnTag>,
    pub processes: Vec<ServerProcessInfo>,
}

/// `Changed` says the session ended or moved to another statement since it was listed, so the action did nothing.
/// `Unknown` says the statement never answered, and only a new list tells what became of the session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessOutcome {
    Done,
    Changed,
    Failed { error: BoxedErrorInfo },
    Unknown { error: BoxedErrorInfo },
}

fn no_connection() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

fn no_activity() -> CoreError {
    CoreError::failed("admin.unsupported", "this engine has no process list")
}

fn unsupported(error: ProcessUnsupported) -> CoreError {
    CoreError::failed("admin.unsupported", error.to_string())
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "admin.safe_mode_changed",
        "the connection's Safe Mode changed after the action was planned",
    )
}

fn timed_out() -> CoreError {
    CoreError::failed("driver.timeout", "the statement ran past its deadline")
}

fn listed(activity: &dyn ActivityDialect, result: &QueryResult) -> Result<ProcessList, CoreError> {
    ProcessList::read(activity, result)
        .ok_or_else(|| CoreError::failed("admin.unreadable", "the process list carried no session id"))
}

// Ending a session cannot be taken back and drops its open transaction, so it asks even where Safe Mode is silent.
fn gate_of(session: &Session, action: ProcessAction) -> SaveGate {
    match catalog_gate(session.safe_mode(), StatementAccess::Write, session.read_only()) {
        SaveGate::Run if action == ProcessAction::Terminate => SaveGate::Confirm,
        gate => gate,
    }
}

#[uniffi::export]
impl DatabaseSession {
    // Empty where the engine keeps no list the app shows.
    pub fn server_process_actions(&self) -> Vec<ProcessActionTag> {
        self.session()
            .current_dialect()
            .and_then(|dialect| {
                let offered = dialect.activity()?.process_actions();
                Some(offered.iter().map(|action| (*action).into()).collect())
            })
            .unwrap_or_default()
    }

    // The longest in its state first. A login the server lets see less gets fewer sessions, or ones with no details.
    pub async fn server_processes(&self, cancel: Option<Arc<CancelToken>>) -> Result<ServerProcessList, CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let dialect = session.current_dialect().ok_or_else(no_connection)?;
            let activity = dialect.activity().ok_or_else(no_activity)?;
            let mut builder = StatementBuilder::new();
            builder.push_sql(&activity.processes_sql());
            let statement = builder.finish();
            let (listed_on, result) = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let statement = statement.clone();
                    async move {
                        let result = lease.query_bound(&statement, RowLimit::LARGEST, options).await?;
                        Ok((lease.generation(), result))
                    }
                })
                .await?;
            let list = listed(activity, &result)?;
            let offered = activity.process_actions();
            Ok(ServerProcessList {
                columns: list.columns.into_iter().map(Into::into).collect(),
                processes: list
                    .processes
                    .into_iter()
                    .map(|process| ServerProcessInfo::of(process, listed_on, offered))
                    .collect(),
            })
        })
        .await
    }

    // The statement `action` runs on `process`, which is a row of the list as the app shows it.
    pub fn plan_process_action(
        &self,
        action: ProcessActionTag,
        process: ServerProcessInfo,
    ) -> Result<Arc<ProcessActionPlan>, CoreError> {
        let session = self.session().clone();
        let dialect = session.current_dialect().ok_or_else(no_connection)?;
        let activity = dialect.activity().ok_or_else(no_activity)?;
        let action = action.into();
        let listed_on = LinkGeneration::new(process.link_generation);
        let process: ServerProcess = process.into();
        let statement = activity.process_action_sql(action, &process).map_err(unsupported)?;
        let gate = gate_of(&session, action);
        Ok(Arc::new(ProcessActionPlan {
            session,
            tasks: self.tasks().clone(),
            action,
            process,
            listed_on,
            statement,
            gate,
            started: AtomicBool::new(false),
        }))
    }
}

#[derive(uniffi::Object)]
pub struct ProcessActionPlan {
    session: Arc<Session>,
    tasks: Tasks,
    action: ProcessAction,
    process: ServerProcess,
    listed_on: LinkGeneration,
    statement: String,
    gate: SaveGate,
    started: AtomicBool,
}

#[uniffi::export]
impl ProcessActionPlan {
    pub fn statement(&self) -> String {
        self.statement.clone()
    }

    pub fn gate(&self) -> SaveGate {
        self.gate
    }

    // `confirmed` says the user answered the question the gate asks. An error says the statement was not sent.
    pub async fn run(&self, confirmed: bool, cancel: Option<Arc<CancelToken>>) -> Result<ProcessOutcome, CoreError> {
        match self.gate {
            SaveGate::Refuse => {
                return Err(CoreError::failed(
                    "edit.read_only_connection",
                    "the connection is read-only",
                ));
            }
            SaveGate::Confirm if !confirmed => {
                return Err(CoreError::failed(
                    "admin.not_confirmed",
                    "this action asks first and it was not answered",
                ));
            }
            _ => {}
        }
        if gate_of(&self.session, self.action) != self.gate {
            return Err(safe_mode_changed());
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(CoreError::failed("admin.already_run", "this action already ran"));
        }
        let step = ActionStep {
            session: self.session.clone(),
            action: self.action,
            process: self.process.clone(),
            listed_on: self.listed_on,
            statement: self.statement.clone(),
            gate: self.gate,
            cancel: token(cancel),
        };
        on_runtime(&self.tasks, async move {
            let editor = editor_in(&step.session, None, &step.cancel).await?;
            let outcome = step.run_on(&*editor).await;
            editor.close().await;
            outcome
        })
        .await
    }
}

struct ActionStep {
    session: Arc<Session>,
    action: ProcessAction,
    process: ServerProcess,
    listed_on: LinkGeneration,
    statement: String,
    gate: SaveGate,
    cancel: CancellationToken,
}

impl ActionStep {
    async fn run_on(&self, editor: &dyn EditorSession) -> Result<ProcessOutcome, CoreError> {
        // A connection replaced since the plan can word the action another way than the user was shown.
        let dialect = self.session.current_dialect().ok_or_else(no_connection)?;
        let activity = dialect.activity().ok_or_else(no_activity)?;
        let replanned = activity
            .process_action_sql(self.action, &self.process)
            .map_err(unsupported)?;
        if replanned != self.statement {
            return Err(CoreError::failed(
                "admin.not_as_planned",
                "the connection would run another statement than the one planned",
            ));
        }
        // Asked once the editor is open, so it runs on that same connection.
        if self.session.link_generation() != self.listed_on {
            return Ok(ProcessOutcome::Changed);
        }
        // The question can stay open for minutes, and a server hands a freed id to its next session.
        let (ran, result) = answer(editor, activity.processes_sql(), &self.cancel).await;
        match ran? {
            RunEnd::Completed => {}
            RunEnd::Failed(error) => return Err(error.into()),
            RunEnd::Cancelled => return Err(CoreError::Cancelled),
            RunEnd::TimedOut { .. } => return Err(timed_out()),
        }
        let now = listed(activity, &result)?.processes;
        if !now.iter().any(|process| process.is_still(&self.process, self.action)) {
            return Ok(ProcessOutcome::Changed);
        }
        if gate_of(&self.session, self.action) != self.gate {
            return Err(safe_mode_changed());
        }
        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let (ran, result) = answer(editor, self.statement.clone(), &self.cancel).await;
        Ok(match ran {
            Ok(RunEnd::Completed) if activity.process_action_reached(result.cell(0, 0)) => ProcessOutcome::Done,
            Ok(RunEnd::Completed) => ProcessOutcome::Changed,
            Ok(RunEnd::Failed(error)) if activity.process_action_missed(&error) => ProcessOutcome::Changed,
            Ok(RunEnd::Failed(error)) => ProcessOutcome::Failed {
                error: CoreError::from(error).into_info(),
            },
            Ok(RunEnd::Cancelled) => ProcessOutcome::Unknown {
                error: CoreError::Cancelled.into_info(),
            },
            Ok(RunEnd::TimedOut { .. }) => ProcessOutcome::Unknown {
                error: timed_out().into_info(),
            },
            Err(error) => ProcessOutcome::Unknown {
                error: error.into_info(),
            },
        })
    }
}

async fn answer(
    editor: &dyn EditorSession,
    statement: String,
    cancel: &CancellationToken,
) -> (Result<RunEnd, CoreError>, QueryResult) {
    let sink = SharedSink::default();
    let options = RunOptions::new(cancel.child_token())
        .with_row_limit(RowLimit::LARGEST)
        .with_deadline(Some(DefaultDeadlines::METADATA));
    let ran = editor
        .run(UserSql::new(statement), options, Box::new(sink.clone()))
        .await;
    let result = std::mem::take(&mut *sink.0.lock().await).into_result();
    (ran.map(|summary| summary.end).map_err(CoreError::from), result)
}

/// The run owns its sink, so the rows it took are read through a second handle.
#[derive(Clone, Default)]
struct SharedSink(Arc<Mutex<QueryResultSink>>);

#[async_trait]
impl ResultSink for SharedSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.lock().await.accept(event).await
    }
}

#[cfg(test)]
#[cfg(feature = "engines")]
#[path = "processes_tests.rs"]
mod tests;
