use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{Credentials, SafeModeLevel, TlsConfig};
use tablepro_net::tls::ca_bundle_pem;
use tablepro_process::Program;
use tablepro_session::runtime::Tasks;
use tablepro_session::{ConnectRequest, RequestTarget, Session as DbSession};
use tablepro_terminal::{
    CliEngine, CliGate, CliOpen, CliRoute, CliSource, CliTarget, CliTls, CredentialError, CredentialRoot, SessionDir,
    check_cli, cli_gate as gate_of, cli_route as route_of, detect_flavour, offered_clients, prepare, prepare_script,
    refused_by_every_client, sweep_stale, target_from_request,
};
use tokio_util::sync::CancellationToken;

use super::super::relay::{self, Relaying};
use super::super::{
    TerminalCliEngine, TerminalCliFlavour, TerminalCliGate, TerminalCliOffer, TerminalCliOpen, TerminalCliRoute,
    TerminalCliTarget, TerminalListener,
};
use super::errors::{
    credential_error, no_client, prepare_error, program_error, refusal, relay_failed, session_closed, session_error,
};
use super::{Live, ROOTS_FILE, Setup, guarded_start, shell_config};
use crate::error::CoreError;
use crate::host_env::ToolFamilyKind;
use crate::library::SafeModeTag;
use crate::masking::off_the_caller;

pub(crate) fn cli_gate(level: SafeModeTag) -> Result<TerminalCliGate, CoreError> {
    Ok(gate_of(level.into()).into())
}

pub(crate) fn cli_route(route: TerminalCliRoute, relayed: bool) -> Result<(), CoreError> {
    route_of(route.into(), relayed).map_err(|refused| refusal(&refused))
}

pub(crate) fn cli_check(target: TerminalCliTarget, flavour: TerminalCliFlavour) -> Result<(), CoreError> {
    check_cli(&target.into(), flavour.into()).map_err(|refused| refusal(&refused))
}

pub(crate) fn cli_runs_files(engine: TerminalCliEngine) -> Result<bool, CoreError> {
    Ok(CliEngine::from(engine).runs_files())
}

pub(crate) async fn cli_flavour(tool_path: String) -> Result<TerminalCliFlavour, CoreError> {
    off_the_caller(move || {
        let program = Program::absolute(tool_path).map_err(|error| program_error(&error))?;
        Ok(detect_flavour(&program).into())
    })
    .await
}

pub(crate) async fn sweep_credentials(root: String, min_age_ms: u64) -> Result<u32, CoreError> {
    off_the_caller(move || {
        let root = PathBuf::from(root);
        if !root.is_absolute() {
            return Err(credential_error(&CredentialError::NotAbsolute { path: root }));
        }
        let removed = sweep_stale(&root, Duration::from_millis(min_age_ms));
        Ok(u32::try_from(removed).unwrap_or(u32::MAX))
    })
    .await
}

pub(crate) fn cli_offer(session: &DbSession, relaying: Relaying) -> Result<Option<TerminalCliOffer>, CoreError> {
    if session.shutdown_signal().is_cancelled() {
        return Ok(None);
    }
    let Some(engine) = client_engine(session) else {
        return Ok(None);
    };
    let Some((mut target, _)) = client_target(session, &session.current_request()) else {
        return Ok(None);
    };
    let route = session_route(session);
    let relayed = relaying.relays(route);
    target.engine = engine;
    target.relay_port = relayed.then_some(relay::UNBOUND_PORT);
    let (names, family) = client_names(&target);
    if names.is_empty() {
        return Ok(None);
    }
    Ok(Some(TerminalCliOffer {
        engine: engine.into(),
        names: names.into_iter().map(str::to_owned).collect(),
        family,
        route: route.into(),
        gate: gate_of(session.safe_mode()).into(),
        runs_files: engine.runs_files(),
        relayed,
    }))
}

// The gate, the route and the target come before the keyring, so a refusal reads no secret. A closed session opens no
// client, and a cancelled call does no work past the moment it sees the cancel.
pub(crate) async fn open_cli(
    session: Arc<DbSession>,
    open: TerminalCliOpen,
    listener: Box<dyn TerminalListener>,
    abandoned: CancellationToken,
    env: fn(&str) -> Option<OsString>,
    relaying: Relaying,
) -> Result<Live, CoreError> {
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    if session.shutdown_signal().is_cancelled() {
        return Err(session_closed());
    }
    pass_gate(session.safe_mode(), open.confirmed)?;
    let engine = client_engine(&session).ok_or_else(no_client)?;
    if open.script.is_some() && !engine.runs_files() {
        return Err(no_client());
    }
    let relayed = relaying.relays(session_route(&session));
    route_of(session_route(&session), relayed).map_err(|refused| refusal(&refused))?;
    // The target as the offer reads it: one no client takes is refused before the keyring and the roots, and the plan
    // still checks the one the refresh gives.
    let (mut offered, _) = client_target(&session, &session.current_request()).ok_or_else(no_client)?;
    offered.engine = engine;
    offered.relay_port = relayed.then_some(relay::UNBOUND_PORT);
    if let Some(refused) = refused_by_every_client(&offered) {
        return Err(refusal(&refused));
    }
    let request = refresh_unless_stopped(&abandoned, &session.shutdown_signal(), async {
        session.client_request().await.map_err(CoreError::from)
    })
    .await?;
    let (mut target, route) = client_target(&session, &request).ok_or_else(no_client)?;
    target.engine = engine;
    let relay = match (relaying.relays(route), &request.target) {
        (true, RequestTarget::Network { endpoint, .. }) => {
            let relay = relay::BoundRelay::bind(endpoint.clone(), request.connect_timeout, relaying)
                .map_err(|error| relay_failed(&error))?;
            target.relay_port = Some(relay.port());
            Some(relay)
        }
        // The plan refuses the route, since it has no relay.
        _ => None,
    };
    let secret = request_secret(&request);
    drop(request);
    let tasks = crate::runtime::tasks()?;
    let job = CliJob {
        session,
        open,
        target,
        route,
        secret,
        relay,
        abandoned,
    };
    off_the_caller(move || {
        launch_cli(job, listener, tasks, move |session| {
            core_roots(engine, session.tls_config(), env)
        })
    })
    .await
}

// A keyring that never answers must not hold the call, and a cancel wins even over a refresh that is ready, or one that
// finished in the same poll the cancel came during.
async fn refresh_unless_stopped<T>(
    abandoned: &CancellationToken,
    shutdown: &CancellationToken,
    refresh: impl Future<Output = Result<T, CoreError>>,
) -> Result<T, CoreError> {
    let refreshed = tokio::select! {
        biased;
        () = abandoned.cancelled() => return Err(CoreError::Cancelled),
        () = shutdown.cancelled() => return Err(session_closed()),
        refreshed = refresh => refreshed,
    };
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    if shutdown.is_cancelled() {
        return Err(session_closed());
    }
    refreshed
}

pub(crate) fn process_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

pub(in crate::terminal) fn pass_gate(level: SafeModeLevel, confirmed: bool) -> Result<(), CoreError> {
    match gate_of(level) {
        CliGate::Refuse => Err(CoreError::failed(
            "terminal.read_only_connection",
            "the connection is read-only, and a client can write",
        )),
        CliGate::Confirm { .. } if !confirmed => Err(CoreError::failed(
            "terminal.not_confirmed",
            "Safe Mode asks before a client opens, and it was not answered",
        )),
        CliGate::Run | CliGate::Confirm { .. } => Ok(()),
    }
}

struct CliJob {
    session: Arc<DbSession>,
    open: TerminalCliOpen,
    target: CliTarget,
    route: CliRoute,
    secret: Option<SecretString>,
    relay: Option<relay::BoundRelay>,
    abandoned: CancellationToken,
}

// Reads the roots and runs the client's --version, so it runs off the caller. A cancel before or during either wins
// over its outcome. The session asks right before it spawns the client, with the terminal ready, so a dropped call, a
// closed session or a Safe Mode level saved meanwhile refuses it, as an import is checked before it writes. A close
// after that leaves a direct client running on its own connection, as one the user started by hand, and ends a relayed
// one (relay.rs). A client that started after its call was dropped goes with its Live, the only handle on its session,
// which closes the program when dropped.
fn launch_cli(
    job: CliJob,
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
    read_roots: impl FnOnce(&DbSession) -> Result<Vec<u8>, CoreError>,
) -> Result<Live, CoreError> {
    let CliJob {
        session,
        open,
        mut target,
        route,
        secret,
        relay,
        abandoned,
    } = job;
    let TerminalCliOpen {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
        tool_path,
        credential_root,
        confirmed,
        script,
    } = open;
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    // While the target still names the connection's own CA file, which the bundle below takes the place of.
    if let Some(refused) = refused_by_every_client(&target) {
        return Err(refusal(&refused));
    }
    let credential_root = PathBuf::from(credential_root);
    let roots = trusted_roots(&target.tls, &credential_root, || read_roots(&session));
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let roots = roots?;
    // The bundle holds the CA file too, so the client reads it in place of the file alone.
    if roots.is_some() {
        target.tls.ca_file = None;
    }
    let open = CliOpen {
        target: &target,
        route,
        secret: secret.as_ref().map(ExposeSecret::expose_secret),
        tool: Path::new(&tool_path),
        roots_file: roots.as_ref().map(|roots| roots.path.as_path()),
        credential_root: &credential_root,
    };
    let prepared = match script {
        Some(script) => prepare_script(&open, &script.into()),
        None => prepare(&open),
    };
    // A cancel during the --version probe outranks what the probe then found.
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let launch = prepared.map_err(|error| prepare_error(&error))?;
    let mut config = shell_config(Setup {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
    })?;
    config
        .apply_cli(&launch.plan, launch.credentials)
        .map_err(session_error)?;
    if let Some(roots) = roots {
        config.hold_until_exit(roots.dir);
    }
    let guarded = Arc::clone(&session);
    let relay_tasks = tasks.clone();
    // The guard's own error, with the codes these checks gave before the session asked them.
    let live = guarded_start(config, listener, tasks, move || {
        if abandoned.is_cancelled() {
            Err(CoreError::Cancelled)
        } else if guarded.shutdown_signal().is_cancelled() {
            Err(session_closed())
        } else {
            pass_gate(guarded.safe_mode(), confirmed)
        }
    })?;
    // Before the Live goes back, so the relay outlives a call dropped meanwhile until the client it then closes is gone.
    if let (Some(relay), Some(program)) = (relay, live.session.program()) {
        relay.serve(program, &session, &relay_tasks);
    }
    Ok(live)
}

// MySQL's driver serves MariaDB too, and only the server's own name tells them apart.
fn client_engine(session: &DbSession) -> Option<CliEngine> {
    match CliEngine::from_driver_id(&session.metadata().driver_id)? {
        CliEngine::MySql
            if session
                .server_info()
                .is_some_and(|server| server.product.eq_ignore_ascii_case("MariaDB")) =>
        {
            Some(CliEngine::MariaDb)
        }
        engine => Some(engine),
    }
}

// A `mysql` binary is taken for MySQL's until its --version says otherwise, and prepare refuses it then.
fn client_names(target: &CliTarget) -> (Vec<&'static str>, ToolFamilyKind) {
    (offered_clients(target), target.engine.tool_family().into())
}

fn session_route(session: &DbSession) -> CliRoute {
    match session.ssh_config() {
        Some(_) => CliRoute::SshTunnel,
        None => CliRoute::Direct,
    }
}

// The database the session's connection opened stands in for one the request leaves out.
fn client_target(session: &DbSession, request: &ConnectRequest) -> Option<(CliTarget, CliRoute)> {
    let default_database = session.default_database();
    let source = match &request.target {
        RequestTarget::Network {
            endpoint,
            ssh,
            credentials,
            database,
            tls,
            options,
        } => CliSource::Network {
            endpoint,
            ssh_tunnel: ssh.is_some(),
            credentials,
            database: database.as_deref(),
            default_database: default_database.as_deref(),
            tls,
            options,
        },
        RequestTarget::File(file) => CliSource::File(file),
    };
    target_from_request(&request.metadata.driver_id, source)
}

fn request_secret(request: &ConnectRequest) -> Option<SecretString> {
    match &request.target {
        RequestTarget::Network {
            credentials: Credentials::Password { password, .. },
            ..
        } => Some(password.clone()),
        RequestTarget::Network { .. } | RequestTarget::File(_) => None,
    }
}

struct RootsFile {
    dir: SessionDir,
    path: PathBuf,
}

// Written into a private folder, since a file another account could replace would vouch for any server.
fn trusted_roots(
    tls: &CliTls,
    credential_root: &Path,
    read: impl FnOnce() -> Result<Vec<u8>, CoreError>,
) -> Result<Option<RootsFile>, CoreError> {
    if !tls.mode.verifies_certificate() {
        return Ok(None);
    }
    let pem = read()?;
    // With no roots plan_cli refuses the mode, which says more than a client failing to check.
    if pem.is_empty() {
        return Ok(None);
    }
    let dir = CredentialRoot::acquire(credential_root)
        .and_then(|root| root.session_dir())
        .map_err(|error| credential_error(&error))?;
    let path = dir.write(ROOTS_FILE, &pem).map_err(|error| credential_error(&error))?;
    Ok(Some(RootsFile { dir, path }))
}

// The platform's store and the connection's CA file as ca_bundle_pem exports them: what the MySQL, MongoDB and SQL
// Server drivers read, and on Linux what the platform verifier PostgreSQL, Redis and ClickHouse connect with reads too
// (ARCHITECTURE.md, TLS). The Mozilla roots sqlx adds for MySQL ship only as trust anchors, with no certificate to
// write, so the client trusts less, never more.
fn core_roots(
    engine: CliEngine,
    tls: Option<&TlsConfig>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<Vec<u8>, CoreError> {
    if store_replaced(engine, env) {
        return Err(CoreError::failed(
            "terminal.trust_store_overridden",
            "SSL_CERT_FILE or SSL_CERT_DIR would stand in for the system's store in the client's roots, which the \
             connection's verifier never reads",
        ));
    }
    let none = TlsConfig::disabled();
    ca_bundle_pem(tls.unwrap_or(&none)).map_err(|error| CoreError::from(&error))
}

// On macOS and Windows the platform verifier asks the system's store and never reads these, where ca_bundle_pem loads
// them in its place, as rustls-native-certs reads them: a file at all, or a folder list with an entry.
fn store_replaced(engine: CliEngine, env: impl Fn(&str) -> Option<OsString>) -> bool {
    let verifier_asks_the_system = cfg!(any(target_vendor = "apple", windows));
    let replaced = env("SSL_CERT_FILE").is_some()
        || env("SSL_CERT_DIR").is_some_and(|dirs| std::env::split_paths(&dirs).any(|dir| !dir.as_os_str().is_empty()));
    verifier_asks_the_system
        && matches!(engine, CliEngine::Postgres | CliEngine::Redis | CliEngine::ClickHouse)
        && replaced
}

#[cfg(test)]
mod tests {
    use tablepro_core::TlsMode;
    #[cfg(unix)]
    use tablepro_terminal::{CliMongo, CliOracle};

    #[cfg(unix)]
    use super::super::tests::Calls;
    use super::*;

    #[cfg(unix)]
    fn database(read_only: bool) -> Arc<DbSession> {
        let request = tablepro_session::fakes::FakeConnector::network_request("db.example", 5432).unwrap();
        let script = tablepro_test_support::ConnectionScript {
            read_only,
            ..tablepro_test_support::ConnectionScript::default()
        };
        let credentials = Arc::new(tablepro_session::fakes::FakeCredentialSource::new());
        crate::test_session::started_with(request, script, credentials).0
    }

    // sh stands in for sqlite3, on a file that only sleeps.
    #[cfg(unix)]
    fn launch(folder: &Path, session: &Arc<DbSession>, confirmed: bool) -> Result<Live, CoreError> {
        launch_unless(folder, session, confirmed, CancellationToken::new())
    }

    #[cfg(unix)]
    fn launch_unless(
        folder: &Path,
        session: &Arc<DbSession>,
        confirmed: bool,
        abandoned: CancellationToken,
    ) -> Result<Live, CoreError> {
        let path = folder.join("tp.sqlite");
        std::fs::write(&path, "sleep 0.2\n").unwrap();
        let job = CliJob {
            session: Arc::clone(session),
            open: super::super::super::sample_open("/bin/sh", folder.join("credentials").to_str().unwrap(), confirmed),
            target: CliTarget {
                engine: CliEngine::Sqlite,
                host: String::new(),
                port: 0,
                database: path.display().to_string(),
                user: String::new(),
                tls: CliTls::disabled(),
                redis_database: None,
                relay_port: None,
                mongo: CliMongo::default(),
                oracle: CliOracle::default(),
            },
            route: CliRoute::Direct,
            secret: None,
            relay: None,
            abandoned,
        };
        launch_cli(
            job,
            Box::new(Calls(Box::new(|| {}))),
            crate::runtime::tasks().unwrap(),
            |session| core_roots(CliEngine::Sqlite, session.tls_config(), |_| None),
        )
    }

    #[cfg(unix)]
    fn code(result: Result<Live, CoreError>) -> Option<String> {
        result.err().map(|error| error.code().to_owned())
    }

    #[tokio::test]
    async fn a_cancel_wins_over_a_close_and_a_refresh_ready_at_the_same_time() {
        let (cancelled, closed, open) = (
            CancellationToken::new(),
            CancellationToken::new(),
            CancellationToken::new(),
        );
        cancelled.cancel();
        closed.cancel();

        let both = refresh_unless_stopped(&cancelled, &closed, async { Ok(()) }).await;
        let cancel = refresh_unless_stopped(&cancelled, &open, async { Ok(()) }).await;
        let close = refresh_unless_stopped(&open, &closed, async { Ok(()) }).await;
        let neither = refresh_unless_stopped(&open, &open, async { Ok(7) }).await;

        assert!(matches!(both, Err(CoreError::Cancelled)), "{both:?}");
        assert!(matches!(cancel, Err(CoreError::Cancelled)), "{cancel:?}");
        assert_eq!(
            close.err().map(|error| error.code().to_owned()).as_deref(),
            Some("ffi.session_closed")
        );
        assert_eq!(neither.ok(), Some(7));
    }

    // The cancel comes while the refresh is polled, and that same poll ends the refresh with its own error.
    #[tokio::test]
    async fn a_cancel_during_the_poll_that_ends_the_refresh_outranks_the_refresh_s_error() {
        let (abandoned, shutdown, open) = (
            CancellationToken::new(),
            CancellationToken::new(),
            CancellationToken::new(),
        );
        let failing = |stop: CancellationToken| async move {
            stop.cancel();
            Err::<(), _>(CoreError::failed(
                "keyring.unavailable",
                "the keyring could not be read",
            ))
        };

        let cancelled = refresh_unless_stopped(&abandoned, &open, failing(abandoned.clone())).await;
        let closed = refresh_unless_stopped(&open, &shutdown, failing(shutdown.clone())).await;

        assert!(matches!(cancelled, Err(CoreError::Cancelled)), "{cancelled:?}");
        assert_eq!(
            closed.err().map(|error| error.code().to_owned()).as_deref(),
            Some("ffi.session_closed")
        );
    }

    #[tokio::test]
    async fn a_session_naming_no_database_targets_the_one_its_connection_opened() {
        let mut request = tablepro_session::fakes::FakeConnector::network_request("db.example", 27017).unwrap();
        request.metadata.driver_id = "mongodb".into();
        let script = tablepro_test_support::ConnectionScript {
            default_database: Some("sales".into()),
            ..tablepro_test_support::ConnectionScript::default()
        };
        let credentials = Arc::new(tablepro_session::fakes::FakeCredentialSource::new());
        let session = crate::test_session::started_with(request, script, credentials).0;
        let mut named = session.current_request();
        let RequestTarget::Network { database, .. } = &mut named.target else {
            panic!("a network request");
        };
        *database = Some("shop".into());

        let (unnamed, _) = client_target(&session, &session.current_request()).unwrap();
        let (named, _) = client_target(&session, &named).unwrap();

        assert_eq!(unnamed.database, "sales");
        assert_eq!(named.database, "shop");
        session.begin_shutdown().await.unwrap();
        let (closed, _) = client_target(&session, &session.current_request()).unwrap();
        assert_eq!(closed.database, "");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_that_finds_its_session_closed_starts_no_client() {
        let folder = tempfile::tempdir().unwrap();
        let (open, closed) = (database(false), database(false));
        closed.begin_shutdown().await.unwrap();

        let refused = launch(folder.path(), &closed, false);
        let opened = launch(folder.path(), &open, false).unwrap();

        assert_eq!(code(refused).as_deref(), Some("ffi.session_closed"));
        assert!(opened.pid() > 0);
        opened.close();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_whose_call_was_dropped_starts_no_client() {
        let folder = tempfile::tempdir().unwrap();
        let session = database(false);
        let dropped = CancellationToken::new();
        dropped.cancel();

        let refused = launch_unless(folder.path(), &session, false, dropped);

        assert_eq!(code(refused).as_deref(), Some("cancelled"));
    }

    // The level the session has when the client starts decides, as a level saved while an import waits does.
    // The read stands in for a store or a CA file that is slow: the cancel comes while it runs, and the stand-in mysql
    // leaves a marker if its --version is ever asked.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_cancel_while_the_roots_are_read_wins_over_what_the_read_gave_and_runs_no_probe() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let (tool, probed) = (folder.path().join("mysql"), folder.path().join("probed"));
        let script = format!("#!/bin/sh\n: > '{}'\necho 'mysql  Ver 8.4.0'\n", probed.display());
        std::fs::write(&tool, script).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let root = folder.path().join("credentials");
        let session = database(false);
        let launch = |read: Result<Vec<u8>, CoreError>| {
            let abandoned = CancellationToken::new();
            let job = CliJob {
                session: Arc::clone(&session),
                open: super::super::super::sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), true),
                target: CliTarget {
                    engine: CliEngine::MySql,
                    host: "db.example".into(),
                    port: 3306,
                    database: "shop".into(),
                    user: "app".into(),
                    tls: CliTls {
                        mode: TlsMode::VerifyFull,
                        ..CliTls::disabled()
                    },
                    redis_database: None,
                    relay_port: None,
                    mongo: CliMongo::default(),
                    oracle: CliOracle::default(),
                },
                route: CliRoute::Direct,
                secret: None,
                relay: None,
                abandoned: abandoned.clone(),
            };
            let listener = Box::new(Calls(Box::new(|| {})));
            launch_cli(job, listener, crate::runtime::tasks().unwrap(), move |_| {
                abandoned.cancel();
                read
            })
        };

        let read = launch(Ok(b"tp-roots".to_vec()));
        let failed = launch(Err(CoreError::failed(
            "tls_setup.config",
            "the store could not be read",
        )));

        assert!(matches!(read, Err(CoreError::Cancelled)), "{:?}", code(read));
        assert!(matches!(failed, Err(CoreError::Cancelled)), "{:?}", code(failed));
        assert!(!probed.exists());
    }

    // The stand-in sqlcmd answers `-?` as the Go build does and then sleeps.
    #[cfg(unix)]
    #[tokio::test]
    async fn sqlcmd_takes_the_system_s_roots_everywhere_and_a_ca_file_of_the_connection_s_only_on_linux() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let tool = folder.path().join("sqlcmd");
        std::fs::write(
            &tool,
            "#!/bin/sh\n[ \"$1\" = '-?' ] && echo 'Version: v1.11.0' && exit 0\nsleep 0.2\n",
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let root = folder.path().join("credentials");
        let session = database(false);
        let launch = |ca_file: Option<PathBuf>| {
            let job = CliJob {
                session: Arc::clone(&session),
                open: super::super::super::sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), true),
                target: CliTarget {
                    engine: CliEngine::SqlServer,
                    host: "db.example".into(),
                    port: 1433,
                    database: "shop".into(),
                    user: "app".into(),
                    tls: CliTls {
                        mode: TlsMode::VerifyFull,
                        ca_file,
                        ..CliTls::disabled()
                    },
                    redis_database: None,
                    relay_port: None,
                    mongo: CliMongo::default(),
                    oracle: CliOracle::default(),
                },
                route: CliRoute::Direct,
                secret: None,
                relay: None,
                abandoned: CancellationToken::new(),
            };
            let listener = Box::new(Calls(Box::new(|| {})));
            launch_cli(job, listener, crate::runtime::tasks().unwrap(), |_| {
                Ok(b"tp-roots".to_vec())
            })
        };

        let system = launch(None);
        let own = launch(Some(folder.path().join("ca.pem")));

        assert_eq!(code(system), None);
        let refused = (!cfg!(target_os = "linux")).then_some("cli.ca_file_unsupported");
        assert_eq!(code(own).as_deref(), refused);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_asks_the_safe_mode_level_the_session_has_when_the_client_starts() {
        let folder = tempfile::tempdir().unwrap();
        let alert = database(false);
        let read_only = database(true);
        assert!(alert.set_safe_mode(SafeModeLevel::Alert));
        assert!(read_only.set_safe_mode(SafeModeLevel::ReadOnly));

        let unanswered = launch(folder.path(), &alert, false);
        let refused = launch(folder.path(), &read_only, true);
        let answered = launch(folder.path(), &alert, true).unwrap();

        assert_eq!(code(unanswered).as_deref(), Some("terminal.not_confirmed"));
        assert_eq!(code(refused).as_deref(), Some("terminal.read_only_connection"));
        answered.close();
    }

    #[test]
    fn a_ca_file_the_core_cannot_read_names_the_file_and_why() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing-ca.pem");
        let tls = TlsConfig {
            ca_file: Some(missing.clone()),
            ..TlsConfig::verify_full()
        };

        let refused = core_roots(CliEngine::Postgres, Some(&tls), |_| None).unwrap_err();

        let CoreError::Failed { info } = refused else {
            panic!("a failure, not a cancel")
        };
        assert_eq!(
            info.codes,
            ["tls_setup.config", "config.ca_file", "certificate_file.unreadable"]
        );
        assert_eq!(info.code, "certificate_file.unreadable");
        assert_eq!(info.path, Some(missing.display().to_string()));
        assert_eq!(
            info.certificate_file.and_then(|file| file.io_error),
            Some(crate::error::FileIoErrorTag::NotFound)
        );
    }

    fn env(file: Option<&'static str>, dir: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> {
        move |name| match name {
            "SSL_CERT_FILE" => file.map(OsString::from),
            "SSL_CERT_DIR" => dir.map(OsString::from),
            _ => None,
        }
    }

    // The process's own variables stay as they are: each case passes the lookup it means.
    #[test]
    fn a_store_the_environment_replaces_refuses_the_clients_whose_verifier_asks_the_system() {
        let asks_the_system = cfg!(any(target_vendor = "apple", windows));

        let cases = [
            (
                CliEngine::Postgres,
                env(Some("/tmp/tp-roots.pem"), None),
                asks_the_system,
            ),
            (CliEngine::Redis, env(None, Some("/etc/tp-certs")), asks_the_system),
            (CliEngine::Postgres, env(Some(""), None), asks_the_system),
            (CliEngine::Postgres, env(None, Some("")), false),
            (CliEngine::Postgres, env(None, None), false),
            (CliEngine::MySql, env(Some("/tmp/tp-roots.pem"), None), false),
            (CliEngine::MariaDb, env(None, Some("/etc/tp-certs")), false),
            (
                CliEngine::ClickHouse,
                env(Some("/tmp/tp-roots.pem"), None),
                asks_the_system,
            ),
            (CliEngine::MongoDb, env(Some("/tmp/tp-roots.pem"), None), false),
            (CliEngine::SqlServer, env(None, Some("/etc/tp-certs")), false),
        ];

        for (engine, lookup, refused) in cases {
            assert_eq!(store_replaced(engine, lookup), refused, "{engine:?}");
        }
        let overridden = core_roots(CliEngine::Postgres, None, env(Some("/tmp/tp-roots.pem"), None));
        assert_eq!(
            overridden.err().map(|error| error.code().to_owned()),
            asks_the_system.then(|| "terminal.trust_store_overridden".to_owned())
        );
    }

    // The MySQL driver reads this same export, so the client's copy matches it; the Mozilla anchors it adds stay out.
    #[test]
    fn every_engine_s_client_gets_the_export_the_mysql_driver_reads() {
        let blocks = |pem: Vec<u8>| {
            let text = String::from_utf8(pem).unwrap();
            let mut blocks: Vec<String> = text
                .split_inclusive("-----END CERTIFICATE-----\n")
                .map(str::to_owned)
                .collect();
            blocks.sort();
            blocks
        };
        let tls = TlsConfig::verify_full();
        let export = blocks(ca_bundle_pem(&tls).unwrap());

        for engine in [
            CliEngine::MySql,
            CliEngine::MariaDb,
            CliEngine::Postgres,
            CliEngine::Redis,
        ] {
            let roots = blocks(core_roots(engine, Some(&tls), env(None, None)).unwrap());
            assert_eq!(roots, export, "{engine:?}");
        }
    }

    #[test]
    fn the_roots_the_core_trusts_are_written_for_a_verifying_mode_with_or_without_a_ca_file() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("credentials");
        let tls = |mode, ca_file: Option<&str>| CliTls {
            mode,
            ca_file: ca_file.map(PathBuf::from),
            ..CliTls::disabled()
        };
        let unread = || -> Result<Vec<u8>, CoreError> { panic!("the roots were read") };

        let verifying = trusted_roots(&tls(TlsMode::VerifyFull, None), &root, || Ok(b"tp-roots".to_vec()))
            .unwrap()
            .expect("a roots file");
        let named = trusted_roots(&tls(TlsMode::VerifyCa, Some("/etc/tp/ca.pem")), &root, || {
            Ok(b"tp-roots tp-ca".to_vec())
        })
        .unwrap()
        .expect("a bundle beside the CA file");
        let encrypting = trusted_roots(&tls(TlsMode::Require, None), &root, unread).unwrap();
        let empty = trusted_roots(&tls(TlsMode::VerifyFull, None), &root, || Ok(Vec::new())).unwrap();

        assert_eq!(std::fs::read(&verifying.path).unwrap(), b"tp-roots");
        assert_eq!(verifying.path.parent(), Some(verifying.dir.path()));
        assert!(verifying.path.starts_with(&root));
        assert_eq!(std::fs::read(&named.path).unwrap(), b"tp-roots tp-ca");
        assert!(encrypting.is_none());
        assert!(empty.is_none());
        let kept_in = verifying.dir.path().to_owned();
        drop(verifying);
        assert!(!kept_in.exists());
    }
}
