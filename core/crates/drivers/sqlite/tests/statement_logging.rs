//! sqlx logs every statement it runs, values included, and a slow one
//! as a warning. Neither may reach the app's logs from a user's
//! database, so the driver turns both off. The key of an encrypted file
//! reaches no log at any level.
//!
//! This is a test binary of its own because it installs the global
//! subscriber: sqlx logs from the connection's worker thread, which a
//! thread-local subscriber never sees.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[cfg(any(not(target_vendor = "apple"), feature = "sqlcipher"))]
use secrecy::SecretString;
use sqlx::Connection as _;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
#[cfg(any(not(target_vendor = "apple"), feature = "sqlcipher"))]
use tablepro_core::FileKey;
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, DatabaseDriver, FileEndpoint, LivenessPolicy,
    RowLimit, WorkspaceSettings,
};
use tablepro_driver_sqlite::SqliteDriver;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::Subscriber;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

/// Counts events whose target is sqlx's statement logger.
struct QueryEvents(Arc<AtomicUsize>);

/// Not a key any other test in this binary uses, so what holds it came
/// from the one below.
const KEY: &str = "never-in-a-log";

/// Counts events that carry `KEY` in any field.
struct KeyEvents(Arc<AtomicUsize>);

impl<S: Subscriber> Layer<S> for QueryEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl<S: Subscriber> Layer<S> for KeyEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
        let mut found = HoldsKey(false);
        event.record(&mut found);
        if found.0 {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

struct HoldsKey(bool);

impl Visit for HoldsKey {
    fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
        self.0 |= format!("{value:?}").contains(KEY);
    }
}

#[derive(Clone)]
struct Recorded {
    queries: Arc<AtomicUsize>,
    keys: Arc<AtomicUsize>,
}

fn recorded() -> Recorded {
    static RECORDED: OnceLock<Recorded> = OnceLock::new();
    RECORDED
        .get_or_init(|| {
            let recorded = Recorded {
                queries: Arc::new(AtomicUsize::new(0)),
                keys: Arc::new(AtomicUsize::new(0)),
            };
            let subscriber = tracing_subscriber::registry()
                .with(QueryEvents(recorded.queries.clone()))
                .with(KeyEvents(recorded.keys.clone()));
            let _ = tracing::subscriber::set_global_default(subscriber);
            recorded
        })
        .clone()
}

fn options(endpoint: FileEndpoint) -> ConnectOptions {
    ConnectOptions {
        target: ConnectTarget::File(endpoint),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness: LivenessPolicy::DESKTOP,
        environment: ConnectEnvironment::new("test"),
    }
}

/// The key goes to SQLCipher through its C function, so no statement that
/// sqlx or SQLCipher could log ever holds it, whether it opens the file
/// or not.
#[cfg(any(not(target_vendor = "apple"), feature = "sqlcipher"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_event_carries_the_key_of_an_encrypted_file() {
    let keys = recorded().keys;
    tracing::info!(%KEY, "the layer finds a key that is logged");
    assert_eq!(keys.load(Ordering::SeqCst), 1);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("secret.db");
    let given = |key: &str| FileKey::given(SecretString::from(key));

    let created = SqliteDriver
        .connect(
            options(FileEndpoint::create_new(path.clone()).unwrap().with_key(given(KEY))),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    created.close().await.unwrap();
    let written = SqliteDriver
        .connect(
            options(FileEndpoint::open_existing(path.clone()).unwrap().with_key(given(KEY))),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let mut create = StatementBuilder::new();
    create.push_sql("CREATE TABLE notes (body TEXT)");
    let call = CallOptions::new(None, CancellationToken::new());
    written
        .query_bound(&create.finish(), RowLimit::EDITOR_DEFAULT, call)
        .await
        .unwrap();
    written.close().await.unwrap();
    let wrong = format!("{KEY}!");
    let refused = SqliteDriver
        .connect(
            options(FileEndpoint::open_existing(path).unwrap().with_key(given(&wrong))),
            CancellationToken::new(),
        )
        .await
        .err()
        .unwrap();

    assert!(!format!("{refused} {refused:?}").contains(KEY), "{refused:?}");
    assert_eq!(keys.load(Ordering::SeqCst), 1, "an event held the key");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_emits_no_sqlx_query_events() {
    let events = recorded().queries;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("logging.sqlite3");
    let create = SqliteConnectOptions::new().filename(&path).create_if_missing(true);
    SqliteConnection::connect_with(&create)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let connection = SqliteDriver
        .connect(
            options(FileEndpoint::open_existing(path).unwrap()),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let before = events.load(Ordering::SeqCst);

    // Grow the read until one run passes sqlx's one-second slow
    // statement threshold, which is the warning most likely to leak.
    let mut rows: u64 = 1_000_000;
    let longest = loop {
        let mut builder = StatementBuilder::new();
        builder.push_sql(&format!(
            "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < {rows}) SELECT count(*) FROM r"
        ));
        let started = Instant::now();
        connection
            .query_bound(
                &builder.finish(),
                RowLimit::EDITOR_DEFAULT,
                CallOptions::new(Some(Instant::now() + Duration::from_secs(60)), CancellationToken::new()),
            )
            .await
            .unwrap();
        let took = started.elapsed();
        if took >= Duration::from_millis(1200) || rows >= 1_000_000_000 {
            break took;
        }
        rows *= 2;
    };
    connection.close().await.unwrap();

    assert!(
        longest >= Duration::from_millis(1200),
        "the slowest read took only {longest:?}"
    );
    assert_eq!(events.load(Ordering::SeqCst), before, "sqlx logged a statement");
}
