use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{InboundForeignKey, OutboundForeignKey, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::keyspace::{KeyListing, KeyPage, KeyScan, KeyWindow};
use tablepro_core::meta::{IndexInfo, ObjectInfo, ObjectScope, RowIdentity, SchemaInfo, TableEstimate, TableRef};
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, CallResource, CommitResolution, CommitToken, Connection, DriverError, EditorSession,
    EditorSessionOptions, EngineStop, ForeignKeyInfo, LinkState, LinkWatch, LoginTimeout, LossPhase, OwnedCalls,
    ReadStatement, ResultSink, RowLimit, ServerInfo, StopDelivery, StopReason, StopRequest, StreamSummary,
    TimeoutPhase, UnsupportedFeature, WorkspaceSettings, WriteBatch, WriteReport,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::client::KafkaClient;
use crate::dialect::KafkaDialect;
use crate::endpoint::KafkaEndpoint;
use crate::{message_read, topic_list};

/// A workspace's connection to one Kafka cluster: one rskafka client,
/// which multiplexes its broker connections, behind the sidebar's topic
/// listing and every message read.
pub(crate) struct KafkaConnection {
    endpoint: Arc<KafkaEndpoint>,
    client: Arc<KafkaClient>,
    calls: OwnedCalls,
    settings: WorkspaceSettings,
    server: ServerInfo,
    dialect: Arc<KafkaDialect>,
    link: LinkWatch,
    closed: AtomicBool,
}

fn no_tables<T>() -> Result<T, DriverError> {
    Err(DriverError::Unsupported {
        feature: UnsupportedFeature::Tables,
    })
}

impl KafkaConnection {
    pub(crate) fn new(endpoint: Arc<KafkaEndpoint>, client: KafkaClient, settings: WorkspaceSettings) -> Self {
        let grace = endpoint.liveness().cancel_grace;
        Self {
            endpoint,
            client: Arc::new(client),
            calls: OwnedCalls::new(grace),
            settings,
            server: crate::server_version::server_info(),
            dialect: Arc::new(KafkaDialect),
            link: LinkWatch::new(),
            closed: AtomicBool::new(false),
        }
    }

    fn ensure_open(&self) -> Result<(), DriverError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        }
        Ok(())
    }

    /// Run one workspace read on the shared client, on a task that
    /// outlives the caller. Each read is bounded (a metadata round trip or
    /// a fetch of one window), so its stop travels with the work: nothing
    /// a late stop could reach is left running on the broker.
    async fn read<T, W, Fut>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(Arc<KafkaClient>, StopRequest) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, DriverError>> + Send + 'static,
    {
        self.ensure_open()?;
        let call = ClientCall::new(self.client.clone());
        let outcome = self
            .calls
            .run_read(options, call, Arc::new(BoundedRead), move |call, request| async move {
                let result = work(call.client(), request).await;
                (call, result)
            })
            .await;
        self.settle(outcome).await
    }

    /// Decide whether a failed call means the cluster is gone: a metadata
    /// read of its own answers within the cancel grace, or the route is
    /// gone.
    async fn settle<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        let error = match outcome {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        if !error.suspects_link(LoginTimeout::SaysNothing) {
            return Err(error);
        }
        let checked = self.check(self.endpoint.liveness().cancel_grace).await;
        if !checked.is_err_and(|failure| failure.means_link_lost()) {
            return Err(error);
        }
        self.link.mark_lost();
        Err(match error {
            DriverError::Timeout { .. } => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
            other => other,
        })
    }

    /// A metadata read, the cheapest round trip that proves the cluster is
    /// reachable. rskafka opens a broker connection for it rather than
    /// waiting on one in use, so the probe never waits behind a read.
    async fn check(&self, bound: Duration) -> Result<(), DriverError> {
        match tokio::time::timeout(bound, self.client.list_topics()).await {
            Ok(outcome) => outcome.map(|_| ()),
            Err(_) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Probe,
                server_cancelled: false,
            }),
        }
    }
}

#[async_trait]
impl Connection for KafkaConnection {
    fn server_info(&self) -> &ServerInfo {
        &self.server
    }

    fn dialect(&self) -> Arc<dyn SqlDialect> {
        self.dialect.clone()
    }

    fn read_only(&self) -> bool {
        self.settings.read_only
    }

    fn link_state(&self) -> LinkState {
        self.link.state()
    }

    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.link.lost()
    }

    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        self.ensure_open()?;
        let deadline = options
            .deadline()
            .unwrap_or_else(|| Instant::now() + self.endpoint.liveness().probe_timeout);
        let bound = deadline.saturating_duration_since(Instant::now());
        let outcome = tokio::select! {
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            outcome = self.check(bound) => outcome,
        };
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.link.mark_lost();
        }
        outcome
    }

    /// A cluster has no schemas: its topics come from `scan_keys`.
    async fn list_schemas(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn list_objects(&self, _scope: &ObjectScope, _options: CallOptions) -> Result<Vec<ObjectInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    /// One cluster, with no numbered databases to switch between.
    async fn list_databases(&self, _options: CallOptions) -> Result<Vec<SchemaInfo>, DriverError> {
        self.ensure_open()?;
        Ok(Vec::new())
    }

    async fn fetch_columns(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<ColumnInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_indexes(&self, _table: &TableRef, _options: CallOptions) -> Result<Vec<IndexInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<ForeignKeyInfo>, DriverError> {
        no_tables()
    }

    async fn fetch_outbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<OutboundForeignKey>, DriverError> {
        no_tables()
    }

    async fn fetch_inbound_foreign_keys(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        no_tables()
    }

    async fn fetch_table_definition(
        &self,
        _table: &TableRef,
        _options: CallOptions,
    ) -> Result<TableDefinition, DriverError> {
        no_tables()
    }

    async fn row_identity(&self, _table: &TableRef, _options: CallOptions) -> Result<RowIdentity, DriverError> {
        no_tables()
    }

    async fn table_estimate(&self, _table: &TableRef, _options: CallOptions) -> Result<TableEstimate, DriverError> {
        no_tables()
    }

    async fn stream_bound(
        &self,
        _statement: &Statement,
        _limit: RowLimit,
        _sink: &mut dyn ResultSink,
        _options: CallOptions,
    ) -> Result<(), DriverError> {
        no_tables()
    }

    async fn count_rows(&self, _statement: &Statement, _options: CallOptions) -> Result<u64, DriverError> {
        no_tables()
    }

    async fn stream_read(
        &self,
        _read: &ReadStatement,
        _sink: Box<dyn ResultSink>,
        _options: CallOptions,
    ) -> Result<StreamSummary, DriverError> {
        no_tables()
    }

    /// Messages are immutable, so the app saves nothing to Kafka.
    async fn write_batch(&self, _batch: &WriteBatch, _options: CallOptions) -> Result<WriteReport, DriverError> {
        no_tables()
    }

    async fn resolve_commit(
        &self,
        _token: &CommitToken,
        _options: CallOptions,
    ) -> Result<CommitResolution, DriverError> {
        self.ensure_open()?;
        Ok(CommitResolution::Unresolvable)
    }

    /// Kafka has no command language. A console (KafkaQL) is a follow-up
    /// that needs the `sql_syntax::kafka` grammar.
    async fn open_editor_session(
        &self,
        _options: EditorSessionOptions,
        _cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::EditorCommand { command: "query" },
        })
    }

    async fn close(&self) -> Result<(), DriverError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.calls.shutdown().await;
        Ok(())
    }

    async fn scan_keys(&self, scan: &KeyScan, options: CallOptions) -> Result<KeyListing, DriverError> {
        let scan = scan.clone();
        self.read(options, move |client, stop| async move {
            topic_list::list_topics(&client, &scan, &stop).await
        })
        .await
    }

    async fn read_key(
        &self,
        key: &str,
        window: &KeyWindow,
        options: CallOptions,
    ) -> Result<Option<KeyPage>, DriverError> {
        let (key, window) = (key.to_owned(), window.clone());
        self.read(options, move |client, stop| async move {
            message_read::read_topic(&client, &key, &window, &stop).await
        })
        .await
    }
}

/// What a read stopped between its bounded round trips reports. Nothing
/// reached the broker that it could still be running, so a deadline is a
/// timeout the broker did not cancel.
pub(crate) fn stopped(stop: &StopRequest) -> DriverError {
    match stop.reason() {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        Some(StopReason::Cancelled | StopReason::Shutdown) | None => DriverError::Cancelled,
    }
}

/// One call's hold on the shared client. The client multiplexes, so there
/// is nothing to return to a pool and nothing to take out of one.
struct ClientCall {
    client: Arc<KafkaClient>,
    abandon: Arc<AtomicBool>,
}

impl ClientCall {
    fn new(client: Arc<KafkaClient>) -> Self {
        Self {
            client,
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    fn client(&self) -> Arc<KafkaClient> {
        self.client.clone()
    }
}

impl CallResource for ClientCall {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    fn discard(self) {}
}

/// A read sends one bounded request at a time and stops between them, so
/// its stop travels with the work: a fetch has no server-side cancel, and
/// the broker runs an abandoned one to its own max wait.
struct BoundedRead;

#[async_trait]
impl EngineStop for BoundedRead {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::InBand
    }

    async fn stop(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn acknowledged(&self, _error: &DriverError) -> bool {
        false
    }
}
