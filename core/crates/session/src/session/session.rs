use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dump::SqlTransfer;
use tablepro_core::meta::{ObjectInfo, ObjectScope, SchemaInfo, TableStorage};
use tablepro_core::plan::ExplainVariant;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::{
    CallOptions, ColumnInfo, ConnectionWarning, DatabaseDriver, DriverError, EditorSession, EditorSessionOptions,
    FileEndpoint, ReadOnlyRefusal, SafeModeLevel, ServerInfo, TableRef, TlsConfig, UnsupportedFeature,
    WorkspaceSettings, WriteKind,
};
use tablepro_storage::{CredentialDemand, KeyringError};
use tokio::sync::watch;
use tokio_util::sync::{CancellationToken, DropGuard};
use tokio_util::task::AbortOnDropHandle;
use uuid::Uuid;

use super::byte_limited_editor::ByteLimitedEditor;
use super::{ObjectListSnapshot, SchemaCatalog, SessionDeps};
use crate::client_relay::{ClientRelay, ClientRelayError, RelayPeer};
use crate::connect::{ConnectError, ConnectRequest, ConnectionMetadata, PendingSession, RequestTarget};
use crate::health::{
    LatestRequest, LinkGeneration, MonitorContext, MonitorMailbox, MonitorSignal, Reachability, ReachabilityTarget,
    ReconnectPlan, ReviewedHostKey, SessionHealth, run_monitor,
};
use crate::link::{CloseReport, ConnectionLease, ConnectionLink};
use crate::operation::{OperationError, OperationKind, OperationRunner};
use crate::runtime::{TaskResult, Tasks};

const CLIENT_REFRESHES: usize = 3;

/// One window's connection to one database.
///
/// Built only from runtime-free parts, so the GTK thread can start one
/// without entering the runtime; the monitor runs on the app's `Tasks`.
/// Dropping the last handle cancels every operation and stops the
/// monitor; `begin_shutdown` is what closes the connection.
pub struct Session {
    metadata: ConnectionMetadata,
    workspace_settings: WorkspaceSettings,
    safe_mode: Mutex<SafeModeLevel>,
    // The engine's own, from the connection the session opened on, for SQL read while no connection is current.
    opened_dialect: Arc<dyn SqlDialect>,
    reachability: Arc<Mutex<ReachabilityTarget>>,
    last_rejection: Arc<Mutex<Option<Arc<ConnectError>>>>,
    trusted_host_key: Arc<Mutex<Option<ReviewedHostKey>>>,
    /// The tunnel the connection goes through, which a changed host key
    /// is checked against before its old key is removed.
    ssh: Option<tablepro_ssh::SshConfig>,
    /// The database the connection was asked to open, as the user named
    /// it.
    database: Option<String>,
    /// What opens this connection's sessions in the server's other
    /// databases: its request and the app's parts, as a reconnect has them.
    origin: SessionOrigin,
    // The request the last connection that succeeded was made with, which a reconnect replaces, so a client's refresh
    // starts from the secret in use now.
    latest_request: Arc<Mutex<LatestRequest>>,
    runner: OperationRunner,
    mailbox: Arc<MonitorMailbox>,
    health: watch::Receiver<SessionHealth>,
    link: Arc<ConnectionLink>,
    catalog: Arc<SchemaCatalog>,
    tasks: Tasks,
    close_timeout: Duration,
    cancel: CancellationToken,
    _cancel_on_drop: DropGuard,
    _monitor: AbortOnDropHandle<()>,
}

/// What a session was opened with, kept to open its siblings in the
/// server's other databases.
struct SessionOrigin {
    request: ConnectRequest,
    deps: SessionDeps,
}

impl Session {
    pub fn start(pending: PendingSession, deps: SessionDeps) -> Arc<Session> {
        let parts = pending.into_parts();
        let origin = SessionOrigin {
            request: parts.request.for_reconnect(),
            deps: deps.clone(),
        };
        let close_timeout = deps
            .deadlines
            .deadline(OperationKind::Close)
            .unwrap_or(parts.close_timeout);
        let reachability = Arc::new(Mutex::new(ReachabilityTarget::for_established(
            &parts.request,
            &parts.established,
        )));
        let latest_request = Arc::new(Mutex::new(LatestRequest::new(parts.request.for_reconnect())));
        let opened_dialect = parts.established.connection.dialect();
        let link = Arc::new(ConnectionLink::new(parts.established));
        let last_rejection = Arc::new(Mutex::new(None));
        let trusted_host_key = Arc::new(Mutex::new(None));
        let mailbox = Arc::new(MonitorMailbox::new());
        let (health_sender, health) = watch::channel(SessionHealth::Online);
        let cancel = CancellationToken::new();
        let runner = OperationRunner::new(
            link.clone(),
            deps.deadlines.clone(),
            mailbox.clone(),
            health.clone(),
            cancel.clone(),
        );
        let catalog = Arc::new(SchemaCatalog::new(
            parts.schemas,
            parts.objects,
            runner.clone(),
            deps.tasks.clone(),
        ));
        let context = MonitorContext {
            link: link.clone(),
            plan: ReconnectPlan {
                connector: deps.connector,
                request: parts.request.for_reconnect(),
                credentials: deps.credentials,
                prompter: deps.prompter,
            },
            deadlines: deps.deadlines,
            tasks: deps.tasks.clone(),
            health: health_sender,
            mailbox: mailbox.clone(),
            cancel: cancel.clone(),
            catalog: catalog.clone(),
            reachability: reachability.clone(),
            close_timeout,
            last_rejection: last_rejection.clone(),
            trusted_host_key: trusted_host_key.clone(),
            latest_request: latest_request.clone(),
        };
        let monitor = deps.tasks.spawn_owned(run_monitor(context));
        let (ssh, database) = match &parts.request.target {
            RequestTarget::Network { ssh, database, .. } => (ssh.clone(), database.clone()),
            RequestTarget::File(_) => (None, None),
        };
        Arc::new(Session {
            metadata: parts.request.metadata,
            workspace_settings: parts.request.workspace_settings,
            safe_mode: Mutex::new(parts.request.safe_mode),
            opened_dialect,
            reachability,
            last_rejection,
            trusted_host_key,
            ssh,
            database,
            origin,
            latest_request,
            runner,
            mailbox,
            health,
            link,
            catalog,
            tasks: deps.tasks,
            close_timeout,
            _cancel_on_drop: cancel.clone().drop_guard(),
            cancel,
            _monitor: monitor,
        })
    }

    pub fn id(&self) -> Uuid {
        self.metadata.id
    }

    pub fn metadata(&self) -> &ConnectionMetadata {
        &self.metadata
    }

    /// What the current connection enforces, which is what the session
    /// was asked for.
    pub fn read_only(&self) -> bool {
        self.link
            .lease()
            .map_or(self.workspace_settings.read_only, |lease| lease.read_only())
    }

    pub fn workspace_settings(&self) -> WorkspaceSettings {
        self.workspace_settings
    }

    /// The level every statement and save goes through. A connection
    /// that opened read-only is Read-Only whatever was chosen since.
    pub fn safe_mode(&self) -> SafeModeLevel {
        match self.read_only() {
            true => SafeModeLevel::ReadOnly,
            false => *self.safe_mode.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// What Export Database and Import SQL File may do on the connection
    /// now, at the session's Safe Mode level.
    pub fn sql_transfer(&self) -> SqlTransfer {
        let level = self.safe_mode();
        self.current_dialect()
            .map_or_else(SqlTransfer::default, |dialect| SqlTransfer::of(dialect.dump(), level))
    }

    /// The driver the connection was opened with.
    pub fn driver(&self) -> &dyn DatabaseDriver {
        self.origin.request.driver.as_ref()
    }

    /// The plans the connected server gives, in menu order.
    pub fn explain_variants(&self) -> &'static [ExplainVariant] {
        self.current_dialect()
            .and_then(|dialect| dialect.explain_variants())
            .unwrap_or_else(|| self.driver().explain_variants())
    }

    /// Copy the whole database into the file at `destination`
    /// (`Connection::backup_to_file`).
    pub async fn backup_to_file(&self, destination: &Path, cancel: &CancellationToken) -> Result<(), OperationError> {
        let destination = destination.to_path_buf();
        self.runner
            .run_cancellable(OperationKind::Export, cancel, move |lease, options| {
                let destination = destination.clone();
                async move {
                    lease
                        .backup_to_file(&destination, options)
                        .await
                        .map_err(OperationError::from)
                }
            })
            .await
    }

    /// Replace the whole database with the file at `source`
    /// (`Connection::restore_from_file`).
    pub async fn restore_from_file(&self, source: &Path, cancel: &CancellationToken) -> Result<(), OperationError> {
        if self.read_only() || self.safe_mode().blocks_writes() {
            return Err(OperationError::Driver(DriverError::ReadOnly(
                ReadOnlyRefusal::ClientGuard,
            )));
        }
        let source = source.to_path_buf();
        self.runner
            .run_cancellable(
                OperationKind::Save(WriteKind::DatabaseChanges),
                cancel,
                move |lease, options| {
                    let source = source.clone();
                    async move {
                        lease
                            .restore_from_file(&source, options)
                            .await
                            .map_err(OperationError::from)
                    }
                },
            )
            .await
    }

    /// Move to `level` on the connection as it is. False when `level` is
    /// on the other side of Read-Only, which takes a new connection.
    pub fn set_safe_mode(&self, level: SafeModeLevel) -> bool {
        let level = level.enforced();
        if level.blocks_writes() != self.read_only() {
            return false;
        }
        *self.safe_mode.lock().unwrap_or_else(PoisonError::into_inner) = level;
        true
    }

    /// What the network must reach for this session, recomputed when a
    /// reconnect lands, because ssh may resolve its first hop anew.
    pub fn reachability(&self) -> ReachabilityTarget {
        self.reachability.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The current connection's dialect, for UI that adapts to the
    /// server. `None` once the session shut down. SQL that runs is built
    /// inside an operation from its own lease instead, so it always
    /// matches the connection it runs on.
    pub fn current_dialect(&self) -> Option<Arc<dyn SqlDialect>> {
        self.link.lease().map(|lease| lease.dialect())
    }

    /// The current connection's dialect, or the one the session opened with once no connection is current, for SQL that
    /// is only read.
    pub fn known_dialect(&self) -> Arc<dyn SqlDialect> {
        self.current_dialect().unwrap_or_else(|| self.opened_dialect.clone())
    }

    /// What the current connection's server said it is, which a
    /// reconnect reads again. `None` once the session shut down.
    pub fn server_info(&self) -> Option<ServerInfo> {
        self.link.lease().map(|lease| lease.server_info().clone())
    }

    /// What to tell the user about how the current connection opened, which
    /// a reconnect finds out again. Empty once the session shut down.
    pub fn warnings(&self) -> Vec<ConnectionWarning> {
        self.link
            .lease()
            .map(|lease| self.origin.request.warnings(&*lease))
            .unwrap_or_default()
    }

    // The database the current connection opened where its driver picked one the request left out, which a reconnect
    // may pick again. None once the session shut down.
    pub fn default_database(&self) -> Option<String> {
        self.link
            .lease()
            .and_then(|lease| lease.default_database().map(str::to_owned))
    }

    // Also while the link is down, since an editor tab's own connection can still be up and run what it is sent.
    pub fn grammar(&self) -> SqlGrammar {
        self.known_dialect().grammar()
    }

    /// Which connection is current. A request issued under an older one
    /// may have failed because that connection went away.
    pub fn link_generation(&self) -> LinkGeneration {
        self.link.generation()
    }

    /// Ticks each time a reconnect replaces the connection.
    pub fn link_changes(&self) -> watch::Receiver<LinkGeneration> {
        self.link.subscribe()
    }

    pub fn health(&self) -> watch::Receiver<SessionHealth> {
        self.health.clone()
    }

    /// What the window knows about the database's schemas, objects and
    /// columns, shared by every view.
    pub fn catalog(&self) -> &SchemaCatalog {
        &self.catalog
    }

    pub async fn schemas(&self) -> Result<Arc<[SchemaInfo]>, Arc<OperationError>> {
        self.catalog.schemas().await
    }

    /// Read the schemas again, after one was created or dropped.
    pub async fn refresh_schemas(&self) -> Result<Arc<[SchemaInfo]>, Arc<OperationError>> {
        self.catalog.refresh_schemas().await
    }

    pub async fn objects(&self, scope: ObjectScope) -> Result<Arc<[ObjectInfo]>, Arc<OperationError>> {
        self.catalog.objects(scope).await
    }

    pub async fn refresh_objects(&self, scope: ObjectScope) -> Result<Arc<[ObjectInfo]>, Arc<OperationError>> {
        self.catalog.refresh_objects(scope).await
    }

    pub async fn columns(&self, table: TableRef) -> Result<Arc<[ColumnInfo]>, Arc<OperationError>> {
        self.catalog.columns(table).await
    }

    pub async fn refresh_columns(&self, table: TableRef) -> Result<Arc<[ColumnInfo]>, Arc<OperationError>> {
        self.catalog.refresh_columns(table).await
    }

    pub async fn table_storage(&self, table: TableRef) -> Result<TableStorage, Arc<OperationError>> {
        self.catalog.table_storage(table).await
    }

    pub fn invalidate_table(&self, table: &TableRef) {
        self.catalog.invalidate_table(table);
    }

    pub fn invalidate_columns(&self) {
        self.catalog.invalidate_columns();
    }

    pub fn subscribe_objects(&self, scope: ObjectScope) -> watch::Receiver<ObjectListSnapshot> {
        self.catalog.subscribe(scope)
    }

    pub fn signal(&self, signal: MonitorSignal) {
        self.mailbox.post(signal);
    }

    /// Ask the server now whether it is still there, for an app that was
    /// away or changed networks. An answer changes nothing, so an open
    /// transaction stays; a connection that is gone is dialled again. A
    /// server that suspends when idle is left asleep and checked at its
    /// next use, and a session already reconnecting keeps its own pace.
    pub fn check_connection(&self) {
        if self.origin.request.target.suspends_when_idle() {
            return;
        }
        self.signal(MonitorSignal::ProbeRequested {
            generation: self.link.generation(),
        });
    }

    /// Whether the device has a network that could reach the server. A
    /// session that needs none is never told it is offline.
    pub fn report_reachability(&self, reachability: Reachability) {
        if !self.reachability().is_local() || ReachabilityTarget::is_remote_list(&self.origin.request.target) {
            self.signal(MonitorSignal::Reachability(reachability));
        }
    }

    /// Why the last reconnect was refused, kept until one succeeds. A
    /// parked session's banner reads it to say what the user can do.
    pub fn last_rejection(&self) -> Option<Arc<ConnectError>> {
        self.last_rejection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Retry, answering ssh's question about the `reviewed` host key
    /// for the user, who reviewed it. A different key or host, or any
    /// other question, still reaches them; ssh records the key in
    /// known_hosts as it does when the user answers.
    pub fn retry_trusting_host_key(&self, reviewed: ReviewedHostKey) {
        *self.trusted_host_key.lock().unwrap_or_else(PoisonError::into_inner) = Some(reviewed);
        self.mailbox.post(MonitorSignal::RetryNow);
    }

    /// The database the connection was asked to open, as the user named
    /// it: a name, or a key-value engine's number. `None` for a file.
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    /// The file the session holds open, and whether its SQL may reach
    /// others. `None` for a server.
    pub fn file(&self) -> Option<&FileEndpoint> {
        match &self.origin.request.target {
            RequestTarget::File(endpoint) => Some(endpoint),
            RequestTarget::Network { .. } => None,
        }
    }

    /// A session of this connection in another of the server's databases,
    /// for a window that follows a query tab there. Opened as a reconnect
    /// is: the stored secret, never a prompt. A file has no other
    /// database.
    pub async fn open_in_database(
        &self,
        database: &str,
        cancel: CancellationToken,
    ) -> Result<Arc<Session>, ConnectError> {
        let request =
            self.origin
                .request
                .in_database(database)
                .ok_or(ConnectError::Driver(DriverError::Unsupported {
                    feature: UnsupportedFeature::NetworkConnection,
                }))?;
        let refreshed = self
            .origin
            .deps
            .credentials
            .refresh(request, CredentialInteraction::Unattended, CredentialDemand::default())
            .await?;
        let pending = self
            .origin
            .deps
            .connector
            .establish(refreshed.request, CredentialInteraction::Unattended, cancel)
            .await?;
        let sibling = Session::start(pending, self.origin.deps.clone());
        // The level the user chose since the connection opened, which a
        // read-only connection's sibling shares by opening read-only too.
        sibling.set_safe_mode(self.safe_mode());
        Ok(sibling)
    }

    // The request the link uses now, with the secret in use; reads no keyring.
    pub fn current_request(&self) -> ConnectRequest {
        self.latest().request().clone()
    }

    fn latest(&self) -> std::sync::MutexGuard<'_, LatestRequest> {
        self.latest_request.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // For the session's own client in a terminal: the stored secret as a reconnect reads it, never a prompt. A reconnect
    // that replaces the request while the keyring is read leaves that answer to the old connection, so the refresh
    // starts again from the new request, up to CLIENT_REFRESHES times, and the last answer stands.
    pub async fn client_request(&self) -> Result<ConnectRequest, ConnectError> {
        let mut refreshes = 0;
        loop {
            let (request, replaced) = {
                let latest = self.latest();
                (latest.request().clone(), latest.replaced())
            };
            let answer = self.refresh_for_client(request).await;
            refreshes += 1;
            if refreshes == CLIENT_REFRESHES || self.latest().replaced() == replaced {
                return answer;
            }
        }
    }

    async fn refresh_for_client(&self, mut request: ConnectRequest) -> Result<ConnectRequest, ConnectError> {
        // The client goes through the tunnel that is up, so nothing reads the secrets that opened it.
        let tunnel = match &mut request.target {
            RequestTarget::File(_) => return Ok(request),
            RequestTarget::Network { ssh, .. } => ssh.take(),
        };
        let refreshed = self
            .origin
            .deps
            .credentials
            .refresh(
                request.clone(),
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await;
        let mut request = match refreshed {
            Ok(refreshed) => refreshed.request,
            // The secret in use, if any: with none the session logged in without one, and so does its client.
            Err(ConnectError::Keyring(KeyringError::SecretNotStored { .. })) => request,
            Err(error) => return Err(error),
        };
        if let RequestTarget::Network { ssh, .. } = &mut request.target {
            *ssh = tunnel;
        }
        Ok(request)
    }

    // The TLS the connection asked for; None for a file.
    pub fn tls_config(&self) -> Option<&TlsConfig> {
        match &self.origin.request.target {
            RequestTarget::Network { tls, .. } => Some(tls),
            RequestTarget::File(_) => None,
        }
    }

    /// The SSH tunnel the connection was made through, if any.
    pub fn ssh_config(&self) -> Option<&tablepro_ssh::SshConfig> {
        self.ssh.as_ref()
    }

    // The SSH session the current connection runs through, for a client the app relays to the server (core ADR 0143).
    // None when direct, while the session is not online, and once it shut down: a reconnect can start while the old
    // SSH session still opens channels, and what opened one then would end with the replacement.
    pub fn ssh_tunnel(&self) -> Option<Arc<dyn crate::connect::SshTunnel>> {
        if !self.health.borrow().is_online() {
            return None;
        }
        self.link.lease().and_then(|lease| lease.ssh_tunnel())
    }

    // As ssh_tunnel, but also while the database is away: a shell ends with its SSH session, not with the connection.
    pub(crate) fn shell_tunnel(&self) -> Option<Arc<dyn crate::connect::SshTunnel>> {
        self.link.lease().and_then(|lease| lease.ssh_tunnel())
    }

    pub fn runner(&self) -> &OperationRunner {
        &self.runner
    }

    pub fn tasks(&self) -> &Tasks {
        &self.tasks
    }

    pub async fn run<T, F, Fut>(&self, kind: OperationKind, op: F) -> Result<T, OperationError>
    where
        F: Fn(ConnectionLease, CallOptions) -> Fut + Send + Sync,
        Fut: Future<Output = Result<T, OperationError>> + Send,
        T: Send,
    {
        self.runner.run_cancellable(kind, &CancellationToken::new(), op).await
    }

    pub async fn run_cancellable<T, F, Fut>(
        &self,
        kind: OperationKind,
        cancel: &CancellationToken,
        op: F,
    ) -> Result<T, OperationError>
    where
        F: Fn(ConnectionLease, CallOptions) -> Fut + Send + Sync,
        Fut: Future<Output = Result<T, OperationError>> + Send,
        T: Send,
    {
        self.runner.run_cancellable(kind, cancel, op).await
    }

    /// Open an editor tab's own connection from the current one.
    ///
    /// Opening is idempotent, so it runs as a replayable read: a tab
    /// opened just as the link was replaced gets a session on the new
    /// connection instead of an error. The session outlives any later
    /// replacement; the tab closes it.
    pub async fn open_editor_session(
        &self,
        options: EditorSessionOptions,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, OperationError> {
        self.runner
            .run_cancellable(OperationKind::Metadata, cancel, |lease, call| {
                let options = options.clone();
                async move {
                    lease
                        .open_editor_session(options, call.cancel().clone())
                        .await
                        .map(ByteLimitedEditor::wrap)
                        .map_err(OperationError::from)
                }
            })
            .await
    }

    /// Stop every operation, take the connection and close it under the
    /// close deadline. A second call finds nothing to close.
    pub fn begin_shutdown(&self) -> TaskResult<CloseReport> {
        self.cancel.cancel();
        let retired = self.link.take();
        let close_timeout = self.close_timeout;
        self.tasks.spawn_task(async move {
            match retired {
                Some(retired) => retired.close(close_timeout).await,
                None => CloseReport::AlreadyClosed,
            }
        })
    }

    pub fn is_shut_down(&self) -> bool {
        self.link.is_taken()
    }

    // A port on 127.0.0.1 for one client in a terminal, carried through the SSH tunnel the session's connection has
    // at each connection the client opens (core ADR 0142).
    pub fn open_client_relay(&self, peer: RelayPeer) -> Result<ClientRelay, ClientRelayError> {
        if self.is_shut_down() {
            return Err(ClientRelayError::Closed);
        }
        // Read-Only gives a client no path to the server, and a session never leaves it in place.
        if self.read_only() || self.safe_mode().blocks_writes() {
            return Err(ClientRelayError::ReadOnly);
        }
        if self.ssh.is_none() {
            return Err(ClientRelayError::NoTunnel);
        }
        ClientRelay::start(self.link.clone(), self.cancel.child_token(), peer, &self.tasks)
    }

    /// Fires once the session begins to shut down, for work outside its
    /// runner, such as an editor session of its own, that has to stop
    /// with it.
    pub fn shutdown_signal(&self) -> CancellationToken {
        self.cancel.child_token()
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.metadata.id)
            .field("name", &self.metadata.name)
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Weak;

    use secrecy::{ExposeSecret, SecretString};
    use tablepro_core::column::{ColumnType, ResultColumn};
    use tablepro_core::credentials::{PromptReply, SecretError, SecretKind, SecretVault};
    use tablepro_core::value::Value;
    use tablepro_core::{
        AiPolicy, AuthMode, ByteLimit, Credentials, DriverError, ExternalAccess, LivenessPolicy, NetworkOptions,
        ResultBatch, ResultEvent, ResultSink, RunEnd, RunOptions, SinkFlow, TlsConfig, Truncation, UserSql,
    };
    use tablepro_storage::{KeyringCredentials, SavedConnection};
    use tablepro_test_support::{
        CallCounters, CloseBehaviour, ConnectionScript, FakeConnection, FakeEditorSession, FakeGrammarDialect,
        FakePrompter, FakeReply, FakeRun, FakeSecretVault, Replies,
    };

    use super::*;
    use crate::fakes::{FakeConnector, FakeCredentialSource, FakeEstablish};
    use crate::operation::DefaultDeadlines;
    use crate::test_support::paused_tasks;

    fn deps(credentials: Arc<FakeCredentialSource>) -> SessionDeps {
        SessionDeps {
            connector: Arc::new(FakeConnector::new([])),
            credentials,
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: paused_tasks(),
            prompter: None,
        }
    }

    fn start(script: ConnectionScript) -> (Arc<Session>, Arc<FakeConnection>) {
        let (pending, connection) = FakeConnector::pending_session(FakeConnector::request().unwrap(), script);
        (
            Session::start(pending, deps(Arc::new(FakeCredentialSource::new()))),
            connection,
        )
    }

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    fn start_at(
        host: &str,
        probe: Result<(), DriverError>,
        replies: impl IntoIterator<Item = FakeEstablish>,
    ) -> (Arc<Session>, Arc<FakeConnection>, Arc<FakeConnector>) {
        let request = FakeConnector::network_request(host, 5432).unwrap();
        start_request(request, probe, replies)
    }

    fn start_request(
        request: ConnectRequest,
        probe: Result<(), DriverError>,
        replies: impl IntoIterator<Item = FakeEstablish>,
    ) -> (Arc<Session>, Arc<FakeConnection>, Arc<FakeConnector>) {
        let mut script = ConnectionScript::default();
        script.probe.always(match probe {
            Ok(()) => FakeReply::ok(()),
            Err(error) => FakeReply::err(error),
        });
        let (pending, connection) = FakeConnector::pending_session(request, script);
        let connector = Arc::new(FakeConnector::new(replies));
        let session = Session::start(
            pending,
            SessionDeps {
                connector: connector.clone(),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        (session, connection, connector)
    }

    fn lost() -> DriverError {
        DriverError::ConnectionLost {
            during: tablepro_core::LossPhase::Idle,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_checked_connection_that_answers_is_left_as_it_is() {
        let (session, connection, connector) = start_at("db.example.com", Ok(()), []);

        session.check_connection();
        settle().await;

        assert_eq!(CallCounters::get(&connection.counters().probe), 1, "nothing was asked");
        assert!(connector.calls().is_empty(), "a healthy session was dialled again");
        assert_eq!(session.link_generation(), LinkGeneration::FIRST);
        assert_eq!(*session.health().borrow(), SessionHealth::Online);
        assert!(!connection.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn a_checked_connection_that_is_gone_is_dialled_again_before_the_next_probe() {
        let (session, _, connector) = start_at(
            "db.example.com",
            Err(lost()),
            [FakeEstablish::Connect(ConnectionScript::default())],
        );
        let checked_at = tokio::time::Instant::now();

        session.check_connection();
        session
            .link_changes()
            .wait_for(|generation| *generation != LinkGeneration::FIRST)
            .await
            .unwrap();

        assert_eq!(connector.calls().len(), 1);
        assert!(checked_at.elapsed() < crate::health::HealthPolicy::PROBE_INTERVAL);
        assert_eq!(*session.health().borrow(), SessionHealth::Online);
    }

    #[tokio::test(start_paused = true)]
    async fn a_check_does_not_wake_a_server_that_suspends() {
        let (session, connection, connector) = start_at("ep-cool.us-east-2.aws.neon.tech", Ok(()), []);

        session.check_connection();
        settle().await;

        assert_eq!(CallCounters::get(&connection.counters().probe), 0);
        assert!(connector.calls().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_session_waits_while_the_network_is_away_and_dials_once_it_is_back() {
        let (session, _, connector) = start_at(
            "db.example.com",
            Ok(()),
            [FakeEstablish::Connect(ConnectionScript::default())],
        );

        session.report_reachability(Reachability::Unreachable);
        settle().await;
        assert_eq!(
            *session.health().borrow(),
            SessionHealth::Online,
            "a live session was dropped"
        );
        session.signal(MonitorSignal::ConnectionLost {
            generation: session.link_generation(),
        });
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(*session.health().borrow(), SessionHealth::Offline);
        assert!(connector.calls().is_empty(), "dialled with no network");

        let back_at = tokio::time::Instant::now();
        session.report_reachability(Reachability::Reachable);
        settle().await;

        let dialled: Vec<_> = connector.calls().iter().map(|call| call.at).collect();
        assert_eq!(dialled, [back_at], "waited for its own recheck");
        assert_eq!(*session.health().borrow(), SessionHealth::Online);
    }

    // No check of one host answers for these, but a device without a network reaches none of their servers.
    #[tokio::test(start_paused = true)]
    async fn a_seed_list_and_a_replica_set_wait_for_the_network_too() {
        let seed_list = NetworkOptions {
            dns_seed_list: true,
            ..NetworkOptions::default()
        };
        let replica_set = NetworkOptions {
            replica_set: Some("rs0".to_owned()),
            ..NetworkOptions::default()
        };
        let further_member = NetworkOptions {
            more_hosts: vec!["mongo2.example.com:27018".to_owned()],
            ..NetworkOptions::default()
        };
        let cases = [
            ("cluster0.example.mongodb.net", seed_list, SessionHealth::Offline),
            ("mongo1.example.com", replica_set.clone(), SessionHealth::Offline),
            ("localhost", further_member, SessionHealth::Offline),
            ("localhost", replica_set, SessionHealth::Online),
        ];

        for (host, given, waited) in cases {
            let mut request = FakeConnector::network_request(host, 27017).unwrap();
            let RequestTarget::Network { options, .. } = &mut request.target else {
                panic!("a network target");
            };
            *options = given;
            let case = format!("{host} {options:?}");
            let (session, _, _) = start_request(request, Ok(()), [FakeEstablish::Connect(ConnectionScript::default())]);

            session.report_reachability(Reachability::Unreachable);
            session.signal(MonitorSignal::ConnectionLost {
                generation: session.link_generation(),
            });
            settle().await;

            assert_eq!(*session.health().borrow(), waited, "{case}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_that_needs_no_network_is_never_told_it_is_offline() {
        let (session, _) = start(ConnectionScript::default());
        assert!(session.reachability().is_local());

        session.report_reachability(Reachability::Unreachable);
        session.signal(MonitorSignal::ConnectionLost {
            generation: session.link_generation(),
        });
        settle().await;

        assert_ne!(*session.health().borrow(), SessionHealth::Offline);
    }

    #[tokio::test(start_paused = true)]
    async fn begin_shutdown_closes_once_then_already_closed() {
        let (session, connection) = start(ConnectionScript::default());

        let first = session.begin_shutdown().await.unwrap();
        let second = session.begin_shutdown().await.unwrap();

        assert_eq!(first, CloseReport::Closed);
        assert_eq!(second, CloseReport::AlreadyClosed);
        assert_eq!(CallCounters::get(&connection.counters().close), 1);
        assert!(session.is_shut_down());
        let after = session.run(OperationKind::Page, |_, _| async { Ok(()) }).await;
        assert_eq!(after, Err(OperationError::Closed));
        assert!(session.current_dialect().is_none());
        assert!(session.server_info().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_tunnel_of_the_current_connection_is_handed_out_until_shutdown() {
        let tunnel = crate::fakes::FakeTunnel::to(tablepro_core::NetworkEndpoint::new("127.0.0.1", 9).unwrap());
        let (pending, _) = FakeConnector::pending_session_through(
            FakeConnector::request().unwrap(),
            ConnectionScript::default(),
            Some(tunnel.clone()),
        );
        let tunnelled = Session::start(pending, deps(Arc::new(FakeCredentialSource::new())));
        let (direct, _) = start(ConnectionScript::default());

        let handed = tunnelled.ssh_tunnel().map(|handed| Arc::as_ptr(&handed).cast::<()>());

        assert_eq!(handed, Some(Arc::as_ptr(&tunnel).cast::<()>()));
        assert!(direct.ssh_tunnel().is_none());
        tunnelled.begin_shutdown().await.unwrap();
        assert!(tunnelled.ssh_tunnel().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_reconnect_hands_out_no_tunnel_while_the_old_one_still_opens_channels() {
        let tunnel = crate::fakes::FakeTunnel::to(tablepro_core::NetworkEndpoint::new("127.0.0.1", 9).unwrap());
        let (pending, _) = FakeConnector::pending_session_through(
            FakeConnector::request().unwrap(),
            ConnectionScript::default(),
            Some(tunnel.clone()),
        );
        let session = Session::start(
            pending,
            SessionDeps {
                connector: Arc::new(FakeConnector::new([]).always(FakeEstablish::UntilCancelled)),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        let mut health = session.health();

        session.signal(MonitorSignal::RetryNow);
        health
            .wait_for(|health| matches!(health, SessionHealth::Reconnecting { .. }))
            .await
            .unwrap();

        assert!(
            session.ssh_tunnel().is_none(),
            "a reconnect handed out the old SSH session"
        );
        assert_eq!(tunnel.forwards(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn hanging_close_reports_abandoned_at_close_timeout() {
        let (session, _) = start(ConnectionScript {
            close: CloseBehaviour::Hang,
            ..ConnectionScript::default()
        });
        let started = tokio::time::Instant::now();

        let report = session.begin_shutdown().await.unwrap();

        assert_eq!(report, CloseReport::Abandoned);
        assert_eq!(started.elapsed(), LivenessPolicy::DESKTOP.close_timeout);
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_last_arc_ends_monitor() {
        let credentials = Arc::new(FakeCredentialSource::new());
        let (pending, connection) =
            FakeConnector::pending_session(FakeConnector::request().unwrap(), ConnectionScript::default());
        let session = Session::start(pending, deps(credentials.clone()));
        let weak: Weak<Session> = Arc::downgrade(&session);
        let mut health = session.health();
        // The test's, the monitor's, and the session's own for its siblings.
        assert_eq!(Arc::strong_count(&credentials), 3, "the monitor holds no plan");

        drop(session);
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }

        assert!(weak.upgrade().is_none());
        assert_eq!(Arc::strong_count(&credentials), 1, "the monitor outlived its session");
        assert!(health.changed().await.is_err(), "the health sender is still alive");
        assert_eq!(
            CallCounters::get(&connection.counters().close),
            0,
            "dropping is not closing; that is begin_shutdown's job"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn session_start_without_entered_runtime() {
        let mut script = ConnectionScript::default();
        script.count_rows.always(FakeReply::ok(7));
        let (pending, _) = FakeConnector::pending_session(FakeConnector::request().unwrap(), script);
        let deps = deps(Arc::new(FakeCredentialSource::new()));

        // A plain thread has no runtime entered, like the GTK thread.
        let session = std::thread::spawn(move || Session::start(pending, deps))
            .join()
            .unwrap();

        let count = session
            .run(OperationKind::Count, |lease, options| async move {
                let statement = tablepro_core::statement::StatementBuilder::new().finish();
                Ok(lease.count_rows(&statement, options).await?)
            })
            .await
            .unwrap();
        assert_eq!(count, 7);
    }

    /// A window following a query tab to another database opens a sibling
    /// session there: the same server and user, the other database, the
    /// stored secret and no prompt.
    #[tokio::test(start_paused = true)]
    async fn a_sibling_session_opens_in_another_database() {
        let connector = FakeConnector::new([]).always(FakeEstablish::Connect(ConnectionScript::default()));
        let mut request = FakeConnector::network_request("db.example", 5432).unwrap();
        if let RequestTarget::Network { database, .. } = &mut request.target {
            *database = Some("shop".to_owned());
        }
        let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
        let session = Session::start(
            pending,
            SessionDeps {
                connector: Arc::new(connector.clone()),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );

        assert!(session.set_safe_mode(SafeModeLevel::Alert));

        let sibling = session
            .open_in_database("analytics", CancellationToken::new())
            .await
            .expect("a session in analytics");

        assert_eq!(
            sibling.safe_mode(),
            SafeModeLevel::Alert,
            "the sibling dropped the level"
        );
        assert_eq!(session.database(), Some("shop"));
        assert_eq!(sibling.database(), Some("analytics"));
        let call = connector.calls().pop().expect("an attempt");
        assert!(!call.attended, "the sibling asked for a secret");
        assert_eq!(call.request.metadata.id, session.id(), "another connection's request");
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_has_no_other_database_to_open() {
        let (session, _) = start(ConnectionScript::default());

        let refused = session.open_in_database("analytics", CancellationToken::new()).await;

        assert!(matches!(
            refused,
            Err(ConnectError::Driver(DriverError::Unsupported {
                feature: UnsupportedFeature::NetworkConnection
            }))
        ));
    }

    fn saved_for(request: &ConnectRequest) -> SavedConnection {
        SavedConnection {
            id: request.metadata.id,
            name: "Prod".to_owned(),
            driver_id: "fake".to_owned(),
            host: "db.example".to_owned(),
            port: 5432,
            database: "shop".to_owned(),
            username: "app".to_owned(),
            tls: TlsConfig::disabled(),
            safe_mode: SafeModeLevel::Silent,
            external_access: ExternalAccess::ReadOnly,
            ai_policy: AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    // A session over the keyring, whose prompter would answer "typed" if anything asked it.
    async fn keyring_session(stored: Option<&str>, in_use: &str) -> (Arc<Session>, Arc<FakePrompter>) {
        let mut request = FakeConnector::network_request("db.example", 5432).unwrap();
        if let RequestTarget::Network {
            credentials: Credentials::Password { password, .. },
            database,
            ..
        } = &mut request.target
        {
            *password = SecretString::from(in_use);
            *database = Some("shop".to_owned());
        }
        let vault = Arc::new(FakeSecretVault::new());
        if let Some(stored) = stored {
            vault
                .store(
                    request.metadata.id,
                    SecretKind::DatabasePassword,
                    &SecretString::from(stored),
                    "label",
                )
                .await
                .unwrap();
        }
        let credentials = KeyringCredentials::for_saved(vault, &saved_for(&request));
        let prompter = Arc::new(FakePrompter::new([PromptReply::Submitted {
            values: vec![SecretString::from("typed")],
            remember: false,
        }]));
        let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
        let session = Session::start(
            pending,
            SessionDeps {
                credentials: Arc::new(credentials),
                prompter: Some(prompter.clone()),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        (session, prompter)
    }

    fn password(request: &ConnectRequest) -> String {
        let RequestTarget::Network {
            credentials: Credentials::Password { password, .. },
            ..
        } = &request.target
        else {
            panic!("expected a network target with a password");
        };
        password.expose_secret().to_owned()
    }

    #[tokio::test(start_paused = true)]
    async fn the_client_request_carries_the_stored_secret() {
        let (session, prompter) = keyring_session(Some("stored"), "at-connect").await;

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "stored");
        assert_eq!(request.metadata.id, session.id());
        let RequestTarget::Network { database, .. } = &request.target else {
            panic!("expected a network target");
        };
        assert_eq!(database.as_deref(), Some("shop"));
        assert!(
            prompter.requests().is_empty(),
            "the client's request asked for a secret"
        );
    }

    // Its client goes through the tunnel that is up, so a keyring that lost the SSH secret costs it nothing.
    #[tokio::test(start_paused = true)]
    async fn the_client_request_reads_no_ssh_secret_and_keeps_the_tunnel() {
        let mut request = with_password(
            &FakeConnector::network_request("db.example", 5432).unwrap(),
            "at-connect",
        );
        if let RequestTarget::Network { ssh, .. } = &mut request.target {
            *ssh = Some(tablepro_ssh::SshConfig {
                destination: tablepro_ssh::SshDestination::new("bastion.example.com", None, None).unwrap(),
                jump_hosts: Vec::new(),
                auth: tablepro_ssh::SshAuth::Password {
                    password: SecretString::from("ssh"),
                },
            });
        }
        let id = request.metadata.id;
        let vault = Arc::new(FakeSecretVault::new());
        vault
            .store(id, SecretKind::DatabasePassword, &SecretString::from("stored"), "label")
            .await
            .unwrap();
        let credentials = KeyringCredentials::for_saved(vault.clone(), &saved_for(&request));
        let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
        let session = Session::start(
            pending,
            SessionDeps {
                credentials: Arc::new(credentials),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "stored");
        assert!(matches!(&request.target, RequestTarget::Network { ssh: Some(_), .. }));
        assert!(
            !vault
                .calls()
                .contains(&tablepro_test_support::Call::Load(id, SecretKind::SshPassword)),
            "the client's request read the SSH password"
        );
    }

    // Each refresh swaps in the next request it holds, as a reconnect that lands while the keyring is read would.
    #[derive(Default)]
    struct SwappingKeyring {
        latest: std::sync::OnceLock<Arc<Mutex<LatestRequest>>>,
        swaps: Mutex<Vec<ConnectRequest>>,
        refreshes: std::sync::atomic::AtomicUsize,
    }

    impl SwappingKeyring {
        fn arm(&self, session: &Session, passwords: &[&str]) {
            let _ = self.latest.set(session.latest_request.clone());
            let base = session.current_request();
            *self.swaps.lock().unwrap() = passwords
                .iter()
                .rev()
                .map(|secret| with_password(&base, secret))
                .collect();
        }

        fn refreshes(&self) -> usize {
            self.refreshes.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl crate::connect::CredentialSource for SwappingKeyring {
        fn refresh(
            &self,
            request: ConnectRequest,
            _interaction: CredentialInteraction,
            _demand: CredentialDemand,
        ) -> futures::future::BoxFuture<'static, Result<crate::connect::RefreshedRequest, ConnectError>> {
            self.refreshes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let swap = self.swaps.lock().unwrap().pop();
            if let (Some(latest), Some(swap)) = (self.latest.get(), swap) {
                latest.lock().unwrap().replace(swap);
            }
            Box::pin(async move { Ok(crate::connect::RefreshedRequest::unchanged(request)) })
        }
    }

    fn with_password(request: &ConnectRequest, secret: &str) -> ConnectRequest {
        let mut request = request.clone();
        if let RequestTarget::Network {
            credentials: Credentials::Password { password, .. },
            ..
        } = &mut request.target
        {
            *password = SecretString::from(secret);
        }
        request
    }

    fn swapping_session() -> (Arc<Session>, Arc<SwappingKeyring>) {
        let request = with_password(
            &FakeConnector::network_request("db.example", 5432).unwrap(),
            "at-connect",
        );
        let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
        let keyring = Arc::new(SwappingKeyring::default());
        let session = Session::start(
            pending,
            SessionDeps {
                credentials: keyring.clone(),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        (session, keyring)
    }

    #[tokio::test(start_paused = true)]
    async fn a_reconnect_during_the_client_s_refresh_has_it_refresh_again_from_the_new_request() {
        let (session, keyring) = swapping_session();
        keyring.arm(&session, &["after-reconnect"]);
        let before = keyring.refreshes();

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "after-reconnect");
        assert_eq!(keyring.refreshes() - before, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_replaced_during_every_refresh_gives_the_third_answer() {
        let (session, keyring) = swapping_session();
        keyring.arm(&session, &["first", "second", "third", "fourth"]);
        let before = keyring.refreshes();

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "second");
        assert_eq!(keyring.refreshes() - before, 3);
    }

    // The secret stored when the reconnect ran is the one in use after it, even once the keyring no longer holds it.
    #[tokio::test(start_paused = true)]
    async fn after_a_reconnect_the_client_request_carries_the_secret_in_use_now() {
        let mut request = FakeConnector::network_request("db.example", 5432).unwrap();
        if let RequestTarget::Network {
            credentials: Credentials::Password { password, .. },
            ..
        } = &mut request.target
        {
            *password = SecretString::from("at-connect");
        }
        let id = request.metadata.id;
        let vault = Arc::new(FakeSecretVault::new());
        vault
            .store(
                id,
                SecretKind::DatabasePassword,
                &SecretString::from("changed"),
                "label",
            )
            .await
            .unwrap();
        let credentials = KeyringCredentials::for_saved(vault.clone(), &saved_for(&request));
        let mut first = ConnectionScript::default();
        first.probe.always(FakeReply::ok(()));
        let mut again = ConnectionScript::default();
        again.probe.always(FakeReply::ok(()));
        let (pending, _) = FakeConnector::pending_session(request, first);
        let session = Session::start(
            pending,
            SessionDeps {
                connector: Arc::new(FakeConnector::new([FakeEstablish::Connect(again)])),
                credentials: Arc::new(credentials),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        session.signal(MonitorSignal::ConnectionLost {
            generation: LinkGeneration::FIRST,
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(session.link_changes().borrow().get(), 1);
        vault.delete_kind(id, SecretKind::DatabasePassword).await.unwrap();

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "changed");
    }

    #[tokio::test(start_paused = true)]
    async fn with_no_stored_secret_the_client_request_has_none_and_nobody_is_asked() {
        let (session, prompter) = keyring_session(None, "").await;

        let request = session.client_request().await.expect("the client's request");

        assert_eq!(password(&request), "");
        assert!(
            prompter.requests().is_empty(),
            "the client's request asked for a secret"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_keyring_that_cannot_be_read_refuses_the_client_request_unattended() {
        let credentials = Arc::new(FakeCredentialSource::new());
        let locked = ConnectError::Keyring(KeyringError::Secret {
            kind: SecretKind::DatabasePassword,
            error: SecretError::Locked,
        });
        credentials.fail_next(locked.clone());
        let (pending, _) = FakeConnector::pending_session(
            FakeConnector::network_request("db.example", 5432).unwrap(),
            ConnectionScript::default(),
        );
        let session = Session::start(pending, deps(credentials.clone()));

        let refused = session.client_request().await;

        assert_eq!(refused.map(|request| request.metadata.id), Err(locked));
        assert_eq!(credentials.refreshes(), [false], "the refresh could have prompted");
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_s_client_request_is_its_own_request() {
        let credentials = Arc::new(FakeCredentialSource::new());
        let (pending, _) =
            FakeConnector::pending_session(FakeConnector::request().unwrap(), ConnectionScript::default());
        let session = Session::start(pending, deps(credentials.clone()));

        let request = session.client_request().await.expect("the file's request");

        let RequestTarget::File(endpoint) = &request.target else {
            panic!("expected a file target");
        };
        assert_eq!(endpoint.path(), tablepro_test_support::fake_db_path());
        assert_eq!(request.metadata.id, session.id());
        assert!(credentials.refreshes().is_empty(), "a file has no secret to read");
    }

    #[tokio::test(start_paused = true)]
    async fn read_only_and_dialect_follow_the_current_connection() {
        let (session, _) = start(ConnectionScript {
            read_only: true,
            ..ConnectionScript::default()
        });

        assert!(session.read_only());
        assert_eq!(session.safe_mode(), SafeModeLevel::ReadOnly);
        assert!(!session.set_safe_mode(SafeModeLevel::Alert));
        assert_eq!(session.safe_mode(), SafeModeLevel::ReadOnly);
        assert!(session.current_dialect().is_some());
        assert_eq!(session.reachability(), ReachabilityTarget::Local);
        assert_eq!(*session.link_changes().borrow(), LinkGeneration::FIRST);
        assert_eq!(session.metadata().name, "Fake");
    }

    #[tokio::test(start_paused = true)]
    async fn the_grammar_is_the_connection_dialects() {
        let (session, _) = start(ConnectionScript {
            dialect: Arc::new(FakeGrammarDialect(SqlGrammar::StarRocks)),
            ..ConnectionScript::default()
        });
        assert_eq!(session.grammar(), SqlGrammar::StarRocks);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_says_that_its_record_s_preferred_opened_without_tls() {
        for tls_not_used in [true, false] {
            let request = ConnectRequest {
                tls_not_used,
                ..FakeConnector::request().unwrap()
            };
            let (session, _, _) = start_request(request, Ok(()), []);

            assert_eq!(
                session.warnings().contains(&ConnectionWarning::TlsNotUsed),
                tls_not_used
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_server_info_follows_a_reconnect() {
        let mut first = ConnectionScript::default();
        first.probe.always(FakeReply::ok(()));
        let mut upgraded = ConnectionScript {
            server_info: ServerInfo::new("Fake", "2.0 (build 7)", 2, 0, 0).with_release("2.0"),
            ..ConnectionScript::default()
        };
        upgraded.probe.always(FakeReply::ok(()));
        let connector = FakeConnector::new([FakeEstablish::Connect(upgraded)]);
        let (pending, _) = FakeConnector::pending_session(FakeConnector::request().unwrap(), first);
        let session = Session::start(
            pending,
            SessionDeps {
                connector: Arc::new(connector),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        let before = session.server_info().unwrap();

        session.signal(MonitorSignal::ConnectionLost {
            generation: LinkGeneration::FIRST,
        });
        tokio::time::sleep(Duration::from_secs(1)).await;

        assert_eq!(before.release, "1.0");
        assert_eq!(session.link_changes().borrow().get(), 1);
        let after = session.server_info().unwrap();
        assert_eq!(after.release, "2.0");
        assert_eq!(after.report(), Some("2.0 (build 7)"));
    }

    #[tokio::test(start_paused = true)]
    async fn the_default_database_is_the_current_connection_s_until_shutdown() {
        let mut first = ConnectionScript {
            default_database: Some("sales".to_owned()),
            ..ConnectionScript::default()
        };
        first.probe.always(FakeReply::ok(()));
        let mut picked_again = ConnectionScript {
            default_database: Some("audit".to_owned()),
            ..ConnectionScript::default()
        };
        picked_again.probe.always(FakeReply::ok(()));
        let connector = FakeConnector::new([FakeEstablish::Connect(picked_again)]);
        let (pending, _) = FakeConnector::pending_session(FakeConnector::request().unwrap(), first);
        let session = Session::start(
            pending,
            SessionDeps {
                connector: Arc::new(connector),
                ..deps(Arc::new(FakeCredentialSource::new()))
            },
        );
        assert_eq!(session.default_database().as_deref(), Some("sales"));

        session.signal(MonitorSignal::ConnectionLost {
            generation: LinkGeneration::FIRST,
        });
        tokio::time::sleep(Duration::from_secs(1)).await;

        assert_eq!(session.default_database().as_deref(), Some("audit"));
        session.begin_shutdown().await.unwrap();
        assert_eq!(session.default_database(), None);
        let (plain, _) = start(ConnectionScript::default());
        assert_eq!(plain.default_database(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_writable_connection_moves_between_the_levels_that_write() {
        let (session, _) = start(ConnectionScript::default());

        assert_eq!(session.safe_mode(), SafeModeLevel::Silent);
        assert!(session.set_safe_mode(SafeModeLevel::Alert));
        assert_eq!(session.safe_mode(), SafeModeLevel::Alert);
        assert!(!session.set_safe_mode(SafeModeLevel::ReadOnly));
        assert_eq!(session.safe_mode(), SafeModeLevel::Alert);
    }

    #[tokio::test(start_paused = true)]
    async fn open_editor_session_leases_the_current_connection() {
        let editor: Arc<dyn EditorSession> = Arc::new(FakeEditorSession::new(Replies::default()));
        let mut script = ConnectionScript::default();
        script.open_editor_session.once(FakeReply::ok(editor.clone()));
        script
            .open_editor_session
            .always(FakeReply::err(DriverError::server("one per test")));
        let (session, connection) = start(script);

        let opened = session
            .open_editor_session(EditorSessionOptions::default(), &CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(opened.id(), editor.id());
        assert_eq!(CallCounters::get(&connection.counters().open_editor_session), 1);
    }

    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Vec<ResultEvent>>>);

    #[async_trait::async_trait]
    impl ResultSink for Seen {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.lock().unwrap().push(event);
            SinkFlow::Continue
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_opened_editor_session_keeps_the_runs_byte_limit() {
        let wide = |mark: &str| vec![Value::Text(mark.repeat(1_000))];
        let columns: Arc<[ResultColumn]> = vec![ResultColumn::new("blob", ColumnType::untyped_text(""))].into();
        let mut runs = Replies::default();
        runs.always(FakeRun::completed(vec![
            ResultEvent::ResultSetStarted { columns },
            ResultEvent::Rows(ResultBatch::from_rows(vec![wide("a"), wide("b"), wide("c")])),
            ResultEvent::ResultSetFinished {
                retained: 3,
                total_rows: Some(3),
                truncation: Truncation::Complete,
            },
        ]));
        let editor: Arc<dyn EditorSession> = Arc::new(FakeEditorSession::new(runs));
        let mut script = ConnectionScript::default();
        script.open_editor_session.once(FakeReply::ok(editor));
        let (session, _) = start(script);
        let opened = session
            .open_editor_session(EditorSessionOptions::default(), &CancellationToken::new())
            .await
            .unwrap();
        let seen = Seen::default();
        let limit = ByteLimit::new(1_500).unwrap();

        let summary = opened
            .run(
                UserSql::new("SELECT blob"),
                RunOptions::new(CancellationToken::new()).with_byte_limit(limit),
                Box::new(seen.clone()),
            )
            .await
            .unwrap();

        assert_eq!(summary.end, RunEnd::Completed);
        let events = seen.0.lock().unwrap().clone();
        assert_eq!(
            events[1],
            ResultEvent::Rows(ResultBatch::from_rows(vec![wide("a"), wide("b")]))
        );
        assert_eq!(events[2], ResultEvent::ByteLimitReached { retained: 2 });
        assert_eq!(
            events[3],
            ResultEvent::ResultSetFinished {
                retained: 2,
                total_rows: Some(3),
                truncation: Truncation::ByteLimit,
            }
        );
    }
}
