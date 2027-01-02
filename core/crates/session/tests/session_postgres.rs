//! A Session against a real PostgreSQL, directly and through OpenSSH.

#![allow(clippy::disallowed_methods, reason = "a test stops its ssh master with kill")]
#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use secrecy::SecretString;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    BusyReason, CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials,
    DatabaseDriver, DriverError, ErrorCategory, ForeignKeyMode, LivenessPolicy, NetworkEndpoint, NetworkTarget,
    RowLimit, SshFailure, TableRef, TlsConfig, TransportError, Value, WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_postgres::{PgDriver, WORKSPACE_POOL_MAX_SIZE};
use tablepro_net::DirectTcpTransport;
use tablepro_session::connect::{SshTunnel, SshTunnels};
use tablepro_session::reference_lookup::{ReferenceLookup, look_up_references};
use tablepro_session::runtime::Tasks;
use tablepro_session::{
    ConnectRequest, ConnectServices, ConnectionLease, ConnectionMetadata, Connector, DefaultDeadlines, DriverConnector,
    LinkGeneration, MonitorSignal, NoStoredCredentials, OperationError, OperationKind, PendingSession, RequestTarget,
    Session, SessionDeps, SessionHealth,
};
use tablepro_ssh::SshConfig;
#[cfg(unix)]
use tablepro_ssh::{SshAuth, SshDestination, SshRuntimeCell, SshServices};
use tablepro_test_fixtures::{FixtureCredentials, HbaMode, PostgresFixture, PostgresVersion};
#[cfg(unix)]
use tablepro_test_fixtures::{OpenSshFixture, SshAuthVariant, SshKeyPair, TestNetwork};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(60);

/// The test runtime's handle. A test is already inside its runtime, so
/// this is where taking the ambient handle is correct.
#[expect(
    clippy::disallowed_methods,
    reason = "a test runs inside its own runtime; the app passes its Tasks in"
)]
fn tasks() -> Tasks {
    Tasks::new(tokio::runtime::Handle::current())
}

fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

fn password(credentials: &FixtureCredentials) -> Credentials {
    Credentials::Password {
        username: credentials.username.clone(),
        password: SecretString::from(credentials.password.clone()),
    }
}

/// SSH services that run the system client with a private config: no
/// agent and a throwaway known_hosts. The app asks about every host key
/// it does not know, so a test trusts its server's key first.
#[cfg(unix)]
struct IsolatedSsh {
    dir: tempfile::TempDir,
    services: SshServices,
}

#[cfg(unix)]
impl IsolatedSsh {
    async fn trust(&self, sshd: &OpenSshFixture) {
        let key = sshd.host_public_key().await.expect("the server's host key");
        std::fs::write(
            self.dir.path().join("known_hosts"),
            format!("[{}]:{} {key}\n", sshd.host(), sshd.port()),
        )
        .expect("the known_hosts file");
    }
}

#[cfg(unix)]
fn isolated_ssh() -> IsolatedSsh {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let config = dir.path().join("ssh_config");
    std::fs::write(
        &config,
        format!(
            "Host *\n  UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n  IdentityAgent none\n  IdentitiesOnly yes\n",
            dir.path().join("known_hosts").display()
        ),
    )
    .expect("the ssh config");
    let wrapper = dir.path().join("ssh");
    tablepro_test_support::write_executable(
        &wrapper,
        format!("#!/bin/sh\nexec ssh -F '{}' \"$@\"\n", config.display()).as_bytes(),
        0o755,
    )
    .expect("the ssh wrapper");
    // `app/<id>` is left for the runtime to create, as on a host install.
    let runtime = dir.path().join("runtime").join("app").join("app.tablepro.TablePro");
    let services = SshServices {
        runtime: Arc::new(SshRuntimeCell::new(runtime)),
        ssh_program: wrapper,
        ssh_keygen_program: PathBuf::from("ssh-keygen"),
        askpass_program: PathBuf::from("/nonexistent/tablepro-askpass"),
        config_file: None,
    };
    IsolatedSsh { dir, services }
}

fn connector(ssh: Arc<dyn SshTunnels>) -> Arc<DriverConnector> {
    Arc::new(DriverConnector::new(
        ConnectServices {
            environment: ConnectEnvironment::new("test"),
            ssh,
            liveness: LivenessPolicy::DESKTOP,
        },
        Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
    ))
}

#[derive(Debug)]
struct NoSsh;

impl SshTunnels for NoSsh {
    fn open(
        &self,
        _config: &SshConfig,
        _liveness: LivenessPolicy,
        _interaction: CredentialInteraction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<Arc<dyn SshTunnel>, TransportError>> {
        Box::pin(std::future::ready(Err(SshFailure::Internal.into())))
    }
}

fn direct_connector() -> Arc<DriverConnector> {
    connector(Arc::new(NoSsh))
}

fn request(target: RequestTarget) -> ConnectRequest {
    ConnectRequest {
        connect_timeout: None,
        metadata: ConnectionMetadata {
            id: Uuid::new_v4(),
            name: "PostgreSQL".to_owned(),
            driver_id: "postgres".to_owned(),
        },
        driver: Arc::new(PgDriver),
        target,
        workspace_settings: WorkspaceSettings::workspace(false),
        safe_mode: tablepro_core::SafeModeLevel::Silent,
        tls_not_used: false,
    }
}

fn direct_target(fixture: &PostgresFixture) -> RequestTarget {
    RequestTarget::Network {
        endpoint: NetworkEndpoint::new(fixture.host(), fixture.port()).expect("a valid endpoint"),
        ssh: None,
        credentials: password(&fixture.password_credentials()),
        database: Some(fixture.database().to_owned()),
        tls: TlsConfig::disabled(),
        options: Default::default(),
    }
}

async fn establish(connector: &Arc<DriverConnector>, request: ConnectRequest) -> PendingSession {
    connector
        .establish(request, CredentialInteraction::Unattended, CancellationToken::new())
        .await
        .expect("an established connection")
}

fn start(connector: Arc<DriverConnector>, pending: PendingSession) -> Arc<Session> {
    Session::start(
        pending,
        SessionDeps {
            connector,
            credentials: Arc::new(NoStoredCredentials),
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: tasks(),
            prompter: None,
        },
    )
}

async fn scalar(session: &Session, kind: OperationKind, sql: &str) -> Result<Value, OperationError> {
    let sql = sql.to_owned();
    session
        .run(kind, |lease: ConnectionLease, options: CallOptions| {
            let statement = statement(&sql);
            async move {
                let result = lease.query_bound(&statement, RowLimit::EDITOR_DEFAULT, options).await?;
                Ok(result
                    .rows
                    .into_iter()
                    .next()
                    .and_then(|row| row.into_iter().next())
                    .unwrap_or(Value::Null))
            }
        })
        .await
}

/// A connection of its own, outside the session, for setup and for
/// pulling the rug out from under the session.
async fn admin(fixture: &PostgresFixture) -> Arc<dyn Connection> {
    let liveness = LivenessPolicy::DESKTOP;
    let endpoint = NetworkEndpoint::new(fixture.host(), fixture.port()).expect("a valid endpoint");
    let options = ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport: Arc::new(DirectTcpTransport::new(endpoint, &liveness)),
            credentials: password(&fixture.password_credentials()),
            database: Some(fixture.database().to_owned()),
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness,
        environment: ConnectEnvironment::new("test-admin"),
    };
    PgDriver
        .connect(options, CancellationToken::new())
        .await
        .expect("an admin connection")
}

fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(tokio::time::Instant::now() + limit), CancellationToken::new())
}

// Connecting reads the schemas and the default schema's objects before
// the session is handed over, so a catalog column the release lacks
// failed the whole connect (#4609).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_release_before_13_connects() {
    let fixture = PostgresFixture::start_version(PostgresVersion::V12, HbaMode::Password)
        .await
        .expect("PostgreSQL 12");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    assert_eq!(
        scalar(&session, OperationKind::Metadata, "SELECT 1").await,
        Ok(Value::Int(1))
    );
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn pg_terminate_backend_next_query_succeeds() {
    let fixture = PostgresFixture::start(HbaMode::Password).await.expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    assert_eq!(
        scalar(&session, OperationKind::Metadata, "SELECT 1").await,
        Ok(Value::Int(1))
    );
    let admin = admin(&fixture).await;

    admin
        .query_bound(
            &statement(
                "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity \
                 WHERE application_name = 'TablePro' AND pid <> pg_backend_pid() \
                 AND backend_type = 'client backend'",
            ),
            RowLimit::EDITOR_DEFAULT,
            within(WAIT),
        )
        .await
        .expect("the backends were terminated");
    let first = scalar(&session, OperationKind::Metadata, "SELECT 2").await;
    let next = scalar(&session, OperationKind::Metadata, "SELECT 3").await;

    // A terminated backend is one dead pooled connection, not a dead
    // link: the pool verifies on recycle and replaces it.
    assert_eq!(next, Ok(Value::Int(3)), "the session did not recover: first {first:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(*session.health().borrow(), SessionHealth::Online);
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_reference_is_looked_up_by_its_label_in_any_case() {
    let fixture = PostgresFixture::start(HbaMode::Password).await.expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    let users = TableRef::new(Some("public".to_owned()), "users");
    set_up(
        &fixture,
        &users,
        &[
            "CREATE TABLE users (id uuid UNIQUE, name text)",
            "INSERT INTO users VALUES (NULL, 'Ada without a key'), \
             ('00000000-0000-0000-0000-000000000001', 'Ada_Lovelace'), \
             ('00000000-0000-0000-0000-000000000002', 'Adam'), \
             ('00000000-0000-0000-0000-000000000003', 'Grace')",
        ],
    )
    .await;
    let found = |term: &str| {
        let session = session.clone();
        let lookup = ReferenceLookup {
            table: users.clone(),
            key: "id".to_owned(),
            term: term.to_owned(),
            labels: None,
        };
        async move {
            let found = look_up_references(&session, &lookup, &CancellationToken::new())
                .await
                .expect("the lookup");
            let names: Vec<String> = found
                .rows
                .into_iter()
                .filter_map(|row| row.labels.into_iter().next().flatten())
                .collect();
            (names, found.typed_key.is_some())
        }
    };

    assert_eq!(found("").await.0, ["Ada_Lovelace", "Adam", "Grace"]);
    assert_eq!(
        found("aDA").await,
        (vec!["Ada_Lovelace".to_owned(), "Adam".to_owned()], false)
    );
    assert_eq!(found("a_l").await.0, ["Ada_Lovelace"]);
    assert_eq!(
        found("00000000-0000-0000-0000-000000000003").await,
        (vec!["Grace".to_owned()], true)
    );
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_row_whose_key_is_the_term_comes_first_however_many_rows_match() {
    let fixture = PostgresFixture::start(HbaMode::Password).await.expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    let phones = TableRef::new(Some("public".to_owned()), "phones");
    let countries = TableRef::new(Some("public".to_owned()), "countries");
    set_up(
        &fixture,
        &phones,
        &[
            "CREATE TABLE phones (id integer PRIMARY KEY, name text)",
            "INSERT INTO phones SELECT n, 'tel 900' FROM generate_series(1, 60) n",
            "INSERT INTO phones VALUES (900, 'Grace')",
            "CREATE TABLE countries (code text PRIMARY KEY, name text)",
            "INSERT INTO countries SELECT 'A' || n, 'Russia' FROM generate_series(1, 60) n",
            "INSERT INTO countries VALUES ('US', 'United States')",
        ],
    )
    .await;
    let found = |table: &TableRef, key: &str, term: &str| {
        let session = session.clone();
        let lookup = ReferenceLookup {
            table: table.clone(),
            key: key.to_owned(),
            term: term.to_owned(),
            labels: None,
        };
        async move {
            let found = look_up_references(&session, &lookup, &CancellationToken::new())
                .await
                .expect("the lookup");
            (found.rows[0].key.clone(), found.rows.len(), found.key_checked)
        }
    };

    assert_eq!(found(&phones, "id", "900").await, ("900".to_owned(), 50, true));
    assert_eq!(found(&phones, "id", "0900").await, ("900".to_owned(), 1, true));
    assert_eq!(found(&phones, "id", "90").await, ("1".to_owned(), 50, true));
    assert_eq!(found(&countries, "code", "US").await, ("US".to_owned(), 50, true));
    assert_eq!(found(&countries, "code", "us").await, ("A1".to_owned(), 50, true));
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn saturated_pool_operation_busy_probe_ok_stays_online() {
    let fixture = PostgresFixture::start(HbaMode::Password).await.expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    let generation = *session.link_changes().borrow();

    let sleepers: Vec<_> = (0..WORKSPACE_POOL_MAX_SIZE)
        .map(|_| {
            let session = session.clone();
            tasks().spawn_task(async move { scalar(&session, OperationKind::Page, "SELECT pg_sleep(12)::text").await })
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let crowded = scalar(&session, OperationKind::Count, "SELECT 1").await;
    session.signal(MonitorSignal::ProbeRequested { generation });
    tokio::time::sleep(Duration::from_secs(2)).await;

    assert_eq!(
        crowded,
        Err(OperationError::Driver(DriverError::Busy(BusyReason::NoFreeConnection)))
    );
    assert_eq!(*session.health().borrow(), SessionHealth::Online);
    assert_eq!(
        *session.link_changes().borrow(),
        generation,
        "a busy pool was treated as lost"
    );
    for sleeper in sleepers {
        assert!(sleeper.await.expect("the sleeper task").is_ok());
    }
    assert_eq!(
        scalar(&session, OperationKind::Count, "SELECT 4").await,
        Ok(Value::Int(4))
    );
}

/// How many backends other than the admin's own are running a
/// `pg_sleep(30)` right now.
async fn sleeping_backends(admin: &Arc<dyn Connection>) -> Option<i64> {
    let result = admin
        .query_bound(
            &statement(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE state = 'active' AND query LIKE '%pg_sleep(30)%' AND pid <> pg_backend_pid()",
            ),
            RowLimit::EDITOR_DEFAULT,
            within(WAIT),
        )
        .await
        .expect("the activity count");
    match result.rows.first().and_then(|row| row.first()) {
        Some(Value::Int(count)) => Some(*count),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn run_cancellable_stops_server_statement() {
    let fixture = PostgresFixture::start(HbaMode::Password).await.expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    let admin = admin(&fixture).await;
    let cancel = CancellationToken::new();
    let running = {
        let session = session.clone();
        let cancel = cancel.clone();
        tasks().spawn_task(async move {
            session
                .run_cancellable(OperationKind::Page, &cancel, |lease, options| async move {
                    let sleep = statement("SELECT pg_sleep(30)::text");
                    Ok(lease.query_bound(&sleep, RowLimit::EDITOR_DEFAULT, options).await?)
                })
                .await
        })
    };
    let started = tokio::time::Instant::now();
    while sleeping_backends(&admin).await.expect("an integer count") == 0 {
        assert!(started.elapsed() < WAIT, "the statement never started");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    cancel.cancel();
    let stopped = tokio::time::Instant::now();
    let outcome = running.await.expect("the operation task");
    while sleeping_backends(&admin).await.expect("an integer count") > 0 {
        assert!(
            stopped.elapsed() < Duration::from_secs(2),
            "the server kept running the statement after its caller let go"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert_eq!(outcome.map(|_| ()), Err(OperationError::Cancelled));
    assert!(stopped.elapsed() < Duration::from_secs(2));
}

#[cfg(unix)]
fn ssh_target(sshd: &OpenSshFixture, postgres: &PostgresFixture, key: &Path) -> RequestTarget {
    let postgres_host = postgres.network_alias().expect("PostgreSQL on the test network");
    RequestTarget::Network {
        endpoint: NetworkEndpoint::new(postgres_host, 5432).expect("a valid endpoint"),
        ssh: Some(SshConfig {
            destination: SshDestination::new(sshd.host(), Some(sshd.port()), Some("tablepro".to_owned()))
                .expect("a valid ssh destination"),
            jump_hosts: Vec::new(),
            auth: SshAuth::PrivateKey {
                path: Some(key.to_owned()),
                passphrase: None,
            },
        }),
        credentials: password(&postgres.password_credentials()),
        database: Some(postgres.database().to_owned()),
        tls: TlsConfig::disabled(),
        options: Default::default(),
    }
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn session_through_openssh_reconnects_after_the_master_dies() {
    let network = TestNetwork::new();
    let postgres = PostgresFixture::start_in(HbaMode::Password, &network)
        .await
        .expect("PostgreSQL");
    let key = SshKeyPair::generate("tablepro-session-test").await.expect("a key pair");
    let private_key = key.private_key().to_owned();
    let sshd = OpenSshFixture::start_in(SshAuthVariant::PublicKey(key), &network)
        .await
        .expect("an OpenSSH server");
    let ssh = isolated_ssh();
    ssh.trust(&sshd).await;
    let connector = connector(Arc::new(ssh.services.clone()));

    let pending = establish(&connector, request(ssh_target(&sshd, &postgres, &private_key))).await;
    let first_master = pending
        .established()
        .ssh_session
        .as_ref()
        .and_then(|session| session.process_id())
        .expect("an ssh master");
    let session = start(connector, pending);
    assert_eq!(
        scalar(&session, OperationKind::Metadata, "SELECT current_database()").await,
        Ok(Value::Text(postgres.database().to_owned()))
    );
    let mut changes = session.link_changes();

    let killed = std::process::Command::new("kill")
        .arg(first_master.to_string())
        .status()
        .expect("kill ran");
    assert!(killed.success());
    tokio::time::timeout(WAIT, changes.changed())
        .await
        .expect("the monitor reconnected in time")
        .expect("the link is still there");

    assert_eq!(changes.borrow().get(), 1);
    assert!(!process_alive(first_master));
    assert_eq!(
        scalar(&session, OperationKind::Metadata, "SELECT 5").await,
        Ok(Value::Int(5))
    );
    assert_eq!(*session.health().borrow(), SessionHealth::Online);
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}

/// The table the restart test reads and writes.
fn notes() -> TableRef {
    TableRef::new(Some("public".to_owned()), "notes")
}

/// The notes table with one row.
async fn create_notes(fixture: &PostgresFixture) {
    set_up(
        fixture,
        &notes(),
        &[
            "CREATE TABLE notes (id integer PRIMARY KEY, body text NOT NULL)",
            "INSERT INTO notes VALUES (1, 'before the restart')",
        ],
    )
    .await;
}

/// Statements that make a table, run outside the session.
async fn set_up(fixture: &PostgresFixture, table: &TableRef, statements: &[&str]) {
    let setup = admin(fixture).await;
    for sql in statements {
        let batch = WriteBatch::new(
            WriteKind::SchemaChanges,
            table.clone(),
            vec![GuardedStatement::unguarded(statement(sql))],
            ForeignKeyMode::Enforced,
        );
        setup.write_batch(&batch, within(WAIT)).await.expect("the setup");
    }
    setup.close().await.expect("the setup connection closed");
}

/// Count the notes. On the connection the session had before the
/// restart the count waits 30 seconds first, as a read still running
/// when the reconnect lands.
async fn count_notes(
    lease: ConnectionLease,
    options: CallOptions,
    before: LinkGeneration,
    leases: &Mutex<Vec<LinkGeneration>>,
) -> Result<Value, OperationError> {
    leases.lock().expect("the lease log").push(lease.generation());
    let sql = match lease.generation() == before {
        true => "SELECT count(*) FROM notes, pg_sleep(30)",
        false => "SELECT count(*) FROM notes",
    };
    let result = lease
        .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, options)
        .await?;
    Ok(result
        .rows
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
        .unwrap_or(Value::Null))
}

/// Add a note. On the connection from before the restart the save
/// holds its transaction open for 30 seconds before it commits.
async fn add_note(
    lease: ConnectionLease,
    options: CallOptions,
    before: LinkGeneration,
    leases: &Mutex<Vec<LinkGeneration>>,
) -> Result<(), OperationError> {
    leases.lock().expect("the lease log").push(lease.generation());
    let mut steps = vec![GuardedStatement::unguarded(statement(
        "INSERT INTO notes (id, body) VALUES (2, 'saved across the restart')",
    ))];
    if lease.generation() == before {
        steps.push(GuardedStatement::unguarded(statement("SELECT pg_sleep(30)")));
    }
    let batch = WriteBatch::new(WriteKind::RowChanges, notes(), steps, ForeignKeyMode::Enforced);
    lease.write_batch(&batch, options).await?;
    Ok(())
}

/// The database restarts under a session. A read made while it is down
/// fails, since no other connection exists yet to run it on. A read
/// still running on the old connection when the reconnect lands runs
/// once more on the new one; a save does not, so its row is never
/// written. The server comes back on the same host port with its data,
/// and the session is online on the new connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_database_restart_replays_reads_and_never_writes() {
    let fixture = PostgresFixture::start_restartable(HbaMode::Password)
        .await
        .expect("PostgreSQL");
    let connector = direct_connector();
    let session = start(
        connector.clone(),
        establish(&connector, request(direct_target(&fixture))).await,
    );
    create_notes(&fixture).await;
    let before = session.link_generation();
    let mut health = session.health();

    fixture.stop().await.expect("the server stopped");
    let during = scalar(&session, OperationKind::Count, "SELECT count(*) FROM notes").await;
    assert!(
        matches!(
            during.as_ref().map_err(OperationError::category),
            Err(Some(ErrorCategory::ConnectionLost | ErrorCategory::Network))
        ),
        "a read while the server was down gave {during:?}"
    );
    // Two failed attempts put the next one ten seconds out, which
    // leaves the server time to come back before the reconnect does.
    tokio::time::timeout(
        WAIT,
        health.wait_for(|health| matches!(health, SessionHealth::Reconnecting { attempt } if *attempt >= 3)),
    )
    .await
    .expect("the session kept retrying")
    .expect("the health sender is alive");
    fixture.start_again().await.expect("the server started again");
    assert_eq!(
        session.link_generation(),
        before,
        "the reconnect landed before the reads were made"
    );

    let reads = Arc::new(Mutex::new(Vec::new()));
    let reading = {
        let session = session.clone();
        let reads = reads.clone();
        tasks().spawn_task(async move {
            session
                .run(OperationKind::Count, |lease, options| {
                    count_notes(lease, options, before, &reads)
                })
                .await
        })
    };
    let saves = Arc::new(Mutex::new(Vec::new()));
    let saving = {
        let session = session.clone();
        let saves = saves.clone();
        tasks().spawn_task(async move {
            session
                .run(OperationKind::Save(WriteKind::RowChanges), |lease, options| {
                    add_note(lease, options, before, &saves)
                })
                .await
        })
    };
    let read = reading.await.expect("the read task");
    let saved = saving.await.expect("the save task");

    let after = session.link_generation();
    assert!(after > before, "the session never reconnected");
    assert_eq!(read, Ok(Value::Int(1)), "the read was not answered");
    assert_eq!(
        *reads.lock().expect("the lease log"),
        [before, after],
        "the read did not run once more on the new connection"
    );
    assert!(saved.is_err(), "a save stopped by the reconnect reported {saved:?}");
    assert_eq!(*saves.lock().expect("the lease log"), [before], "the save ran again");
    assert_eq!(
        scalar(
            &session,
            OperationKind::Count,
            "SELECT count(*) FROM notes WHERE id = 2"
        )
        .await,
        Ok(Value::Int(0)),
        "the save's row was written"
    );
    assert_eq!(
        scalar(&session, OperationKind::Metadata, "SELECT body FROM notes WHERE id = 1").await,
        Ok(Value::Text("before the restart".to_owned()))
    );
    assert_eq!(*session.health().borrow(), SessionHealth::Online);
    let report = session.begin_shutdown().await.expect("the close task");
    assert_eq!(report, tablepro_session::CloseReport::Closed);
}
