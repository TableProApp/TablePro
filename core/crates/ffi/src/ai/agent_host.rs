use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use tablepro_core::AiPolicy;
use tablepro_core::dialect::SqlDialect;
use tablepro_mcp::{McpHost, OpenOutcome, WriteApproval};
use tablepro_session::Session;
use tablepro_session::runtime::Tasks;
use tablepro_storage::SavedConnection;
use tablepro_storage::query_history::NewEntry;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::library::ConnectionRecord;
use crate::mcp::open_sessions::OpenSessions;

// Asked in the assistant pane, on a thread the core lets block. Model B in ADR 0014:
// the in-app agent surfaces its write approvals here, not in the connection window.
#[uniffi::export(callback_interface)]
pub trait AiApprover: Send + Sync {
    fn approve(&self, request: AiWriteRequest) -> bool;

    // The assistant wants a connection the conversation is not about, whose AI policy asks first.
    fn approve_connection(&self, request: AiConnectionRequest) -> bool;

    // The reply ended before the question was answered, so its card comes down.
    fn withdraw(&self, request_id: u64);
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AiWriteRequest {
    pub id: u64,
    // As its session was dialed, under the name it has now.
    pub connection: ConnectionRecord,
    // Another of the server's databases open beside the connection; None for its own.
    pub database: Option<String>,
    pub sql: String,
    // Drops, empties or rewrites a whole table.
    pub destructive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AiConnectionRequest {
    pub id: u64,
    // As the session the agent would read was dialed, or as it is saved when it is closed.
    pub connection: ConnectionRecord,
}

// The agent's tool host: the app's MCP bridge for every call, except the two questions, which the
// agent routes to the assistant pane so the gate logic in the tools stays the one home for them.
pub(crate) struct AgentHost {
    inner: Arc<dyn McpHost>,
    approver: Arc<dyn AiApprover>,
    sessions: Arc<OpenSessions>,
    tasks: Tasks,
    requests: AtomicU64,
    // The user agreed to this one before the conversation started.
    asked_on: Option<Uuid>,
    // One answer per connection for the whole reply, a no included, so a model that tries again does not ask again.
    answers: Mutex<HashMap<Uuid, bool>>,
}

impl AgentHost {
    pub(crate) fn new(
        inner: Arc<dyn McpHost>,
        approver: Arc<dyn AiApprover>,
        sessions: Arc<OpenSessions>,
        tasks: Tasks,
        asked_on: Option<Uuid>,
    ) -> Self {
        Self {
            inner,
            approver,
            sessions,
            tasks,
            requests: AtomicU64::new(1),
            asked_on,
            answers: Mutex::new(HashMap::new()),
        }
    }

    // None when `cancel` fired first, and the question then comes down in the pane.
    async fn ask(
        &self,
        id: u64,
        cancel: &CancellationToken,
        question: impl FnOnce(&dyn AiApprover) -> bool + Send + 'static,
    ) -> Option<bool> {
        if cancel.is_cancelled() {
            return None;
        }
        let approver = self.approver.clone();
        let asking = self.tasks.spawn_blocking_task(move || question(approver.as_ref()));
        tokio::select! {
            biased;
            answer = asking => Some(answer.unwrap_or(false)),
            () = cancel.cancelled() => {
                // The blocking call returns once its question is down, ignored.
                let approver = self.approver.clone();
                drop(self.tasks.spawn_blocking_task(move || approver.withdraw(id)));
                None
            }
        }
    }
}

#[async_trait]
impl McpHost for AgentHost {
    async fn session(&self, id: Uuid) -> Option<Arc<Session>> {
        self.inner.session(id).await
    }

    async fn session_in(&self, id: Uuid, database: &str) -> Option<Arc<Session>> {
        self.inner.session_in(id, database).await
    }

    async fn open_connections(&self) -> Vec<Uuid> {
        self.inner.open_connections().await
    }

    fn active_project(&self) -> Option<Uuid> {
        self.inner.active_project()
    }

    async fn open(&self, connection: SavedConnection) -> OpenOutcome {
        self.inner.open(connection).await
    }

    async fn may_use(&self, connection: &SavedConnection, cancel: &CancellationToken) -> bool {
        if self.asked_on == Some(connection.id) {
            return true;
        }
        let mut answers = self.answers.lock().await;
        if let Some(answer) = answers.get(&connection.id) {
            return *answer;
        }
        // Read after the answers, so a no outlives a policy that opened up since.
        if connection.ai_policy == AiPolicy::Allow {
            return true;
        }
        let id = self.requests.fetch_add(1, Ordering::Relaxed);
        let request = AiConnectionRequest {
            id,
            connection: ConnectionRecord {
                name: connection.name.clone(),
                ..ConnectionRecord::from(self.sessions.dialed(connection.id, None).as_ref().unwrap_or(connection))
            },
        };
        let Some(answer) = self
            .ask(id, cancel, move |approver| approver.approve_connection(request))
            .await
        else {
            return false;
        };
        answers.insert(connection.id, answer);
        answer
    }

    async fn approve(&self, approval: WriteApproval) -> bool {
        // A session that closed since leaves nothing to write on.
        let Some(dialed) = self
            .sessions
            .dialed(approval.connection_id, approval.database.as_deref())
        else {
            return false;
        };
        let id = self.requests.fetch_add(1, Ordering::Relaxed);
        let cancel = approval.cancel;
        let request = AiWriteRequest {
            id,
            connection: ConnectionRecord {
                name: approval.connection_name,
                ..ConnectionRecord::from(&dialed)
            },
            database: approval.database,
            sql: approval.sql,
            destructive: approval.destructive,
        };
        self.ask(id, &cancel, move |approver| approver.approve(request))
            .await
            .unwrap_or(false)
    }

    async fn record(&self, entry: NewEntry, dialect: Arc<dyn SqlDialect>) {
        self.inner.record(entry, dialect).await;
    }
}
