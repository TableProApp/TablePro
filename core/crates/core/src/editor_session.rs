use async_trait::async_trait;
use tokio_util::sync::WaitForCancellationFutureOwned;

use crate::call_options::CallOptions;
use crate::copy_in::{CopyInRows, CopyInSummary};
use crate::error::DriverError;
use crate::link_watch::LinkWatch;
use crate::meta::TableRef;
use crate::plan::{ExplainStep, ExplainVariant};
use crate::result_event::RunSummary;
use crate::result_sink::ResultSink;
use crate::run_options::RunOptions;
use crate::session_control::SessionControl;
use crate::transaction_state::TransactionState;
use crate::user_sql::UserSql;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EditorSessionId(uuid::Uuid);

impl EditorSessionId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4())
    }
}

impl Default for EditorSessionId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for EditorSessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditorSessionState {
    Ready,
    Running,
    /// The connection is gone. An editor session is never silently
    /// reopened, because an open transaction and its temporary tables
    /// would not come back with it.
    Lost,
}

/// How an editor session is opened.
#[derive(Debug, Clone, Default)]
pub struct EditorSessionOptions {
    pub statement_timeout: Option<std::time::Duration>,
    /// The database to open the session in, where the engine binds a
    /// session's database when it connects. Elsewhere the session opens in
    /// the connection's and `EditorSession::use_database` moves it.
    pub database: Option<String>,
    /// For an app that opens one session per connection: where the server
    /// has no room for a second, this one takes the connection's own, and
    /// the connection's reads run on it, between the person's statements.
    pub may_share_connection: bool,
}

/// What closing a session would lose besides its transaction, as the
/// server says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionHeldState {
    /// Temporary tables that keep rows for this session alone. A long
    /// list may be cut.
    pub temporary_tables: Vec<TableRef>,
}

/// One editor tab's own connection to the server.
///
/// A tab holds its session for as long as it is open, because the state
/// a user builds up there is on that connection and nowhere else: an
/// open transaction, a temporary table, a session setting. Sharing a
/// pooled connection between tabs would lose all of it between runs.
#[async_trait]
pub trait EditorSession: Send + Sync {
    fn id(&self) -> EditorSessionId;

    fn state(&self) -> EditorSessionState;

    /// Resolves once an idle session is found lost, or is closed. Only
    /// PostgreSQL, which reads its socket all the time, and libSQL, which
    /// keeps a stream that holds a transaction alive, find that out. For
    /// the rest it never resolves: the next call says the loss.
    fn lost(&self) -> WaitForCancellationFutureOwned {
        LinkWatch::new().lost()
    }

    /// Run the text as the user wrote it, streaming what comes back.
    ///
    /// An error here is the session itself failing, not the SQL: a
    /// statement the server refused ends in a `RunSummary` whose end is
    /// `Failed`, which is what the results list shows.
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError>;

    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError>;

    fn control(&self) -> Option<&dyn SessionControl> {
        None
    }

    // The plan's text goes to `sink` as the result sets the variant's format reads. A driver variant the session does
    // not fetch is `Unsupported`, which fails only this plan, as with `copy_in`.
    async fn explain_plan(
        &self,
        variant: &ExplainVariant,
        statement: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        match variant.step {
            ExplainStep::SqlPrefix => {
                self.run(UserSql::new(variant.sent_text(statement.as_str())), options, sink)
                    .await
            }
            ExplainStep::Driver { .. } => Err(DriverError::Unsupported {
                feature: crate::UnsupportedFeature::QueryPlan,
            }),
        }
    }

    /// Run `statement`, a `COPY ... FROM STDIN`, with the pieces `rows`
    /// gives as its data, sent on as they come. A cancel, or a source that
    /// closes before `CopyInPiece::End`, abandons the copy and ends it
    /// cancelled, whatever the server answers to that. A copy the server
    /// refused ends `Failed`. `Unsupported`, which a session without
    /// copy-in returns, fails only this statement; any other error is the
    /// session failing, as with `run`.
    async fn copy_in(
        &self,
        _statement: UserSql,
        _rows: CopyInRows,
        _options: RunOptions,
    ) -> Result<CopyInSummary, DriverError> {
        Err(DriverError::Unsupported {
            feature: crate::UnsupportedFeature::CopyFromStdin,
        })
    }

    /// The database an unqualified name resolves to now, as the server
    /// last said. `None` where the driver does not follow it: the session
    /// is still in the database it opened in.
    fn database(&self) -> Option<String> {
        None
    }

    /// Move the session to the server's database `database`, keeping
    /// what it holds. Unsupported where the engine binds a session's
    /// database when it connects.
    async fn use_database(&self, _database: &str, _options: CallOptions) -> Result<(), DriverError> {
        Err(DriverError::Unsupported {
            feature: crate::UnsupportedFeature::DatabaseSwitching,
        })
    }

    /// The schema an unqualified name resolves to now, where a session
    /// moves between the schemas of one database. It follows the user's
    /// own statements, and `None` means the driver does not say.
    fn schema(&self) -> Option<String> {
        None
    }

    /// Resolve unqualified names in `schema` from now on, keeping what
    /// the session holds.
    async fn use_schema(&self, _schema: &str, _options: CallOptions) -> Result<(), DriverError> {
        Err(DriverError::Unsupported {
            feature: crate::UnsupportedFeature::DatabaseSwitching,
        })
    }

    async fn held_state(&self, _options: CallOptions) -> Result<SessionHeldState, DriverError> {
        Ok(SessionHeldState::default())
    }

    /// The database whose users and roles this session changes, where a
    /// session can move to another that has its own. `None` elsewhere.
    async fn principal_database(&self, _options: CallOptions) -> Result<Option<String>, DriverError> {
        Ok(None)
    }

    /// Put a new connection in place of a lost one, in the same schema.
    /// `false` leaves the session `Lost`: it had run something a new
    /// connection would not know of, or the driver never does this.
    async fn reopen(&self, _options: CallOptions) -> Result<bool, DriverError> {
        Ok(false)
    }

    async fn close(&self);
}
