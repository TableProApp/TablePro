//! The server's own sessions through the FFI: the list is one read on an
//! editor session of its own, and an action on one session is planned
//! against Safe Mode and run the way one maintenance statement is, so a
//! `KILL` never lands inside a transaction.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::admin::{ProcessAction, ProcessColumns, ProcessError, ServerProcess, process_at};
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::{ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, SafeModeLevel, SinkFlow, UserSql};
use tablepro_session::Session;
use tablepro_session::runtime::Tasks;

use crate::cancel_token::{CancelToken, token};
use crate::catalog_change::catalog_gate;
use crate::error::{BoxedErrorInfo, CoreError};
use crate::row_edits::SaveGate;
use crate::runtime::on_runtime;
use crate::session::{DatabaseSession, editor_in};

/// One session the server holds, as the app lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerProcessInfo {
    pub id: i64,
    pub user: Option<String>,
    pub database: Option<String>,
    pub client: Option<String>,
    pub state: Option<String>,
    pub command: Option<String>,
    pub seconds: Option<i64>,
    pub query: Option<String>,
}

impl From<ServerProcess> for ServerProcessInfo {
    fn from(process: ServerProcess) -> Self {
        Self {
            id: process.id,
            user: process.user,
            database: process.database,
            client: process.client,
            state: process.state,
            command: process.command,
            seconds: process.seconds,
            query: process.query,
        }
    }
}

/// What an action does to a session: cancelling stops its statement and
/// leaves it open, terminating ends the session itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessActionTag {
    Cancel,
    Terminate,
}

impl ProcessActionTag {
    fn action(self) -> ProcessAction {
        match self {
            Self::Cancel => ProcessAction::Cancel,
            Self::Terminate => ProcessAction::Terminate,
        }
    }

    fn of(action: ProcessAction) -> Self {
        match action {
            ProcessAction::Cancel => Self::Cancel,
            ProcessAction::Terminate => Self::Terminate,
        }
    }
}

/// What an action did. `Unknown` says the statement never answered, so
/// whether the session is still there is the server's to say.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ProcessOutcome {
    Done,
    Failed { error: BoxedErrorInfo },
    Unknown { error: BoxedErrorInfo },
}

fn no_connection() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

fn no_activity() -> CoreError {
    CoreError::failed("admin.unsupported", "this engine has no process list")
}

fn unreadable_list() -> CoreError {
    CoreError::failed("admin.unreadable", "the process list carried no session id")
}

fn action_error(error: ProcessError) -> CoreError {
    match error {
        ProcessError::Unsupported(_) => CoreError::failed("admin.unsupported", error.to_string()),
    }
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "admin.safe_mode_changed",
        "the connection's Safe Mode changed after the action was planned",
    )
}

#[uniffi::export]
impl DatabaseSession {
    // The actions this engine takes on a session, empty where it keeps no
    // list the app shows, so a dialog offers no button rather than one
    // the server refuses.
    pub fn server_process_actions(&self) -> Vec<ProcessActionTag> {
        let Some(dialect) = self.session().current_dialect() else {
            return Vec::new();
        };
        let Some(activity) = dialect.activity() else {
            return Vec::new();
        };
        activity
            .process_actions()
            .iter()
            .map(|action| ProcessActionTag::of(*action))
            .collect()
    }

    // The server's sessions, newest state change first, as the engine
    // orders them. Read on an editor session of its own so a workspace
    // transaction never sees the statement.
    pub async fn server_processes(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<ServerProcessInfo>, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        on_runtime(&tasks, async move {
            let dialect = session.current_dialect().ok_or_else(no_connection)?;
            let activity = dialect.activity().ok_or_else(no_activity)?;
            let statement = activity.processes_sql().ok_or_else(no_activity)?;
            let editor = editor_in(&session, None, &cancel).await?;
            let collected = Arc::new(std::sync::Mutex::new(Processes::default()));
            let sink = Read::new(collected.clone());
            let ran = editor
                .run(
                    UserSql::new(statement),
                    RunOptions::new(cancel.child_token()).with_row_limit(RowLimit::LARGEST),
                    Box::new(sink),
                )
                .await;
            editor.close().await;
            let summary = ran.map_err(CoreError::from)?;
            match summary.end {
                RunEnd::Completed => {}
                RunEnd::Failed(error) => return Err(CoreError::from(error)),
                RunEnd::Cancelled => return Err(CoreError::Cancelled),
                RunEnd::TimedOut { .. } => {
                    return Err(CoreError::failed(
                        "driver.timeout",
                        "the statement ran past its deadline",
                    ));
                }
            }
            let seen = collected
                .lock()
                .map_err(|_| CoreError::failed("admin.unreadable", "the process list was lost"))?
                .clone();
            if !seen.started || seen.columns.is_none() {
                return Err(unreadable_list());
            }
            Ok(seen.rows.into_iter().map(ServerProcessInfo::from).collect())
        })
        .await
    }

    // The statement one action runs, at the session's Safe Mode level now.
    // An action the engine does not take is refused here, before the app
    // shows a button for it.
    pub fn plan_process_action(&self, action: ProcessActionTag, id: i64) -> Result<Arc<ProcessActionPlan>, CoreError> {
        let session = self.session().clone();
        let dialect = session.current_dialect().ok_or_else(no_connection)?;
        let activity = dialect.activity().ok_or_else(no_activity)?;
        let action = action.action();
        // The list is the capability: an action it does not offer is refused
        // even where a dialect could spell a statement for it.
        if !activity.process_actions().contains(&action) {
            return Err(action_error(ProcessError::Unsupported(action)));
        }
        let statement = activity.process_statement(action, id).map_err(action_error)?;
        let level = session.safe_mode();
        Ok(Arc::new(ProcessActionPlan {
            session,
            tasks: self.tasks().clone(),
            action,
            id,
            statement,
            level,
            started: AtomicBool::new(false),
        }))
    }
}

/// One planned action on one session, which runs only the statement it
/// was planned with.
#[derive(uniffi::Object)]
pub struct ProcessActionPlan {
    session: Arc<Session>,
    tasks: Tasks,
    action: ProcessAction,
    id: i64,
    statement: String,
    level: SafeModeLevel,
    started: AtomicBool,
}

#[uniffi::export]
impl ProcessActionPlan {
    pub fn action(&self) -> ProcessActionTag {
        ProcessActionTag::of(self.action)
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn statement(&self) -> String {
        self.statement.clone()
    }

    // An action asks at every level but Read-only, which refuses; Safe
    // Mode's silent level runs without a question, as an editor run does.
    pub fn gate(&self) -> SaveGate {
        catalog_gate(self.level, StatementAccess::Write, self.session.read_only())
    }

    pub async fn run(&self, confirmed: bool, cancel: Option<Arc<CancelToken>>) -> Result<ProcessOutcome, CoreError> {
        let planned_gate = self.gate();
        match planned_gate {
            SaveGate::Refuse => {
                return Err(CoreError::failed(
                    "edit.read_only_connection",
                    "the connection is read-only",
                ));
            }
            SaveGate::Confirm if !confirmed => {
                return Err(CoreError::failed(
                    "admin.not_confirmed",
                    "Safe Mode asks before this action and it was not answered",
                ));
            }
            _ => {}
        }
        if catalog_gate(
            self.session.safe_mode(),
            StatementAccess::Write,
            self.session.read_only(),
        ) != planned_gate
        {
            return Err(safe_mode_changed());
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(CoreError::failed("admin.already_run", "this action already ran"));
        }
        let session = self.session.clone();
        let cancel = token(cancel);
        let (action, id, statement) = (self.action, self.id, self.statement.clone());
        on_runtime(&self.tasks, async move {
            // A connection replaced since the plan can run another
            // statement than the one the user was shown.
            let dialect = session.current_dialect().ok_or_else(no_connection)?;
            let activity = dialect.activity().ok_or_else(no_activity)?;
            let replanned = activity.process_statement(action, id).map_err(action_error)?;
            if replanned != statement {
                return Err(CoreError::failed(
                    "admin.not_as_planned",
                    "the connection would run another statement than the one planned",
                ));
            }
            let editor = editor_in(&session, None, &cancel).await?;
            if catalog_gate(session.safe_mode(), StatementAccess::Write, session.read_only()) != planned_gate {
                editor.close().await;
                return Err(safe_mode_changed());
            }
            let ran = editor
                .run(
                    UserSql::new(statement),
                    RunOptions::new(cancel.child_token()).with_row_limit(RowLimit::LARGEST),
                    Box::new(Discard),
                )
                .await;
            editor.close().await;
            match ran {
                Ok(summary) => match summary.end {
                    RunEnd::Completed => Ok(ProcessOutcome::Done),
                    RunEnd::Failed(error) => Ok(ProcessOutcome::Failed {
                        error: CoreError::from(error).into_info(),
                    }),
                    RunEnd::Cancelled => Ok(ProcessOutcome::Unknown {
                        error: CoreError::Cancelled.into_info(),
                    }),
                    RunEnd::TimedOut { .. } => Ok(ProcessOutcome::Unknown {
                        error: CoreError::failed("driver.timeout", "the statement ran past its deadline").into_info(),
                    }),
                },
                Err(error) => Ok(ProcessOutcome::Unknown {
                    error: CoreError::from(error).into_info(),
                }),
            }
        })
        .await
    }
}

/// The rows a process list answered, shared with the caller since the run
/// owns the sink.
#[derive(Default, Clone)]
struct Processes {
    started: bool,
    columns: Option<ProcessColumns>,
    rows: Vec<ServerProcess>,
}

struct Read {
    seen: Arc<std::sync::Mutex<Processes>>,
}

impl Read {
    fn new(seen: Arc<std::sync::Mutex<Processes>>) -> Self {
        Self { seen }
    }
}

#[async_trait]
impl ResultSink for Read {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let Ok(mut seen) = self.seen.lock() else {
            return SinkFlow::ConsumerGone;
        };
        match event {
            ResultEvent::ResultSetStarted { columns } => {
                seen.started = true;
                seen.columns = ProcessColumns::of(&columns);
            }
            ResultEvent::Rows(batch) => {
                let Some(columns) = seen.columns.clone() else {
                    return SinkFlow::Continue;
                };
                for row in 0..batch.len() {
                    if let Some(process) = process_at(&batch, row, &columns) {
                        seen.rows.push(process);
                    }
                }
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}

/// An action answers with its success alone; a refusal comes back as the
/// run's end, not as rows.
struct Discard;

#[async_trait]
impl ResultSink for Discard {
    async fn accept(&mut self, _event: ResultEvent) -> SinkFlow {
        SinkFlow::Continue
    }
}
