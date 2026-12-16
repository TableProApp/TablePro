use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{Credentials, SafeModeLevel, TlsConfig};
use tablepro_net::tls::ca_bundle_pem;
use tablepro_process::{Program, ProgramError};
use tablepro_session::runtime::Tasks;
use tablepro_session::{ConnectRequest, RequestTarget, Session as DbSession, SshShellEnd};
use tablepro_terminal::{
    CellPoint, CliClient, CliEngine, CliField, CliFlavour, CliGate, CliHost, CliMongo, CliMongoOption, CliOpen,
    CliOracle, CliOracleEncryption, CliOracleRole, CliPrepareError, CliRefusal, CliRoute, CliScript, CliSource,
    CliTarget, CliTls, ClipboardTargets, CredentialError, CredentialRoot, Frame, Key, KeyAction, KeyEvent, KeyOptions,
    LaunchRefused, Mods, MouseAction, MouseButton, MouseEvent, OptionAsAlt, Rgb, ScrollTarget, SearchDirection,
    SearchMatch, SearchState, Session, SessionCommand, SessionConfig, SessionDir, SessionError, SessionEvent,
    SessionView, SurfaceSize, TermSize, TextModel, TextRange, TextUnit, Theme, Win32Key, check_cli,
    cli_gate as gate_of, cli_route as route_of, detect_flavour, offered_clients, prepare, prepare_script,
    refused_by_every_client, sweep_stale, target_from_request,
};
use tokio_util::sync::CancellationToken;

use super::relay;
pub(crate) use super::relay::{RELAYING, Relaying};
pub(crate) use super::remote::{open_ssh_shell, ssh_shell_offer};
use super::{
    TerminalCellPoint, TerminalCliClient, TerminalCliEngine, TerminalCliField, TerminalCliFlavour, TerminalCliGate,
    TerminalCliMongo, TerminalCliOffer, TerminalCliOpen, TerminalCliOracle, TerminalCliOracleEncryption,
    TerminalCliOracleRole, TerminalCliRoute, TerminalCliScript, TerminalCliTarget, TerminalCliTls, TerminalColor,
    TerminalCommand, TerminalEnvVar, TerminalEvent, TerminalFailureInfo, TerminalKeyAction, TerminalKeyEvent,
    TerminalListener, TerminalMouseAction, TerminalMouseButton, TerminalMouseEvent, TerminalOptionAsAlt,
    TerminalRequest, TerminalScroll, TerminalSearchMatch, TerminalSearchState, TerminalSize, TerminalSurface,
    TerminalTextRange, TerminalTheme,
};
use crate::error::{CoreError, ErrorInfo};
use crate::host_env::ToolFamilyKind;
use crate::library::{SafeModeTag, TlsModeTag};
use crate::masking::off_the_caller;
use crate::terminal_abi::{
    TP_TERM_CURSOR_BLINKING, TP_TERM_CURSOR_IN_VIEWPORT, TP_TERM_CURSOR_PASSWORD_INPUT, TP_TERM_CURSOR_PENDING_WRAP,
    TP_TERM_CURSOR_VISIBLE, TpTermCell, TpTermCellRect, TpTermFrame, TpTermRow, TpTermView,
};

const PALETTE_LEN: usize = 16;
const ROOTS_FILE: &str = "roots.pem";

pub(crate) struct Live {
    session: Session,
    wake: Arc<Wake>,
    // An SSH shell's, which ends with its SSH session (remote.rs).
    pub(super) end: Option<SshShellEnd>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.wake.shut();
    }
}

// The client's `--version` probe runs inside config, so it runs off the caller. A cancel before or during it wins over
// what it leads to, and the spawn's own guard asks last, as open_cli's does.
pub(crate) async fn open(
    request: TerminalRequest,
    listener: Box<dyn TerminalListener>,
    abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let tasks = crate::runtime::tasks()?;
    off_the_caller(move || {
        // The blocking pool can start this after a cancel that came while it waited.
        if abandoned.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let config = config(request);
        if abandoned.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        guarded_start(config?, listener, tasks, move || match abandoned.is_cancelled() {
            true => Err(CoreError::Cancelled),
            false => Ok(()),
        })
    })
    .await
}

// The guard runs right before the spawn, with the terminal built; its refusal starts nothing and is what the call
// returns.
pub(super) fn guarded_start(
    mut config: SessionConfig,
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
    last_word: impl FnOnce() -> Result<(), CoreError> + Send + 'static,
) -> Result<Live, CoreError> {
    let verdict = Arc::new(Mutex::new(None));
    let recorded = Arc::clone(&verdict);
    config.guard_launch(move || {
        last_word().map_err(|error| {
            *recorded.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
            LaunchRefused
        })
    });
    let started = start(config, listener, tasks);
    match verdict.lock().unwrap_or_else(PoisonError::into_inner).take() {
        Some(error) => Err(error),
        None => started,
    }
}

pub(super) fn start(
    config: SessionConfig,
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
) -> Result<Live, CoreError> {
    let wake = Arc::new(Wake {
        listener,
        tasks,
        gate: Mutex::new(Gate::default()),
        idle: Condvar::new(),
    });
    let notified = Arc::clone(&wake);
    let session = Session::spawn(config, Arc::new(move || notified.schedule())).map_err(session_error)?;
    Ok(Live {
        session,
        wake,
        end: None,
    })
}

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

// Where a terminal opens, the same for a shell and a client.
pub(super) struct Setup {
    pub(super) size: TerminalSize,
    pub(super) scrollback_lines: u32,
    pub(super) theme: TerminalTheme,
    pub(super) option_as_alt: TerminalOptionAsAlt,
    pub(super) cwd: Option<String>,
    pub(super) env: Vec<TerminalEnvVar>,
    pub(super) env_remove: Vec<String>,
    pub(super) app_version: String,
}

fn config(request: TerminalRequest) -> Result<SessionConfig, CoreError> {
    let TerminalRequest {
        command,
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
    } = request;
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
    if let TerminalCommand::Cli {
        target,
        route,
        secret,
        tool_path,
        roots_file,
        credential_root,
        script,
    } = command
    {
        let roots_file = given_path(roots_file);
        let open = CliOpen {
            target: &target.into(),
            route: route.into(),
            secret: secret.as_ref().map(ExposeSecret::expose_secret),
            tool: Path::new(&tool_path),
            roots_file: roots_file.as_deref(),
            credential_root: Path::new(&credential_root),
        };
        let launch = match script {
            Some(script) => prepare_script(&open, &script.into()),
            None => prepare(&open),
        }
        .map_err(|error| prepare_error(&error))?;
        config
            .apply_cli(&launch.plan, launch.credentials)
            .map_err(session_error)?;
    }
    Ok(config)
}

pub(super) fn shell_config(setup: Setup) -> Result<SessionConfig, CoreError> {
    let mut config = SessionConfig::new(SessionCommand::LoginShell, setup.size.into());
    config.scrollback_lines = usize::try_from(setup.scrollback_lines).unwrap_or(usize::MAX);
    config.theme = theme(&setup.theme)?;
    config.key_options = KeyOptions {
        option_as_alt: setup.option_as_alt.into(),
        win32_input: false,
    };
    config.cwd = setup.cwd.filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
    config.env = setup
        .env
        .into_iter()
        .map(|variable| (OsString::from(variable.name), OsString::from(variable.value)))
        .collect();
    config.env_remove = setup.env_remove.into_iter().map(OsString::from).collect();
    config.app_version = setup.app_version;
    Ok(config)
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

pub(super) fn pass_gate(level: SafeModeLevel, confirmed: bool) -> Result<(), CoreError> {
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

pub(super) fn session_closed() -> CoreError {
    CoreError::failed("ffi.session_closed", "the session was closed")
}

fn relay_failed(error: &std::io::Error) -> CoreError {
    CoreError::failed(
        "relay.bind_failed",
        format!("the client's relay to the server could not listen: {error}"),
    )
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

fn no_client() -> CoreError {
    CoreError::failed("terminal.no_client", "the connection has no client the terminal opens")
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

// What the session's notify hands to the runtime, so the app's listener never runs on a session thread or under its
// lock (lib.rs, line 1). One call runs at a time, so shut() has one call to wait for.
struct Wake {
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
    gate: Mutex<Gate>,
    idle: Condvar,
}

#[derive(Default)]
struct Gate {
    shut: bool,
    // A task is queued or calling; a wake meanwhile sets `again` instead of starting a second one.
    running: bool,
    again: bool,
    calling: Option<ThreadId>,
}

impl Wake {
    fn schedule(self: &Arc<Self>) {
        {
            let mut gate = self.gate();
            if gate.shut {
                return;
            }
            if gate.running {
                gate.again = true;
                return;
            }
            gate.running = true;
        }
        let wake = Arc::clone(self);
        drop(self.tasks.spawn_task(async move { wake.call() }));
    }

    fn call(&self) {
        loop {
            {
                let mut gate = self.gate();
                gate.again = false;
                if gate.shut {
                    gate.running = false;
                    return;
                }
                gate.calling = Some(thread::current().id());
            }
            // UniFFI panics when the app's callback throws, which loses this wake and not the events.
            if catch_unwind(AssertUnwindSafe(|| self.listener.events_pending())).is_err() {
                tracing::warn!("the app's terminal listener failed, so it was not told about waiting events");
            }
            let mut gate = self.gate();
            gate.calling = None;
            self.idle.notify_all();
            if !gate.again || gate.shut {
                gate.running = false;
                return;
            }
        }
    }

    // Once this returns the listener is never called again. A call running on another thread is waited for; the
    // listener only schedules a drain, so that is short. A drop inside the listener's own call does not wait for itself.
    fn shut(&self) {
        let me = thread::current().id();
        let mut gate = self.gate();
        gate.shut = true;
        while gate.calling.is_some_and(|thread| thread != me) {
            gate = self.idle.wait(gate).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Live {
    pub(crate) fn drain_events(&self) -> Vec<TerminalEvent> {
        self.session
            .drain_events()
            .into_iter()
            .map(TerminalEvent::from)
            .collect()
    }

    pub(crate) fn write_text(&self, text: &str) -> bool {
        self.session.write_text(text)
    }

    pub(crate) fn key(&self, event: &TerminalKeyEvent) -> bool {
        let Some(key) = Key::from_raw(event.key) else {
            tracing::debug!(key = event.key, "a key value libghostty-vt does not know");
            return false;
        };
        self.session.key(&KeyEvent {
            key,
            mods: Mods::from_bits(event.mods),
            consumed_mods: Mods::from_bits(event.consumed_mods),
            action: event.action.into(),
            text: event.text.clone(),
            unshifted: event.unshifted.and_then(char::from_u32),
            composing: event.composing,
            win32: event.win32.map(|win32| Win32Key {
                virtual_key: win32.virtual_key,
                scan_code: win32.scan_code,
                extended: win32.extended,
                unicode_char: win32.unicode_char,
            }),
        })
    }

    pub(crate) fn mouse(&self, event: TerminalMouseEvent, surface: TerminalSurface) -> bool {
        let event = MouseEvent {
            action: event.action.into(),
            button: event.button.map(MouseButton::from),
            mods: Mods::from_bits(event.mods),
            x_px: event.x_px,
            y_px: event.y_px,
        };
        self.session.mouse(&event, surface.into())
    }

    pub(crate) fn focus(&self, gained: bool) -> bool {
        self.session.focus(gained)
    }

    pub(crate) fn accept_clipboard_writes(&self, primary: bool) {
        self.session.accept_clipboard_writes(match primary {
            true => ClipboardTargets::StandardAndPrimary,
            false => ClipboardTargets::Standard,
        });
    }

    pub(crate) fn paste(&self, text: &str, allow_unsafe: bool) -> Result<(), CoreError> {
        self.session.paste(text, allow_unsafe).map_err(session_error)
    }

    pub(crate) fn resize(&self, size: TerminalSize) -> Result<(), CoreError> {
        self.session.resize(size.into()).map_err(session_error)
    }

    pub(crate) fn scroll(&self, target: TerminalScroll) -> Result<(), CoreError> {
        self.session.scroll(target.into()).map_err(session_error)
    }

    pub(crate) fn set_theme(&self, colors: &TerminalTheme) -> Result<(), CoreError> {
        self.session.set_theme(&theme(colors)?).map_err(session_error)
    }

    pub(crate) fn set_option_as_alt(&self, option_as_alt: TerminalOptionAsAlt) {
        self.session.set_key_options(KeyOptions {
            option_as_alt: option_as_alt.into(),
            ..self.session.key_options()
        });
    }

    pub(crate) fn mouse_tracking(&self) -> bool {
        self.session.mouse_tracking()
    }

    pub(crate) fn select(
        &self,
        start: TerminalCellPoint,
        end: TerminalCellPoint,
        rectangle: bool,
    ) -> Result<(), CoreError> {
        self.session
            .select(start.into(), end.into(), rectangle)
            .map_err(session_error)
    }

    pub(crate) fn begin_selection(&self, at: TerminalCellPoint) -> Result<(), CoreError> {
        self.session.begin_selection(at.into()).map_err(session_error)
    }

    pub(crate) fn extend_selection(&self, to: TerminalCellPoint, rectangle: bool) -> Result<bool, CoreError> {
        self.session
            .extend_selection(to.into(), rectangle)
            .map_err(session_error)
    }

    pub(crate) fn end_selection(&self) -> bool {
        self.session.end_selection()
    }

    pub(crate) fn select_word(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_word(at.into()).map_err(session_error)
    }

    pub(crate) fn select_line(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_line(at.into()).map_err(session_error)
    }

    pub(crate) fn select_all(&self) -> Result<bool, CoreError> {
        self.session.select_all().map_err(session_error)
    }

    pub(crate) fn select_last_output(&self) -> Result<bool, CoreError> {
        self.session.select_last_output().map_err(session_error)
    }

    pub(crate) fn has_prompt_marks(&self) -> bool {
        self.session.has_prompt_marks()
    }

    pub(crate) fn clear_selection(&self) {
        self.session.clear_selection();
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.session.has_selection()
    }

    pub(crate) fn selection_text(&self) -> Option<String> {
        self.session.selection_text()
    }

    pub(crate) async fn search(&self, needle: String) -> Result<TerminalSearchState, CoreError> {
        let session = self.session.clone();
        off_the_caller(move || {
            session
                .search(&needle)
                .map(TerminalSearchState::from)
                .map_err(session_error)
        })
        .await
    }

    pub(crate) fn search_state(&self) -> TerminalSearchState {
        let (state, pending) = self.session.search_progress();
        TerminalSearchState {
            pending,
            ..state.into()
        }
    }

    pub(crate) fn search_step(&self, older: bool) -> Result<Option<TerminalSearchMatch>, CoreError> {
        let direction = match older {
            true => SearchDirection::Older,
            false => SearchDirection::Newer,
        };
        self.session
            .search_step(direction)
            .map(|found| found.map(TerminalSearchMatch::from))
            .map_err(session_error)
    }

    pub(crate) fn clear_search(&self) {
        self.session.clear_search();
    }

    pub(crate) async fn text(&self, range: TerminalTextRange) -> Result<String, CoreError> {
        let session = self.session.clone();
        off_the_caller(move || Ok(session.text(range.into()))).await
    }

    pub(crate) fn clear(&self) {
        self.session.clear();
    }

    pub(crate) fn title(&self) -> String {
        self.session.title()
    }

    pub(crate) fn working_directory(&self) -> String {
        self.session.working_directory()
    }

    pub(crate) fn local_working_directory(&self) -> Option<String> {
        let folder = self.session.local_working_directory()?;
        folder.to_str().map(str::to_owned)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.session.pid().unwrap_or_default()
    }

    pub(crate) fn close(&self) {
        self.session.close();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    pub(crate) fn open_view(&self) -> u64 {
        match self.session.open_view() {
            Ok(view) => {
                let view = Box::into_raw(Box::new(TpTermView::new(TermView {
                    view,
                    frame: None,
                    announcement: String::new(),
                    model: TextModel::default(),
                    model_generation: None,
                })));
                view.expose_provenance() as u64
            }
            Err(error) => {
                tracing::debug!(code = error.code(), "no view of the terminal was opened");
                0
            }
        }
    }
}

// The session's one view, with the frame header and the announcement the C side reads. The text model is built from
// the frame the view last fetched, once per generation, so it never holds output the view has not drawn.
pub(crate) struct TermView {
    view: SessionView,
    frame: Option<TpTermFrame>,
    announcement: String,
    model: TextModel,
    model_generation: Option<u64>,
}

impl TermView {
    pub(crate) fn fetch(&mut self) -> Option<&TpTermFrame> {
        let frame = match self.view.fetch() {
            Ok(frame) => frame,
            Err(error) => {
                tracing::debug!(code = error.code(), "a terminal frame could not be read");
                return None;
            }
        };
        self.frame = packed(frame);
        self.frame.as_ref()
    }

    pub(crate) fn announcement(&mut self) -> Option<&[u8]> {
        self.announcement = self.view.announcement()?;
        Some(self.announcement.as_bytes())
    }

    // One empty line before the first fetch.
    fn model(&mut self) -> &TextModel {
        if let Some(frame) = self.view.last_frame()
            && self.model_generation != Some(frame.generation)
        {
            self.model = TextModel::from_frame(frame);
            self.model_generation = Some(frame.generation);
        }
        &self.model
    }

    pub(crate) fn text(&mut self) -> (&[u8], u64) {
        let model = self.model();
        (model.text().as_bytes(), utf16(model.len().utf16))
    }

    pub(crate) fn line_count(&mut self) -> u64 {
        u64::try_from(self.model().line_count()).unwrap_or(u64::MAX)
    }

    pub(crate) fn line_range(&mut self, line: u64) -> Option<(u64, u64)> {
        let line = usize::try_from(line).ok()?;
        let model = self.model();
        Some((utf16(model.line_start(line)?.utf16), utf16(model.line_end(line)?.utf16)))
    }

    pub(crate) fn line_at(&mut self, offset: u64) -> Option<u64> {
        let line = self.model().line_at(usize::try_from(offset).ok()?, TextUnit::Utf16)?;
        u64::try_from(line).ok()
    }

    pub(crate) fn slice(&mut self, start: u64, end: u64) -> Option<&[u8]> {
        let (start, end) = (usize::try_from(start).ok()?, usize::try_from(end).ok()?);
        self.model().slice(start, end, TextUnit::Utf16).map(str::as_bytes)
    }

    pub(crate) fn cell_offset(&mut self, x: u32, y: u32) -> Option<u64> {
        let at = CellPoint {
            x: u16::try_from(x).ok()?,
            y,
        };
        Some(utf16(self.model().cell_offset(at)?.utf16))
    }

    pub(crate) fn offset_cell(&mut self, offset: u64) -> Option<TpTermCellRect> {
        let rect = self.model().cell_at(usize::try_from(offset).ok()?, TextUnit::Utf16)?;
        Some(cell_rect(rect))
    }

    pub(crate) fn range_rects(&mut self, start: u64, end: u64) -> Vec<TpTermCellRect> {
        let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
            return Vec::new();
        };
        self.model()
            .rects(start, end, TextUnit::Utf16)
            .into_iter()
            .map(cell_rect)
            .collect()
    }

    pub(crate) fn caret(&mut self) -> Option<u64> {
        self.model().caret().map(|caret| utf16(caret.utf16))
    }

    pub(crate) fn selection(&mut self) -> Option<(u64, u64)> {
        let (start, end) = self.model().selection()?;
        Some((utf16(start.utf16), utf16(end.utf16)))
    }

    pub(crate) fn link_uri(&mut self, id: u32) -> Option<&[u8]> {
        self.view.last_frame()?.link_uri(id).map(str::as_bytes)
    }
}

fn utf16(offset: usize) -> u64 {
    u64::try_from(offset).unwrap_or(u64::MAX)
}

fn cell_rect(rect: tablepro_terminal::CellRect) -> TpTermCellRect {
    TpTermCellRect {
        x: rect.x.into(),
        y: rect.y,
        width: rect.width.into(),
        height: rect.height.into(),
    }
}

// The header points into the view's own buffers, which FrameRow and FrameCell lay out as TpTermRow and TpTermCell do.
fn packed(frame: &Frame) -> Option<TpTermFrame> {
    let cursor = &frame.cursor;
    let flag = |set: bool, bit: u32| if set { bit } else { 0 };
    Some(TpTermFrame {
        generation: frame.generation,
        scrollbar_total: frame.scrollbar.total,
        scrollbar_offset: frame.scrollbar.offset,
        scrollbar_len: frame.scrollbar.len,
        foreground: frame.foreground,
        background: frame.background,
        screen: frame.screen,
        cols: u32::from(frame.cols),
        rows: u32::from(frame.rows),
        cursor_x: u32::from(cursor.x),
        cursor_y: u32::from(cursor.y),
        cursor_color: cursor.color,
        cursor_style: u32::from(cursor.style as u8),
        cursor_flags: flag(cursor.visible, TP_TERM_CURSOR_VISIBLE)
            | flag(cursor.blinking, TP_TERM_CURSOR_BLINKING)
            | flag(cursor.in_viewport, TP_TERM_CURSOR_IN_VIEWPORT)
            | flag(cursor.password_input, TP_TERM_CURSOR_PASSWORD_INPUT)
            | flag(cursor.pending_wrap, TP_TERM_CURSOR_PENDING_WRAP),
        full_redraw: u32::from(frame.full_redraw),
        row_count: u32::try_from(frame.row_data().len()).ok()?,
        cell_count: u32::try_from(frame.cells().len()).ok()?,
        text_len: u32::try_from(frame.text().len()).ok()?,
        row_data: frame.row_data().as_ptr().cast::<TpTermRow>(),
        cells: frame.cells().as_ptr().cast::<TpTermCell>(),
        text: frame.text().as_ptr(),
        links: match frame.links().is_empty() {
            true => std::ptr::null(),
            false => frame.links().as_ptr(),
        },
        link_count: u32::try_from(frame.links().len()).ok()?,
        link_id_count: u32::try_from(frame.link_count()).ok()?,
    })
}

fn theme(colors: &TerminalTheme) -> Result<Theme, CoreError> {
    if colors.palette.len() > PALETTE_LEN {
        return Err(CoreError::failed(
            "terminal.invalid_theme",
            format!("a palette holds {PALETTE_LEN} colors, not {}", colors.palette.len()),
        ));
    }
    let mut theme = Theme {
        foreground: colors.foreground.into(),
        background: colors.background.into(),
        cursor: colors.cursor.map(Rgb::from),
        ..Theme::default()
    };
    for (slot, color) in theme.palette.iter_mut().zip(&colors.palette) {
        *slot = (*color).into();
    }
    Ok(theme)
}

fn given_path(path: Option<String>) -> Option<PathBuf> {
    path.filter(|path| !path.is_empty()).map(PathBuf::from)
}

fn failure(codes: &[&str], message: String, path: Option<&Path>, detail: TerminalFailureInfo) -> CoreError {
    let info = ErrorInfo {
        path: path.map(|path| path.to_string_lossy().into_owned()),
        terminal: (detail != TerminalFailureInfo::default()).then_some(detail),
        ..ErrorInfo::plain(codes, message)
    };
    CoreError::Failed { info: Box::new(info) }
}

pub(super) fn session_error(error: SessionError) -> CoreError {
    let mut codes = vec![error.code()];
    codes.extend(error.cause_code());
    let limit_bytes = match &error {
        SessionError::PasteTooLarge { limit, .. } | SessionError::InputFull { limit, .. } => {
            Some(u64::try_from(*limit).unwrap_or(u64::MAX))
        }
        _ => None,
    };
    let path = match &error {
        SessionError::NoShell(error) => program_path(error),
        SessionError::CredentialsFailed(error) => credential_path(error),
        _ => None,
    };
    let detail = TerminalFailureInfo {
        limit_bytes,
        ..TerminalFailureInfo::default()
    };
    failure(&codes, error.to_string(), path, detail)
}

fn refusal(refusal: &CliRefusal) -> CoreError {
    let mut detail = TerminalFailureInfo::default();
    let mut path = None;
    match refusal {
        CliRefusal::ControlCharacter { field }
        | CliRefusal::MissingField { field }
        | CliRefusal::NotAbsolute { field } => {
            detail.field = Some((*field).into());
        }
        CliRefusal::MissingFile { path: file } => path = Some(file.as_path()),
        CliRefusal::TlsModeUnsupported { client, mode } => {
            detail.client = Some((*client).into());
            detail.tls_mode = Some(TlsModeTag::from(*mode));
        }
        CliRefusal::ServerNameUnsupported { client }
        | CliRefusal::HostListUnsupported { client }
        | CliRefusal::ClientIdentityUnsupported { client }
        | CliRefusal::CaFileUnsupported { client }
        | CliRefusal::HostsNotRelayed { client }
        | CliRefusal::HostUnsupported { client }
        | CliRefusal::FileModeUnsupported { client } => {
            detail.client = Some((*client).into());
        }
        CliRefusal::TrustRootsMissing { mode } => detail.tls_mode = Some(TlsModeTag::from(*mode)),
        CliRefusal::RouteUnsupported { .. } | CliRefusal::NoNativePort { .. } => {}
    }
    failure(&[refusal.code()], refusal.to_string(), path, detail)
}

fn prepare_error(error: &CliPrepareError) -> CoreError {
    match error {
        CliPrepareError::Refused(refused) => refusal(refused),
        CliPrepareError::Program(error) => program_error(error),
        CliPrepareError::Credentials(error) => credential_error(error),
    }
}

fn program_error(error: &ProgramError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        program_path(error),
        TerminalFailureInfo::default(),
    )
}

fn credential_error(error: &CredentialError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        credential_path(error),
        TerminalFailureInfo::default(),
    )
}

fn program_path(error: &ProgramError) -> Option<&Path> {
    match error {
        ProgramError::NotAbsolute { path } | ProgramError::NotExecutable { path } => Some(path),
        ProgramError::NotFound(_) => None,
    }
}

fn credential_path(error: &CredentialError) -> Option<&Path> {
    match error {
        CredentialError::NotAbsolute { path }
        | CredentialError::NotADirectory { path }
        | CredentialError::OtherOwner { path }
        | CredentialError::OpenToOthers { path }
        | CredentialError::Io { path, .. } => Some(path),
        CredentialError::InvalidName { .. } => None,
    }
}

impl From<SessionEvent> for TerminalEvent {
    fn from(event: SessionEvent) -> Self {
        match event {
            SessionEvent::Redraw => Self::Redraw,
            SessionEvent::TitleChanged { title } => Self::TitleChanged { title },
            SessionEvent::WorkingDirectory { uri } => Self::WorkingDirectory { uri },
            SessionEvent::Bell => Self::Bell,
            SessionEvent::ClipboardWrite { text, primary } => Self::ClipboardWrite { text, primary },
            SessionEvent::Notification { title, body } => Self::Notification { title, body },
            SessionEvent::Exited { code, signal } => Self::Exited {
                exit_code: code,
                exit_signal: signal,
            },
        }
    }
}

impl From<TerminalSize> for TermSize {
    fn from(size: TerminalSize) -> Self {
        Self {
            cols: size.cols,
            rows: size.rows,
            cell_width_px: size.cell_width_px,
            cell_height_px: size.cell_height_px,
        }
    }
}

impl From<TerminalColor> for Rgb {
    fn from(color: TerminalColor) -> Self {
        Self::new(color.red, color.green, color.blue)
    }
}

impl From<TerminalOptionAsAlt> for OptionAsAlt {
    fn from(option: TerminalOptionAsAlt) -> Self {
        match option {
            TerminalOptionAsAlt::Off => Self::None,
            TerminalOptionAsAlt::Left => Self::Left,
            TerminalOptionAsAlt::Right => Self::Right,
            TerminalOptionAsAlt::Both => Self::Both,
        }
    }
}

impl From<TerminalKeyAction> for KeyAction {
    fn from(action: TerminalKeyAction) -> Self {
        match action {
            TerminalKeyAction::Press => Self::Press,
            TerminalKeyAction::Repeat => Self::Repeat,
            TerminalKeyAction::Release => Self::Release,
        }
    }
}

impl From<TerminalMouseAction> for MouseAction {
    fn from(action: TerminalMouseAction) -> Self {
        match action {
            TerminalMouseAction::Press => Self::Press,
            TerminalMouseAction::Release => Self::Release,
            TerminalMouseAction::Motion => Self::Motion,
        }
    }
}

impl From<TerminalMouseButton> for MouseButton {
    fn from(button: TerminalMouseButton) -> Self {
        match button {
            TerminalMouseButton::Left => Self::Left,
            TerminalMouseButton::Right => Self::Right,
            TerminalMouseButton::Middle => Self::Middle,
            TerminalMouseButton::Four => Self::Four,
            TerminalMouseButton::Five => Self::Five,
            TerminalMouseButton::Six => Self::Six,
            TerminalMouseButton::Seven => Self::Seven,
            TerminalMouseButton::Eight => Self::Eight,
            TerminalMouseButton::Nine => Self::Nine,
            TerminalMouseButton::Ten => Self::Ten,
            TerminalMouseButton::Eleven => Self::Eleven,
        }
    }
}

impl From<TerminalSurface> for SurfaceSize {
    fn from(surface: TerminalSurface) -> Self {
        Self {
            width_px: surface.width_px,
            height_px: surface.height_px,
            cell_width_px: surface.cell_width_px,
            cell_height_px: surface.cell_height_px,
            padding_top_px: surface.padding_top_px,
            padding_bottom_px: surface.padding_bottom_px,
            padding_left_px: surface.padding_left_px,
            padding_right_px: surface.padding_right_px,
        }
    }
}

impl From<TerminalScroll> for ScrollTarget {
    fn from(target: TerminalScroll) -> Self {
        match target {
            TerminalScroll::Top => Self::Top,
            TerminalScroll::Bottom => Self::Bottom,
            TerminalScroll::Delta { rows } => Self::Delta(rows),
            TerminalScroll::Row { index } => Self::Row(index),
            TerminalScroll::Prompt { count } => Self::Prompt(count),
        }
    }
}

impl From<TerminalCellPoint> for CellPoint {
    fn from(point: TerminalCellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

impl From<CellPoint> for TerminalCellPoint {
    fn from(point: CellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

impl From<SearchState> for TerminalSearchState {
    fn from(state: SearchState) -> Self {
        Self {
            total: count(state.total),
            selected: state.selected.map(count),
            pending: false,
        }
    }
}

impl From<SearchMatch> for TerminalSearchMatch {
    fn from(found: SearchMatch) -> Self {
        Self {
            index: count(found.index),
            total: count(found.total),
            start: found.start.map(TerminalCellPoint::from),
            end: found.end.map(TerminalCellPoint::from),
        }
    }
}

impl From<TerminalTextRange> for TextRange {
    fn from(range: TerminalTextRange) -> Self {
        match range {
            TerminalTextRange::Viewport => Self::Viewport,
            TerminalTextRange::Scrollback => Self::Scrollback,
            TerminalTextRange::Selection => Self::Selection,
        }
    }
}

impl From<TerminalCliTarget> for CliTarget {
    fn from(target: TerminalCliTarget) -> Self {
        Self {
            engine: target.engine.into(),
            host: target.host,
            port: target.port,
            database: target.database,
            user: target.user,
            tls: target.tls.into(),
            redis_database: target.redis_database,
            relay_port: target.relay_port,
            mongo: target.mongo.map(Into::into).unwrap_or_default(),
            oracle: target.oracle.map(Into::into).unwrap_or_default(),
        }
    }
}

impl From<TerminalCliScript> for CliScript {
    fn from(script: TerminalCliScript) -> Self {
        Self {
            sql: script.sql,
            database: script.database,
            schema: script.schema,
        }
    }
}

impl From<TerminalCliMongo> for CliMongo {
    fn from(mongo: TerminalCliMongo) -> Self {
        let named = |name: Option<String>| name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty());
        Self {
            auth_database: named(mongo.auth_database),
            seed_list: mongo.seed_list,
            replica_set: named(mongo.replica_set),
            more_hosts: mongo
                .more_hosts
                .into_iter()
                .map(|member| CliHost {
                    host: member.host,
                    port: member.port,
                })
                .collect(),
            options: mongo
                .options
                .into_iter()
                .map(|option| CliMongoOption {
                    name: option.name,
                    value: option.value,
                })
                .collect(),
        }
    }
}

impl From<TerminalCliOracle> for CliOracle {
    fn from(oracle: TerminalCliOracle) -> Self {
        Self {
            sid: oracle.sid,
            role: match oracle.role {
                TerminalCliOracleRole::Normal => CliOracleRole::Normal,
                TerminalCliOracleRole::SysDba => CliOracleRole::SysDba,
                TerminalCliOracleRole::SysOper => CliOracleRole::SysOper,
            },
            encryption: match oracle.encryption {
                TerminalCliOracleEncryption::Rejected => CliOracleEncryption::Rejected,
                TerminalCliOracleEncryption::Accepted => CliOracleEncryption::Accepted,
                TerminalCliOracleEncryption::Requested => CliOracleEncryption::Requested,
                TerminalCliOracleEncryption::Required => CliOracleEncryption::Required,
            },
        }
    }
}

impl From<TerminalCliTls> for CliTls {
    fn from(tls: TerminalCliTls) -> Self {
        Self {
            mode: tls.mode.into(),
            ca_file: given_path(tls.ca_file),
            client_cert: given_path(tls.client_cert),
            client_key: given_path(tls.client_key),
            server_name: tls.server_name.filter(|name| !name.is_empty()),
            // The macOS app's sessions are its own, and its target has no field for either.
            channel_binding: false,
            certificate_login: false,
        }
    }
}

impl From<TerminalCliEngine> for CliEngine {
    fn from(engine: TerminalCliEngine) -> Self {
        match engine {
            TerminalCliEngine::Postgres => Self::Postgres,
            TerminalCliEngine::MySql => Self::MySql,
            TerminalCliEngine::MariaDb => Self::MariaDb,
            TerminalCliEngine::Sqlite => Self::Sqlite,
            TerminalCliEngine::Redis => Self::Redis,
            TerminalCliEngine::MongoDb => Self::MongoDb,
            TerminalCliEngine::ClickHouse => Self::ClickHouse,
            TerminalCliEngine::SqlServer => Self::SqlServer,
            TerminalCliEngine::Oracle => Self::Oracle,
        }
    }
}

impl From<TerminalCliRoute> for CliRoute {
    fn from(route: TerminalCliRoute) -> Self {
        match route {
            TerminalCliRoute::Direct => Self::Direct,
            TerminalCliRoute::SshTunnel => Self::SshTunnel,
            TerminalCliRoute::Socks => Self::Socks,
            TerminalCliRoute::CloudSql => Self::CloudSql,
            TerminalCliRoute::Cloudflare => Self::Cloudflare,
            TerminalCliRoute::TunnelCommand => Self::TunnelCommand,
            TerminalCliRoute::RemoteFile => Self::RemoteFile,
        }
    }
}

impl From<CliEngine> for TerminalCliEngine {
    fn from(engine: CliEngine) -> Self {
        match engine {
            CliEngine::Postgres => Self::Postgres,
            CliEngine::MySql => Self::MySql,
            CliEngine::MariaDb => Self::MariaDb,
            CliEngine::Sqlite => Self::Sqlite,
            CliEngine::Redis => Self::Redis,
            CliEngine::MongoDb => Self::MongoDb,
            CliEngine::ClickHouse => Self::ClickHouse,
            CliEngine::SqlServer => Self::SqlServer,
            CliEngine::Oracle => Self::Oracle,
        }
    }
}

impl From<CliRoute> for TerminalCliRoute {
    fn from(route: CliRoute) -> Self {
        match route {
            CliRoute::Direct => Self::Direct,
            CliRoute::SshTunnel => Self::SshTunnel,
            CliRoute::Socks => Self::Socks,
            CliRoute::CloudSql => Self::CloudSql,
            CliRoute::Cloudflare => Self::Cloudflare,
            CliRoute::TunnelCommand => Self::TunnelCommand,
            CliRoute::RemoteFile => Self::RemoteFile,
        }
    }
}

impl From<CliGate> for TerminalCliGate {
    fn from(gate: CliGate) -> Self {
        match gate {
            CliGate::Run => Self::Run,
            CliGate::Confirm { asks_for_proof } => Self::Confirm { asks_for_proof },
            CliGate::Refuse => Self::Refuse,
        }
    }
}

impl From<TerminalCliFlavour> for CliFlavour {
    fn from(flavour: TerminalCliFlavour) -> Self {
        match flavour {
            TerminalCliFlavour::MySql => Self::MySql,
            TerminalCliFlavour::MariaDb => Self::MariaDb,
            TerminalCliFlavour::GoSqlcmd => Self::GoSqlcmd,
            TerminalCliFlavour::OdbcSqlcmd => Self::OdbcSqlcmd,
            TerminalCliFlavour::Unidentified => Self::Unidentified,
        }
    }
}

impl From<CliFlavour> for TerminalCliFlavour {
    fn from(flavour: CliFlavour) -> Self {
        match flavour {
            CliFlavour::MySql => Self::MySql,
            CliFlavour::MariaDb => Self::MariaDb,
            CliFlavour::GoSqlcmd => Self::GoSqlcmd,
            CliFlavour::OdbcSqlcmd => Self::OdbcSqlcmd,
            CliFlavour::Unidentified => Self::Unidentified,
        }
    }
}

impl From<CliField> for TerminalCliField {
    fn from(field: CliField) -> Self {
        match field {
            CliField::Host => Self::Host,
            CliField::User => Self::User,
            CliField::Database => Self::Database,
            CliField::Password => Self::Password,
            CliField::ServerName => Self::ServerName,
            CliField::CaFile => Self::CaFile,
            CliField::ClientCert => Self::ClientCert,
            CliField::ClientKey => Self::ClientKey,
            CliField::RootsFile => Self::RootsFile,
            CliField::CredentialDir => Self::CredentialDir,
        }
    }
}

impl From<CliClient> for TerminalCliClient {
    fn from(client: CliClient) -> Self {
        match client {
            CliClient::Psql => Self::Psql,
            CliClient::MySql => Self::MySql,
            CliClient::MariaDb => Self::MariaDb,
            CliClient::MySqlUnidentified => Self::MySqlUnidentified,
            CliClient::RedisCli => Self::RedisCli,
            CliClient::Sqlite3 => Self::Sqlite3,
            CliClient::Mongosh => Self::Mongosh,
            CliClient::ClickHouseClient => Self::ClickHouseClient,
            CliClient::Sqlcmd => Self::Sqlcmd,
            CliClient::SqlcmdUnidentified => Self::SqlcmdUnidentified,
            CliClient::Sqlplus => Self::Sqlplus,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{OnceLock, Weak, mpsc};

    use tablepro_core::TlsMode;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    struct Calls(Box<dyn Fn() + Send + Sync>);

    impl TerminalListener for Calls {
        fn events_pending(&self) {
            (self.0)();
        }
    }

    fn wake(listener: impl Fn() + Send + Sync + 'static) -> Arc<Wake> {
        Arc::new(Wake {
            listener: Box::new(Calls(Box::new(listener))),
            tasks: crate::runtime::tasks().unwrap(),
            gate: Mutex::new(Gate::default()),
            idle: Condvar::new(),
        })
    }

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
            open: super::super::sample_open("/bin/sh", folder.join("credentials").to_str().unwrap(), confirmed),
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

    #[test]
    fn a_refusal_about_a_tls_mode_names_the_mode() {
        let detail = |refused: CliRefusal| match refusal(&refused) {
            CoreError::Failed { info } => info.terminal,
            CoreError::Cancelled => panic!("cancelled"),
        };

        let unsupported = detail(CliRefusal::TlsModeUnsupported {
            client: CliClient::MariaDb,
            mode: TlsMode::Prefer,
        });
        let missing = detail(CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyCa,
        });

        assert_eq!(
            unsupported,
            Some(TerminalFailureInfo {
                client: Some(TerminalCliClient::MariaDb),
                tls_mode: Some(TlsModeTag::Prefer),
                ..TerminalFailureInfo::default()
            })
        );
        assert_eq!(
            missing,
            Some(TerminalFailureInfo {
                tls_mode: Some(TlsModeTag::VerifyCa),
                ..TerminalFailureInfo::default()
            })
        );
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
                open: super::super::sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), true),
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
                open: super::super::sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), true),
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

    #[test]
    fn a_shut_wake_never_reaches_the_listener() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let wake = wake(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });

        wake.call();
        wake.shut();
        wake.call();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_waits_for_a_call_running_on_another_thread() {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (entered, released) = (Mutex::new(entered), Mutex::new(released));
        let wake = wake(move || {
            entered.lock().unwrap().send(()).unwrap();
            released.lock().unwrap().recv().unwrap();
        });
        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.call()
        });
        has_entered.recv_timeout(WAIT).unwrap();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();

        assert!(waited);
        shutting.join().unwrap();
        calling.join().unwrap();
    }

    #[test]
    fn a_drop_inside_the_listener_does_not_wait_for_itself() {
        let slot = Arc::new(OnceLock::<Weak<Wake>>::new());
        let inside = Arc::clone(&slot);
        let wake = wake(move || {
            if let Some(wake) = inside.get().and_then(Weak::upgrade) {
                wake.shut();
            }
        });
        slot.set(Arc::downgrade(&wake)).unwrap();
        let (done, finished) = mpsc::channel();

        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || {
                wake.call();
                done.send(()).unwrap();
            }
        });

        finished.recv_timeout(WAIT).unwrap();
        calling.join().unwrap();
        assert!(wake.gate().shut);
    }

    // A listener whose first call holds until released, counting its calls and how many ran at once.
    struct Held {
        calls: AtomicUsize,
        running: AtomicUsize,
        most: AtomicUsize,
        entered: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    fn held() -> (Arc<Wake>, Arc<Held>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let held = Arc::new(Held {
            calls: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
            entered: Mutex::new(entered),
            release: Mutex::new(released),
        });
        let seen = Arc::clone(&held);
        let wake = wake(move || {
            let now = seen.running.fetch_add(1, Ordering::SeqCst) + 1;
            seen.most.fetch_max(now, Ordering::SeqCst);
            if seen.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                seen.entered.lock().unwrap().send(()).unwrap();
                seen.release.lock().unwrap().recv().unwrap();
            }
            seen.running.fetch_sub(1, Ordering::SeqCst);
        });
        (wake, held, has_entered, release)
    }

    fn settle(held: &Held, calls: usize) {
        let deadline = std::time::Instant::now() + WAIT;
        while held.calls.load(Ordering::SeqCst) < calls && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn a_wake_during_a_call_runs_the_listener_once_after_it_and_never_beside_it() {
        let (wake, held, has_entered, release) = held();

        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();
        wake.schedule();
        thread::sleep(Duration::from_millis(100));
        let during = held.calls.load(Ordering::SeqCst);
        release.send(()).unwrap();
        settle(&held, 2);

        assert_eq!(during, 1);
        assert_eq!(held.calls.load(Ordering::SeqCst), 2);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_with_a_wake_waiting_behind_a_call_returns_only_after_it_and_runs_no_more() {
        let (wake, held, has_entered, release) = held();
        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();
        shutting.join().unwrap();
        let running_after_shut = held.running.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));

        assert!(waited);
        assert_eq!(running_after_shut, 0);
        assert_eq!(held.calls.load(Ordering::SeqCst), 1);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }
}
