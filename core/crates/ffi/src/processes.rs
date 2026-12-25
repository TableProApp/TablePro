//! Thin UniFFI wrapper over `tablepro_session::processes`.

use std::sync::Arc;

#[cfg(all(test, feature = "engines"))]
use tablepro_core::admin::ProcessList;
use tablepro_core::admin::{ProcessAction, ProcessActivity, ProcessColumn, ServerProcess};
#[cfg(all(test, feature = "engines"))]
use tablepro_core::{EditorSession, QueryResult};
use tablepro_session::processes::{
    self, ProcessActionPlan as SessionPlan, ProcessError, ProcessGate, ProcessOutcome as SessionOutcome,
};
use tablepro_session::runtime::Tasks;

use crate::cancel_token::{CancelToken, token};
use crate::editor_read::timed_out;
use crate::error::{BoxedErrorInfo, CoreError};
use crate::row_edits::SaveGate;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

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

impl From<ProcessGate> for SaveGate {
    fn from(gate: ProcessGate) -> Self {
        match gate {
            ProcessGate::Allow => Self::Run,
            ProcessGate::Confirm => Self::Confirm,
            ProcessGate::Refuse => Self::Refuse,
        }
    }
}

/// One session, as the app lists it and hands it back to plan an action on it. The two keys are never shown: they
/// tell the session from a later one under the same id, and its statement from the next.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerProcessInfo {
    pub id: i64,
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
    fn of(process: ServerProcess, offered: &[ProcessAction]) -> Self {
        Self {
            actions: offered
                .iter()
                .filter(|action| process.takes(**action))
                .map(|action| (*action).into())
                .collect(),
            id: process.id,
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

impl From<SessionOutcome> for ProcessOutcome {
    fn from(outcome: SessionOutcome) -> Self {
        match outcome {
            SessionOutcome::Done => Self::Done,
            SessionOutcome::Changed => Self::Changed,
            SessionOutcome::Failed(error) => Self::Failed {
                error: CoreError::from(error).into_info(),
            },
            SessionOutcome::Unknown(error) => Self::Unknown {
                error: CoreError::from(error).into_info(),
            },
        }
    }
}

impl From<ProcessError> for CoreError {
    fn from(error: ProcessError) -> Self {
        match error {
            ProcessError::TimedOut => timed_out(),
            ProcessError::Cancelled => Self::Cancelled,
            ProcessError::Operation(error) => error.into(),
            ProcessError::Driver(error) => error.into(),
            other => Self::failed(other.code(), other.to_string()),
        }
    }
}

#[uniffi::export]
impl DatabaseSession {
    // Empty where the engine keeps no list the app shows.
    pub fn server_process_actions(&self) -> Vec<ProcessActionTag> {
        processes::server_process_actions(self.session())
            .iter()
            .map(|action| (*action).into())
            .collect()
    }

    // The longest in its state first. A login the server lets see less gets fewer sessions, or ones with no details.
    pub async fn server_processes(&self, cancel: Option<Arc<CancelToken>>) -> Result<ServerProcessList, CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let list = processes::server_processes(&session, &cancel).await?;
            let offered = processes::server_process_actions(&session);
            Ok(ServerProcessList {
                columns: list.columns.into_iter().map(Into::into).collect(),
                processes: list
                    .processes
                    .into_iter()
                    .map(|process| ServerProcessInfo::of(process, offered))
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
        let plan = processes::plan_process_action(self.session().clone(), action.into(), process.into())?;
        Ok(Arc::new(ProcessActionPlan {
            plan,
            tasks: self.tasks().clone(),
        }))
    }
}

#[derive(uniffi::Object)]
pub struct ProcessActionPlan {
    plan: SessionPlan,
    tasks: Tasks,
}

#[uniffi::export]
impl ProcessActionPlan {
    pub fn statement(&self) -> String {
        self.plan.statement().to_owned()
    }

    pub fn gate(&self) -> SaveGate {
        self.plan.gate().into()
    }

    // `confirmed` says the user answered the question the gate asks. An error says the statement was not sent.
    pub async fn run(&self, confirmed: bool, cancel: Option<Arc<CancelToken>>) -> Result<ProcessOutcome, CoreError> {
        let step = self.plan.prepare(confirmed)?;
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move { Ok(step.run(&cancel).await?.into()) }).await
    }
}

#[cfg(test)]
#[cfg(feature = "engines")]
#[path = "processes_tests.rs"]
mod tests;
