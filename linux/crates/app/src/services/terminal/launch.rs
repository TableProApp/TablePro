use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{Credentials, TlsConfig, TlsMode};
use tablepro_process::ToolFamily;
use tablepro_session::health::SessionHealth;
use tablepro_session::{ClientRelay, ClientRelayError, ConnectRequest, RelayPeer, RequestTarget, Session};
use tablepro_terminal::{
    CliEngine, CliGate, CliLaunch, CliOpen, CliPrepareError, CliRefusal, CliRoute, CliScript, CliTarget,
    CredentialError, CredentialRoot, LaunchRefused, SessionCommand, SessionConfig, SessionDir, SessionError, TermSize,
    check_cli, cli_route, plan_cli, plan_cli_script, prepare, prepare_script, refused_by_every_client, same_client,
};

use super::flatpak_tool::{self, ToolLookup};
use super::offer::{
    client_engine, client_names, client_target, flavour_of, gate_of, mark_relayed, relay_reachable, relayed,
    session_route,
};

const ROOTS_FILE: &str = "roots.pem";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenRefusal {
    Closed,
    ReadOnly,
    Route(CliRoute),
    Check(CliRefusal),
    NoClient,
    NotFound,
    HostUnavailable,
    Keyring(&'static str),
    Roots(&'static str),
    Prepare(CliPrepareError),
    Credentials(CredentialError),
    Session(&'static str),
    SandboxedFile,
    RelayUnreachable,
    Relay(&'static str),
}

impl OpenRefusal {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Closed => "terminal.session_closed",
            Self::ReadOnly => "terminal.read_only_connection",
            Self::Route(_) => "cli.route_unsupported",
            Self::Check(refusal) => refusal.code(),
            Self::NoClient => "terminal.no_client",
            Self::NotFound => "terminal.client_not_found",
            Self::HostUnavailable => "flatpak.host_unavailable",
            Self::Keyring(code) | Self::Roots(code) | Self::Session(code) => code,
            Self::Prepare(error) => error.code(),
            Self::Credentials(error) => error.code(),
            Self::SandboxedFile => "terminal.sandboxed_file",
            Self::RelayUnreachable => "terminal.relay_unreachable",
            Self::Relay(code) => code,
        }
    }

    // The heading and the sentence an alert shows, naming the client and, where it decided, the TLS mode.
    pub(crate) fn wording(&self, client: &str) -> (String, String) {
        let title = crate::i18n::gettext_f("Could Not Open {client}", &[("client", client)]);
        let text = match self {
            Self::Closed => crate::i18n::gettext("The connection was closed."),
            Self::ReadOnly => crate::i18n::gettext(
                "The connection is read-only, and a command-line client can change data. Change its Safe Mode level \
                 to open one.",
            ),
            Self::Route(route) => route_text(*route),
            Self::Check(refusal) | Self::Prepare(CliPrepareError::Refused(refusal)) => refusal_text(refusal, client),
            Self::NoClient => crate::i18n::gettext("This connection has no command-line client the terminal opens."),
            Self::NotFound => crate::i18n::gettext_f(
                "{client} was not found. Install it, or add the folder it is in to PATH in your shell’s startup file.",
                &[("client", client)],
            ),
            Self::HostUnavailable => crate::i18n::gettext(
                "This installation is not allowed to run programs outside its sandbox, where the client is.",
            ),
            Self::Keyring(_) => crate::i18n::gettext("The saved password could not be read from the keyring."),
            Self::Roots(_) => crate::i18n::gettext("The trusted certificates could not be written for the client."),
            Self::Prepare(CliPrepareError::Program(_)) => crate::i18n::gettext_f(
                "{client} could not be run. Check that it is installed and can be run.",
                &[("client", client)],
            ),
            Self::Prepare(CliPrepareError::Credentials(_)) | Self::Credentials(_) => {
                crate::i18n::gettext("The client’s login files could not be written.")
            }
            Self::Session(_) => crate::i18n::gettext("The terminal could not start the client."),
            Self::SandboxedFile => crate::i18n::gettext_f(
                "A file the connection uses is inside the sandbox, where {client} on your computer cannot open it. \
                 Keep it in your home folder or on a mounted drive.",
                &[("client", client)],
            ),
            Self::RelayUnreachable => crate::i18n::gettext_f(
                "{client} runs on your computer, outside the sandbox, and this installation does not share the \
                 network with it, so {client} cannot reach the connection’s SSH tunnel.",
                &[("client", client)],
            ),
            Self::Relay(_) => {
                crate::i18n::gettext("The terminal could not open a port for the client to reach the SSH tunnel.")
            }
        };
        (title, text)
    }
}

fn route_text(route: CliRoute) -> String {
    match route {
        CliRoute::SshTunnel => crate::i18n::gettext(
            "The connection goes through an SSH tunnel, which the client cannot reach the server through.",
        ),
        _ => crate::i18n::gettext(
            "The connection goes through a relay, which the client cannot reach the server through.",
        ),
    }
}

fn mode_name(mode: TlsMode) -> String {
    match mode {
        TlsMode::Disable => crate::i18n::gettext("Disable"),
        TlsMode::Prefer => crate::i18n::gettext("Prefer"),
        TlsMode::Require => crate::i18n::gettext("Require"),
        TlsMode::VerifyCa => crate::i18n::gettext("Verify CA"),
        TlsMode::VerifyFull => crate::i18n::gettext("Verify full"),
        TlsMode::Strict => crate::i18n::gettext("Strict"),
    }
}

fn refusal_text(refusal: &CliRefusal, client: &str) -> String {
    match refusal {
        CliRefusal::TlsModeUnsupported { mode, .. } => crate::i18n::gettext_f(
            "{client} cannot keep the connection’s TLS mode, {mode}.",
            &[("client", client), ("mode", &mode_name(*mode))],
        ),
        CliRefusal::TrustRootsMissing { mode } => crate::i18n::gettext_f(
            "TLS mode {mode} checks the server’s certificate, and no trusted certificates were found to check it with.",
            &[("mode", &mode_name(*mode))],
        ),
        CliRefusal::ServerNameUnsupported { .. } => crate::i18n::gettext_f(
            "{client} cannot check the server name this connection’s TLS settings ask for.",
            &[("client", client)],
        ),
        CliRefusal::HostListUnsupported { .. } => crate::i18n::gettext_f(
            "{client} would read the comma in the host as a list of hosts.",
            &[("client", client)],
        ),
        CliRefusal::NoNativePort { .. } => crate::i18n::gettext_f(
            "{client} uses ClickHouse’s native protocol, whose port TablePro knows only for a direct connection on \
             HTTP port 8123, 8443 or 443.",
            &[("client", client)],
        ),
        CliRefusal::ClientIdentityUnsupported { .. } => crate::i18n::gettext_f(
            "{client} cannot send the connection’s client certificate.",
            &[("client", client)],
        ),
        CliRefusal::CaFileUnsupported { .. } => crate::i18n::gettext_f(
            "{client} checks certificates against the system’s trusted roots and cannot use the connection’s CA file.",
            &[("client", client)],
        ),
        CliRefusal::HostsNotRelayed { .. } => crate::i18n::gettext_f(
            "{client} reaches one server through the tunnel, and the connection names several hosts or a DNS seed \
             list.",
            &[("client", client)],
        ),
        CliRefusal::RouteUnsupported { route } => route_text(*route),
        CliRefusal::FileModeUnsupported { .. } => {
            crate::i18n::gettext_f("{client} cannot run a file.", &[("client", client)])
        }
        // Only sqlite3's plan names the database as a file; another client's is a certificate or key.
        CliRefusal::MissingFile { path } if client == "sqlite3" => crate::i18n::gettext_f(
            "The database file {path} is missing.",
            &[("path", &path.display().to_string())],
        ),
        CliRefusal::MissingFile { path } => {
            crate::i18n::gettext_f("The file {path} is missing.", &[("path", &path.display().to_string())])
        }
        CliRefusal::ControlCharacter { .. }
        | CliRefusal::MissingField { .. }
        | CliRefusal::NotAbsolute { .. }
        | CliRefusal::HostUnsupported { .. } => crate::i18n::gettext_f(
            "{client} cannot take the connection’s settings as they are.",
            &[("client", client)],
        ),
    }
}

// Each client open checks Safe Mode, the route and the target in this order, before any secret is read.
#[derive(Debug, Clone)]
pub(crate) struct Prechecked {
    pub engine: CliEngine,
    pub names: Vec<&'static str>,
    pub family: ToolFamily,
    pub gate: CliGate,
    // The name asked for; None lets each open pick among `names` again, as Reopen does.
    pub requested: Option<String>,
    // The user answered a Confirm level's question for this open.
    pub confirmed: bool,
    // The file the client runs in place of its prompt (core ADR 0145).
    pub script: Option<Arc<CliScript>>,
}

impl Prechecked {
    pub(crate) fn running(mut self, script: Option<Arc<CliScript>>) -> Result<Self, OpenRefusal> {
        if script.is_some() && !self.engine.runs_files() {
            return Err(OpenRefusal::NoClient);
        }
        self.script = script;
        Ok(self)
    }

    pub(crate) fn client(&self) -> &'static str {
        self.names.first().copied().unwrap_or_default()
    }

    // What a question names before the lookup picked one: the client, or each the open may find.
    pub(crate) fn candidates(&self) -> String {
        match self.names.as_slice() {
            [first, second] => crate::i18n::gettext_f("{first} or {second}", &[("first", first), ("second", second)]),
            names => names.join(", "),
        }
    }
}

// `client` names one client, or None for the first the session offers.
pub(crate) fn precheck(session: &Session, client: Option<&str>) -> Result<Prechecked, OpenRefusal> {
    if session.is_shut_down() {
        return Err(OpenRefusal::Closed);
    }
    let gate = gate_of(session.safe_mode());
    if gate == CliGate::Refuse {
        return Err(OpenRefusal::ReadOnly);
    }
    let engine = client_engine(
        &session.metadata().driver_id,
        session.server_info().map(|info| info.product),
    )
    .ok_or(OpenRefusal::NoClient)?;
    let route = session_route(session.ssh_config().is_some());
    if !relay_reachable(route) {
        return Err(OpenRefusal::RelayUnreachable);
    }
    cli_route(route, relayed(route)).map_err(|_| OpenRefusal::Route(route))?;
    let (mut target, _) = client_target(session, &session.current_request()).ok_or(OpenRefusal::NoClient)?;
    target.engine = engine;
    mark_relayed(&mut target, route);
    let (offered, family) = client_names(&target);
    let names = match client {
        None if offered.is_empty() => return Err(first_refusal(&target)),
        None => offered,
        Some(name) => {
            let named: Vec<_> = offered
                .into_iter()
                .filter(|offered| same_client(offered, name))
                .collect();
            if named.is_empty() {
                return Err(check_cli(&target, flavour_of(name))
                    .err()
                    .map_or(OpenRefusal::NoClient, OpenRefusal::Check));
            }
            named
        }
    };
    Ok(Prechecked {
        engine,
        names,
        family,
        gate,
        requested: client.map(str::to_owned),
        confirmed: false,
        script: None,
    })
}

fn first_refusal(target: &CliTarget) -> OpenRefusal {
    refused_by_every_client(target).map_or(OpenRefusal::NoClient, OpenRefusal::Check)
}

pub(crate) fn shell_config() -> SessionConfig {
    let mut config = SessionConfig::new(
        SessionCommand::LoginShell,
        TermSize {
            cols: 80,
            rows: 24,
            cell_width_px: 8,
            cell_height_px: 16,
        },
    );
    config.app_version = crate::config::VERSION.to_owned();
    config
}

// What a client tab starts, and through an SSH tunnel the relay it dials, which the tab holds while it runs.
#[derive(Debug)]
pub(crate) struct PreparedClient {
    pub config: SessionConfig,
    pub relay: Option<ClientRelay>,
}

// The stored secret, read unattended, then the relay, the tool, the roots and the plan off the GTK thread. The session
// asks once more right before the spawn, so a tab closed meanwhile, a session gone offline or a level saved as
// Read-Only starts nothing. A close after that leaves a direct client on its own connection (core ADR 0133).
pub(crate) async fn prepare_client(
    session: Arc<Session>,
    checked: Prechecked,
    tab_closed: Arc<AtomicBool>,
    root: PathBuf,
) -> Result<PreparedClient, OpenRefusal> {
    // Only an answer counts: an open begun at Off that finds Confirm Writes at the spawn has none.
    let confirmed = checked.confirmed;
    // A Flatpak that may not reach the host cannot run the client, so it says that rather than read the keyring.
    if tablepro_process::flatpak::is_flatpak() && !tablepro_process::flatpak::host_access() {
        return Err(OpenRefusal::HostUnavailable);
    }
    let request = session
        .client_request()
        .await
        .map_err(|error| OpenRefusal::Keyring(error.code()))?;
    if session.is_shut_down() || tab_closed.load(Ordering::Acquire) {
        return Err(OpenRefusal::Closed);
    }
    let (mut target, route) = client_target(&session, &request).ok_or(OpenRefusal::NoClient)?;
    target.engine = checked.engine;
    let secret = request_secret(&request);
    drop(request);
    let relay = open_relay(&session, route)?;
    target.relay_port = relay.as_ref().map(ClientRelay::port);
    let tls = session.tls_config().cloned().unwrap_or_else(TlsConfig::disabled);
    let blocking = Arc::clone(&session);
    let tasks = session.tasks().clone();
    let config = tasks
        .spawn_blocking_task(move || {
            sweep_once();
            plan(PlanInputs {
                target,
                route,
                secret,
                checked: &checked,
                tls: &tls,
                root: &root,
            })
        })
        .await
        .map_err(|_| OpenRefusal::Session("terminal.task_failed"))??;
    let mut config = config;
    let guarded = blocking;
    config.guard_launch(move || {
        let online = matches!(*guarded.health().borrow(), SessionHealth::Online);
        let refused = tab_closed.load(Ordering::Acquire)
            || guarded.is_shut_down()
            || !online
            || !passes(gate_of(guarded.safe_mode()), confirmed);
        if refused { Err(LaunchRefused) } else { Ok(()) }
    });
    // The client's exit stops the relay at once, even while a job it left keeps the terminal open, and its port stays
    // bound until then, whatever the tab does first.
    if let Some(relay) = &relay {
        config.hold_until_exit(relay.client_hold());
    }
    Ok(PreparedClient { config, relay })
}

// In a Flatpak the client runs on the host, whose processes the sandbox's /proc does not list, so any process of this
// user may dial its relay there (core ADR 0142).
fn open_relay(session: &Session, route: CliRoute) -> Result<Option<ClientRelay>, OpenRefusal> {
    if !relayed(route) {
        return Ok(None);
    }
    if !relay_reachable(route) {
        return Err(OpenRefusal::RelayUnreachable);
    }
    let peer = match tablepro_process::flatpak::is_flatpak() {
        true => RelayPeer::User,
        false => RelayPeer::Process,
    };
    match session.open_client_relay(peer) {
        Ok(relay) => Ok(Some(relay)),
        Err(ClientRelayError::Closed) => Err(OpenRefusal::Closed),
        Err(ClientRelayError::ReadOnly) => Err(OpenRefusal::ReadOnly),
        Err(error) => Err(OpenRefusal::Relay(error.code())),
    }
}

// A level saved while the open waited counts too: Read-Only refuses, and a Confirm nobody answered refuses.
pub(crate) fn passes(gate: CliGate, confirmed: bool) -> bool {
    match gate {
        CliGate::Run => true,
        CliGate::Confirm { .. } => confirmed,
        CliGate::Refuse => false,
    }
}

// A folder only gets old enough to sweep a minute after its client's lock, so a later launch tries again.
fn sweep_once() {
    static SWEPT: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = SWEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if last.is_some_and(|at| at.elapsed() < super::credential_root::STALE_AFTER) {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    super::credential_root::sweep();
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

struct PlanInputs<'a> {
    target: CliTarget,
    route: CliRoute,
    secret: Option<SecretString>,
    checked: &'a Prechecked,
    tls: &'a TlsConfig,
    root: &'a Path,
}

fn plan(inputs: PlanInputs<'_>) -> Result<SessionConfig, OpenRefusal> {
    let PlanInputs {
        mut target,
        route,
        secret,
        checked,
        tls,
        root,
    } = inputs;
    let tool = flatpak_tool::find(&checked.names, checked.family, checked.engine);
    let roots = trusted_roots(&target, tls, root)?;
    // The bundle holds the CA file too, so the client reads it in place of the file alone.
    if let Some(roots) = &roots {
        target.tls.ca_file = Some(roots.path.clone());
    }
    let secret = secret.as_ref().map(ExposeSecret::expose_secret);
    let script = checked.script.as_deref();
    let launch = match tool {
        ToolLookup::Local(path) => {
            let open = CliOpen {
                target: &target,
                route,
                secret,
                tool: &path,
                roots_file: None,
                credential_root: root,
            };
            match script {
                Some(script) => prepare_script(&open, script),
                None => prepare(&open),
            }
            .map_err(OpenRefusal::Prepare)?
        }
        ToolLookup::Host(tool) => {
            cli_route(route, target.relay_port.is_some()).map_err(|_| OpenRefusal::Route(route))?;
            if target.engine == CliEngine::Sqlite {
                target.database = host_text(&target.database, true)?;
            }
            // The roots bundle sits in the credential root, which the host shares; the connection's own files may not.
            for file in [
                &mut target.tls.client_cert,
                &mut target.tls.client_key,
                &mut target.tls.ca_file,
            ] {
                if let Some(path) = file.as_mut() {
                    *path = host_file(path, false)?;
                }
            }
            // A socket's folder or file must be the host's too: /run/postgresql and /run/mysqld are shared as they are.
            if target.host.starts_with('/') {
                target.host = host_text(&target.host, false)?;
            }
            let credentials = CredentialRoot::acquire(root)
                .and_then(|root| root.session_dir())
                .map_err(OpenRefusal::Credentials)?;
            let folder = credentials.path();
            let plan = match script {
                Some(script) => plan_cli_script(&target, secret, &tool, None, folder, script),
                None => plan_cli(&target, secret, &tool, None, folder),
            }
            .map_err(OpenRefusal::Check)?;
            CliLaunch { plan, credentials }
        }
        ToolLookup::NotFound => return Err(OpenRefusal::NotFound),
        ToolLookup::HostUnavailable => return Err(OpenRefusal::HostUnavailable),
    };
    let mut config = shell_config();
    config
        .apply_cli(&launch.plan, launch.credentials)
        .map_err(|error: SessionError| OpenRefusal::Session(error.code()))?;
    if let Some(roots) = roots {
        config.hold_until_exit(roots.dir);
    }
    Ok(config)
}

// The folders the Flatpak shares with the host at the same path (Linux ADR 0008 and the document portal); a file
// anywhere else is the sandbox's own, and sqlite3 on the host would open or make another file of that name.
fn host_sees(path: &Path) -> bool {
    let shared = [
        gtk4::glib::home_dir(),
        PathBuf::from("/media"),
        PathBuf::from("/run/media"),
        PathBuf::from("/mnt"),
        PathBuf::from("/run/postgresql"),
        PathBuf::from("/run/mysqld"),
        gtk4::glib::user_runtime_dir().join("doc"),
    ];
    // psql takes the socket's folder, which is the shared folder itself.
    let socket_folders = [Path::new("/run/postgresql"), Path::new("/run/mysqld")];
    socket_folders.contains(&path) || shared_path(path, &shared)
}

// The file a link names is the one the host must see: a link in the home folder can point into the sandbox's /tmp.
// A file that is not there is left to plan_cli, which refuses it.
fn host_file(path: &Path, missing_ok: bool) -> Result<PathBuf, OpenRefusal> {
    let real = match std::fs::canonicalize(path) {
        Ok(real) => real,
        Err(_) if missing_ok && !path.exists() => return Ok(path.to_path_buf()),
        Err(_) => return Err(OpenRefusal::SandboxedFile),
    };
    match host_sees(&real) || real.starts_with(super::credential_root()) {
        true => Ok(real),
        false => Err(OpenRefusal::SandboxedFile),
    }
}

// A missing database is left to plan_cli, which refuses it rather than let sqlite3 make one.
fn host_text(path: &str, missing_ok: bool) -> Result<String, OpenRefusal> {
    host_file(Path::new(path), missing_ok)?
        .into_os_string()
        .into_string()
        .map_err(|_| OpenRefusal::SandboxedFile)
}

fn shared_path(path: &Path, shared: &[PathBuf]) -> bool {
    let normal = path
        .components()
        .all(|part| !matches!(part, std::path::Component::ParentDir));
    normal
        && shared
            .iter()
            .any(|folder| folder.is_absolute() && path.starts_with(folder) && path != folder)
}

struct RootsFile {
    dir: SessionDir,
    path: PathBuf,
}

// Written into a private folder, since a file another account could replace would vouch for any server. On Linux the
// client trusts what the driver's verifier trusts, SSL_CERT_FILE and SSL_CERT_DIR included.
fn trusted_roots(target: &CliTarget, tls: &TlsConfig, root: &Path) -> Result<Option<RootsFile>, OpenRefusal> {
    if !target.tls.mode.verifies_certificate() {
        return Ok(None);
    }
    let pem = tablepro_net::tls::ca_bundle_pem(tls).map_err(|error| OpenRefusal::Roots(error.code()))?;
    // With no roots plan_cli refuses the mode, which says more than a client failing to check.
    if pem.is_empty() {
        return Ok(None);
    }
    let dir = CredentialRoot::acquire(root)
        .and_then(|root| root.session_dir())
        .map_err(OpenRefusal::Credentials)?;
    let path = dir.write(ROOTS_FILE, &pem).map_err(OpenRefusal::Credentials)?;
    Ok(Some(RootsFile { dir, path }))
}

#[cfg(test)]
mod tests {
    use tablepro_terminal::CliTls;

    use super::*;

    fn target(mode: TlsMode) -> CliTarget {
        CliTarget {
            engine: CliEngine::Postgres,
            host: "db.example.com".to_owned(),
            port: 5432,
            database: "app".to_owned(),
            user: "me".to_owned(),
            tls: CliTls {
                mode,
                ..CliTls::disabled()
            },
            redis_database: None,
            relay_port: None,
            mongo: Default::default(),
            oracle: Default::default(),
        }
    }

    #[test]
    fn a_refusal_names_the_client_and_the_tls_mode() {
        let refusal = OpenRefusal::Check(CliRefusal::TlsModeUnsupported {
            client: tablepro_terminal::CliClient::RedisCli,
            mode: TlsMode::VerifyFull,
        });

        let (title, text) = refusal.wording("redis-cli");

        assert_eq!(title, "Could Not Open redis-cli");
        assert!(text.contains("Verify full"), "{text}");
        assert_eq!(refusal.code(), "cli.tls_mode_unsupported");
    }

    #[test]
    fn the_new_clients_refusals_name_the_client_and_a_missing_file_says_what_it_is() {
        let client = tablepro_terminal::CliClient::Sqlcmd;
        for (refusal, client_name, words) in [
            (
                CliRefusal::NoNativePort { port: 9123 },
                "clickhouse-client",
                "8123, 8443 or 443",
            ),
            (
                CliRefusal::ClientIdentityUnsupported { client },
                "sqlcmd",
                "client certificate",
            ),
            (CliRefusal::CaFileUnsupported { client }, "sqlcmd", "CA file"),
            (CliRefusal::HostsNotRelayed { client }, "mongosh", "DNS seed list"),
            (
                CliRefusal::MissingFile {
                    path: PathBuf::from("/srv/shop.db"),
                },
                "sqlite3",
                "database file /srv/shop.db",
            ),
            (
                CliRefusal::MissingFile {
                    path: PathBuf::from("/home/me/client.key"),
                },
                "mongosh",
                "The file /home/me/client.key",
            ),
        ] {
            let (title, text) = OpenRefusal::Check(refusal).wording(client_name);
            assert_eq!(title, format!("Could Not Open {client_name}"));
            assert!(text.contains(words), "{text}");
        }
    }

    fn tunnelled(port: u16) -> tablepro_session::ConnectRequest {
        let mut request =
            tablepro_session::fakes::FakeConnector::network_request("db.internal", port).expect("a request");
        if let tablepro_session::RequestTarget::Network { ssh, .. } = &mut request.target {
            *ssh = Some(tablepro_ssh::SshConfig {
                destination: tablepro_ssh::SshDestination::new("bastion.example.com", None, None).expect("a host"),
                jump_hosts: Vec::new(),
                auth: tablepro_ssh::SshAuth::Agent,
            });
        }
        request
    }

    #[test]
    fn an_ssh_session_offers_its_client_through_a_relay_of_its_own() {
        let (fake, _runtime) = session("postgres", Some(tunnelled(5432)), tablepro_core::SafeModeLevel::Silent);

        let checked = precheck(&fake.session, None).expect("an offer");
        let relay = open_relay(&fake.session, CliRoute::SshTunnel).expect("a relay");
        let direct = open_relay(&fake.session, CliRoute::Direct).expect("no relay");

        assert_eq!(checked.names, ["psql"]);
        assert!(relay.is_some_and(|relay| relay.port() != 0));
        assert!(direct.is_none());
    }

    // Through a relay MySQL's client checks 127.0.0.1, not the server's name (core ADR 0136).
    #[test]
    fn a_tunnelled_mysql_session_at_verify_full_offers_no_client() {
        let mut request = tunnelled(3306);
        if let tablepro_session::RequestTarget::Network { tls, .. } = &mut request.target {
            tls.mode = TlsMode::VerifyFull;
        }
        let (fake, _runtime) = session("mysql", Some(request), tablepro_core::SafeModeLevel::Silent);

        let refused = precheck(&fake.session, None).err();

        assert!(
            matches!(
                refused,
                Some(OpenRefusal::Check(CliRefusal::ServerNameUnsupported { .. }))
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_relay_the_host_cannot_reach_says_why() {
        let refusal = OpenRefusal::RelayUnreachable;

        let (title, text) = refusal.wording("psql");

        assert_eq!(title, "Could Not Open psql");
        assert!(text.contains("sandbox"), "{text}");
        assert_eq!(refusal.code(), "terminal.relay_unreachable");
        assert_eq!(OpenRefusal::Relay("relay.bind_failed").code(), "relay.bind_failed");
    }

    #[test]
    fn an_ssh_route_says_so() {
        let (_, text) = OpenRefusal::Route(CliRoute::SshTunnel).wording("psql");

        assert!(text.contains("SSH"), "{text}");
    }

    #[test]
    fn a_mode_that_checks_nothing_writes_no_roots() {
        let root = tempfile::tempdir().expect("a folder");

        let roots = trusted_roots(&target(TlsMode::Require), &TlsConfig::disabled(), root.path()).expect("no error");

        assert!(roots.is_none());
        assert_eq!(std::fs::read_dir(root.path()).map(Iterator::count).unwrap_or(0), 0);
    }

    #[test]
    fn the_roots_folder_goes_when_its_holder_does() {
        // A folder the root makes itself, as the app's is, since a temporary folder's mode follows the umask.
        let parent = tempfile::tempdir().expect("a folder");
        let root = parent.path().join("terminal");
        let mut tls = TlsConfig::disabled();
        tls.mode = TlsMode::VerifyFull;

        let roots = trusted_roots(&target(TlsMode::VerifyFull), &tls, &root).expect("the roots");

        let Some(roots) = roots else {
            // A machine with no system store gives no bundle, and plan_cli refuses the mode then.
            return;
        };
        assert!(roots.path.is_file());
        let folder = roots.dir.path().to_path_buf();
        drop(roots);
        assert!(!folder.exists(), "the client's roots outlived it");
    }

    fn session(
        driver: &str,
        request: Option<tablepro_session::ConnectRequest>,
        level: tablepro_core::SafeModeLevel,
    ) -> (crate::test_support::FakeSession, crate::runtime::AppRuntime) {
        let runtime = crate::test_support::test_runtime();
        let mut request =
            request.unwrap_or_else(|| tablepro_session::fakes::FakeConnector::request().expect("a request"));
        request.metadata.driver_id = driver.to_owned();
        request.safe_mode = level;
        let fake = crate::test_support::FakeSession::start_for(
            request,
            tablepro_test_support::ConnectionScript::default(),
            [],
            runtime.tasks(),
        );
        (fake, runtime)
    }

    #[test]
    fn a_sqlite_session_offers_sqlite3_before_any_secret() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::Silent);

        let checked = precheck(&fake.session, None).expect("an offer");

        assert_eq!(checked.names, ["sqlite3"]);
        assert_eq!(checked.client(), "sqlite3");
        assert_eq!(checked.gate, CliGate::Run);
    }

    fn script() -> Option<Arc<CliScript>> {
        Some(Arc::new(CliScript {
            sql: "SELECT 1".to_owned(),
            ..CliScript::default()
        }))
    }

    #[test]
    fn a_session_runs_a_file_where_its_client_takes_one() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::Silent);

        let checked = precheck(&fake.session, None).expect("an offer");

        assert!(crate::services::terminal::runs_files(&fake.session));
        assert!(checked.running(script()).is_ok_and(|checked| checked.script.is_some()));
    }

    #[test]
    fn redis_opens_its_prompt_and_runs_no_file() {
        let request =
            tablepro_session::fakes::FakeConnector::network_request("cache.example.com", 6379).expect("a request");
        let (fake, _runtime) = session("redis", Some(request), tablepro_core::SafeModeLevel::Silent);

        let checked = precheck(&fake.session, None).expect("an offer");

        assert!(!crate::services::terminal::runs_files(&fake.session));
        assert!(checked.clone().running(None).is_ok());
        assert_eq!(checked.running(script()).err(), Some(OpenRefusal::NoClient));
    }

    #[test]
    fn read_only_offers_no_file_run() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::ReadOnly);

        assert!(!crate::services::terminal::runs_files(&fake.session));
    }

    #[test]
    fn read_only_refuses_before_the_route_or_the_target_is_read() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::ReadOnly);

        assert_eq!(precheck(&fake.session, None).err(), Some(OpenRefusal::ReadOnly));
    }

    #[test]
    fn a_confirm_level_comes_back_for_one_question() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::Alert);

        let checked = precheck(&fake.session, Some("sqlite3")).expect("an offer");

        assert!(matches!(checked.gate, CliGate::Confirm { .. }));
    }

    #[test]
    fn a_target_no_client_takes_is_refused_with_the_check_that_failed() {
        let mut request =
            tablepro_session::fakes::FakeConnector::network_request("cache.example.com", 6379).expect("a request");
        if let tablepro_session::RequestTarget::Network { tls, .. } = &mut request.target {
            tls.mode = TlsMode::VerifyFull;
        }
        let (fake, _runtime) = session("redis", Some(request), tablepro_core::SafeModeLevel::Silent);

        let refused = precheck(&fake.session, None).err();

        assert!(
            matches!(refused, Some(OpenRefusal::Check(CliRefusal::TlsModeUnsupported { .. }))),
            "{refused:?}"
        );
    }

    #[test]
    fn an_open_that_names_clickhouse_client_finds_the_single_clickhouse_binary_too() {
        let request =
            tablepro_session::fakes::FakeConnector::network_request("ch.example.com", 8123).expect("a request");
        let (fake, _runtime) = session("clickhouse", Some(request), tablepro_core::SafeModeLevel::Silent);

        let checked = precheck(&fake.session, Some("clickhouse-client")).expect("an offer");

        assert_eq!(checked.names, ["clickhouse-client", "clickhouse"]);
    }

    #[test]
    fn a_client_the_engine_does_not_have_is_no_client() {
        let (fake, _runtime) = session("sqlite", None, tablepro_core::SafeModeLevel::Silent);

        assert!(precheck(&fake.session, Some("psql")).is_err());
    }

    #[test]
    fn only_a_folder_the_host_shares_holds_a_file_its_client_can_open() {
        let shared = [PathBuf::from("/home/me"), PathBuf::from("/media")];

        assert!(shared_path(Path::new("/home/me/shop.db"), &shared));
        assert!(shared_path(Path::new("/media/disk/shop.db"), &shared));
        assert!(!shared_path(Path::new("/tmp/shop.db"), &shared));
        assert!(!shared_path(Path::new("/var/app/shop.db"), &shared));
        assert!(!shared_path(Path::new("/home/me/../other/shop.db"), &shared));
        assert!(!shared_path(Path::new("/home/me"), &shared));
    }

    #[test]
    fn only_a_missing_database_goes_on_unresolved() {
        let gone = Path::new("/nonexistent-tablepro/client.key");

        assert!(matches!(host_file(gone, false), Err(OpenRefusal::SandboxedFile)));
        assert_eq!(host_file(gone, true).ok().as_deref(), Some(gone));
    }

    #[test]
    fn an_unanswered_confirm_refuses_at_the_spawn() {
        let confirm = CliGate::Confirm { asks_for_proof: false };

        assert!(passes(CliGate::Run, false));
        assert!(passes(confirm, true));
        assert!(!passes(confirm, false));
        assert!(!passes(CliGate::Refuse, true));
    }

    #[test]
    fn a_shell_starts_as_a_login_shell() {
        let config = shell_config();

        assert!(matches!(config.command, SessionCommand::LoginShell));
        assert_eq!(config.app_version, crate::config::VERSION);
    }
}
