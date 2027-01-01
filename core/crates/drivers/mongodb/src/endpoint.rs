use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bson::doc;
use mongodb::Client;
use mongodb::error::ErrorKind;
use mongodb::options::{ClientOptions, Credential, DriverInfo, ServerAddress};
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, LossPhase,
    NetworkEndpoint, NetworkOptions, NetworkTarget, ServerInfo, TimeoutPhase, TlsFailure, TlsMode, Transport,
    TransportRoute,
};
use tablepro_net::tls::TlsSetupError;

use crate::client_tls::{ClientTls, private_dir};
use crate::connect_watch::ConnectWatch;
use crate::errors::closed_unanswered;
use crate::errors::map_error;
use crate::relay::{Relay, RelayTls};
use crate::server_version;

/// What a client of this connection is for, which sets how many
/// connections it may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientUse {
    /// The sidebar, the grid and saves, several at once.
    Workspace,
    /// The health probe and the check after a failed call: one
    /// connection of its own, so a busy workspace never holds it up.
    Probe,
    /// An editor tab or an export: its work, and its stop beside it.
    Own,
}

impl ClientUse {
    fn pool_size(self) -> u32 {
        match self {
            Self::Workspace => 8,
            Self::Probe => 1,
            Self::Own => 2,
        }
    }
}

/// Whether a client's end waits for the cursors and sessions still
/// closing on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientEnd {
    Settled,
    Immediate,
}

/// How the client library reaches the servers.
enum Route {
    /// The library dials the servers and sets up TLS itself.
    Dialed(ClientTls),
    /// The library dials a relay whose streams come from the transport.
    Relayed(Relay),
}

/// Everything needed to open a client to the server: where it is, how
/// TLS is set up and the login. The workspace's client, the probe's and
/// each editor tab's and export's open from here.
pub(crate) struct MongoEndpoint {
    transport: Arc<dyn Transport>,
    service: NetworkEndpoint,
    template: ClientOptions,
    route: Route,
    liveness: LivenessPolicy,
    database: Option<String>,
    // A seed list's host is no server, so only one host reached in the clear is asked for TLS.
    plaintext_server: Option<String>,
    dns_seed_list: bool,
}

impl MongoEndpoint {
    /// Resolves a DNS seed list and reads the TLS files, so the file part
    /// runs off the runtime and the rest is awaited.
    pub(crate) async fn new(
        target: &NetworkTarget,
        liveness: LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let service = target.transport.service_endpoint().clone();
        let database = target.database.clone().filter(|name| !name.trim().is_empty());
        let mut template = match (target.options.dns_seed_list, target.transport.route()) {
            (true, TransportRoute::Tcp(_)) => seed_list(&service, &target.credentials).await?,
            (true, TransportRoute::UnixSocket(_) | TransportRoute::InProcess) => {
                return Err(ConfigError::SeedListOverSsh.into());
            }
            (false, TransportRoute::Tcp(endpoint)) if target.options.uses_host_list() => {
                replica_set(&endpoint, &target.options)?
            }
            (false, TransportRoute::UnixSocket(_) | TransportRoute::InProcess) if target.options.uses_host_list() => {
                return Err(ConfigError::HostListOverSsh.into());
            }
            (false, TransportRoute::Tcp(endpoint)) => single_host(ServerAddress::Tcp {
                host: endpoint.host().to_owned(),
                port: Some(endpoint.port()),
            }),
            // Filled in once the relay listens.
            (false, TransportRoute::UnixSocket(_) | TransportRoute::InProcess) => single_host(ServerAddress::Tcp {
                host: service.host().to_owned(),
                port: Some(service.port()),
            }),
        };
        // A replica set the URL names wins over the one a seed list's TXT record gives.
        if let Some(name) = target.options.replica_set() {
            template.repl_set_name = Some(name.to_owned());
        }
        // A seed list's TXT record may name the authentication database.
        let listed_source = template.credential.take().and_then(|listed| listed.source);
        template.credential = credential(target)?.map(|mut credential| {
            credential.source = credential.source.or(listed_source);
            credential
        });
        template.app_name = Some(APPLICATION_NAME.to_owned());
        template.driver_info = Some(
            DriverInfo::builder()
                .name(APPLICATION_NAME)
                .version(environment.client_version.clone())
                .build(),
        );
        template.connect_timeout = Some(liveness.connect_timeout);
        template.server_selection_timeout = Some(liveness.login_timeout);
        // One operation is one send: a retried read or write would outlive
        // the stop and the ledger that account for it.
        template.retry_reads = Some(false);
        template.retry_writes = Some(false);
        template.min_pool_size = Some(0);

        let tls = target.tls.clone();
        let route = match target.transport.route() {
            TransportRoute::Tcp(_) if !relayed_for_its_ca_file(target) => {
                Route::Dialed(tablepro_net::tls::set_up_off_runtime(move || ClientTls::new(&tls)).await?)
            }
            TransportRoute::Tcp(_) | TransportRoute::UnixSocket(_) | TransportRoute::InProcess => {
                let server_name = target.tls_server_name().to_owned();
                let relay_tls = tablepro_net::tls::set_up_off_runtime(move || relay_tls(&tls, server_name)).await?;
                let relay = Relay::start(target.transport.clone(), relay_tls, liveness.login_timeout)
                    .map_err(|error| DriverError::Protocol(format!("the relay socket could not open: {error}")))?;
                template.hosts = vec![relay.server_address()];
                template.tls = None;
                Route::Relayed(relay)
            }
        };
        let plaintext_server = (!target.options.dns_seed_list && target.tls.mode == TlsMode::Disable)
            .then(|| target.tls_server_name().to_owned());
        Ok(Self {
            transport: target.transport.clone(),
            service,
            template,
            route,
            liveness,
            database,
            plaintext_server,
            dns_seed_list: target.options.dns_seed_list,
        })
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }

    /// The database the connection names, if any.
    pub(crate) fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    /// A new client, connected: its first server answered a `ping` under
    /// the login timeout, so a refused password or a failed handshake is
    /// this call's error. A server that every heartbeat fails to reach
    /// fails the open at once rather than at the end of the timeout.
    pub(crate) fn open(
        &self,
        purpose: ClientUse,
    ) -> Pin<Box<dyn Future<Output = Result<Client, DriverError>> + Send + '_>> {
        Box::pin(async move {
            let watch = ConnectWatch::new();
            let mut options = self.template.clone();
            options.max_pool_size = Some(purpose.pool_size());
            options.sdam_event_handler = Some(watch.handler());
            // What an earlier client's streams met is not this one's. The
            // client starts its monitors as it is built, so a failure
            // they meet lands after this.
            if let Route::Relayed(relay) = &self.route {
                relay.failure().take();
            }
            let client = self.build(options).await?;
            let admin = client.database("admin");
            let ping = admin.run_command(doc! { "ping": 1_i32 });
            let dialed = self.dialed_hosts();
            let answered = tokio::select! {
                answered = tokio::time::timeout(self.liveness.login_timeout, ping) => answered,
                failure = watch.unreachable() => Ok(Err(failure)),
                // The library dials the servers itself, so only the transport can say that the system keeps the app from them.
                held_back = self.transport.held_back(&dialed) => {
                    self.end(client, ClientEnd::Immediate).await;
                    return Err(DriverError::Transport(held_back));
                }
            };
            match answered {
                Ok(Ok(_)) => Ok(client),
                Ok(Err(error)) => {
                    self.end(client, ClientEnd::Immediate).await;
                    let failed = self.explain(&error, LossPhase::Connect).await;
                    Err(self.refused_in_the_clear(failed).await)
                }
                Err(_) => {
                    self.end(client, ClientEnd::Immediate).await;
                    Err(match self.relayed_failure() {
                        Some(error) => error,
                        None => DriverError::Timeout {
                            phase: TimeoutPhase::Login,
                            server_cancelled: false,
                        },
                    })
                }
            }
        })
    }

    /// The servers the library dials itself: none behind a relay.
    fn dialed_hosts(&self) -> Vec<NetworkEndpoint> {
        if matches!(self.route, Route::Relayed(_)) {
            return Vec::new();
        }
        self.template
            .hosts
            .iter()
            .filter_map(|address| match address {
                ServerAddress::Tcp { host, port } => {
                    NetworkEndpoint::new(host.as_str(), port.unwrap_or(crate::capabilities::DEFAULT_PORT)).ok()
                }
                _ => None,
            })
            .collect()
    }

    /// Ends a client. One found through a DNS seed list ends on a task of
    /// its own: the library's shutdown waits for the task that reads the
    /// records again, which sleeps for at least a minute and does not see
    /// the shutdown (RUST-2562, fixed after mongodb 3.11.0).
    pub(crate) async fn end(&self, client: Client, how: ClientEnd) {
        let ending = async move { client.shutdown().immediate(how == ClientEnd::Immediate).await };
        if self.dns_seed_list {
            tokio::spawn(ending);
        } else {
            ending.await;
        }
    }

    // A server that takes only TLS drops a connect in the clear unanswered, which a handshake of its own tells apart.
    async fn refused_in_the_clear(&self, failed: DriverError) -> DriverError {
        let Some(server_name) = &self.plaintext_server else {
            return failed;
        };
        if !matches!(failed, DriverError::ConnectionLost { .. }) {
            return failed;
        }
        let within = self.liveness.login_timeout;
        if !tablepro_net::tls::serves_tls(self.transport.as_ref(), server_name, within).await {
            return failed;
        }
        DriverError::Tls {
            failure: TlsFailure::ServerRequiresTls,
            detail: failed.to_string(),
        }
    }

    /// Build the client where the library reads its TLS files, which live
    /// only until it has.
    async fn build(&self, mut options: ClientOptions) -> Result<Client, DriverError> {
        let tls = match &self.route {
            Route::Dialed(tls) => Some(tls.clone()),
            Route::Relayed(_) => None,
        };
        let runtime = tokio::runtime::Handle::current();
        let built = tokio::task::spawn_blocking(move || {
            let _entered = runtime.enter();
            let dir = private_dir()?;
            if let Some(tls) = tls {
                options.tls = Some(tls.option(dir.path())?);
            }
            Ok::<_, std::io::Error>(Client::with_options(options))
        })
        .await
        .map_err(|_| DriverError::Protocol("building the client panicked".to_owned()))?
        .map_err(|error| DriverError::Protocol(format!("the TLS files could not be written: {error}")))?;
        built.map_err(|error| map_error(&error, &self.service, LossPhase::Connect))
    }

    /// What a failed call means, with what the transport knows about a
    /// closed stream and what the relay saw. Boxed as `Send`, which a
    /// caller deep in a spawned call cannot otherwise prove for every
    /// lifetime of the borrows.
    pub(crate) fn explain<'a>(
        &'a self,
        error: &'a mongodb::error::Error,
        during: LossPhase,
    ) -> Pin<Box<dyn Future<Output = DriverError> + Send + 'a>> {
        Box::pin(async move {
            let mapped = map_error(error, &self.service, during);
            if let Some(untrusted) = self.untrusted_authority(error, &mapped) {
                return untrusted;
            }
            if !matches!(mapped, DriverError::ConnectionLost { .. } | DriverError::Transport(_)) {
                return mapped;
            }
            if let Some(relayed) = self.relayed_failure() {
                return relayed;
            }
            if self.closed_in_tls(error, during) {
                return closed_unanswered();
            }
            match self.transport.explain_closed_stream().await {
                Some(explained) => DriverError::Transport(explained),
                None => mapped,
            }
        })
    }

    // Choosing the certificate has the relay check one host, which is what an unknown issuer tells people to do. Other
    // hosts stay on the library's check, which refuses the certificate even when it is chosen.
    fn untrusted_authority(&self, error: &mongodb::error::Error, mapped: &DriverError) -> Option<DriverError> {
        let (ErrorKind::Io(io), DriverError::Tls { detail, .. }) = (error.kind.as_ref(), mapped) else {
            return None;
        };
        let one_host = self.template.direct_connection == Some(true);
        (one_host && tablepro_net::tls::refused_as_an_authority(io.as_ref())).then(|| DriverError::Tls {
            failure: TlsFailure::UnknownIssuer,
            detail: detail.clone(),
        })
    }

    /// A connect the server ended on a TLS session the library set up,
    /// before any answer: the session ended without TLS's own close.
    fn closed_in_tls(&self, error: &mongodb::error::Error, during: LossPhase) -> bool {
        let tls = match &self.route {
            Route::Dialed(tls) => tls,
            Route::Relayed(_) => return false,
        };
        during == LossPhase::Connect
            && tls.enabled()
            && matches!(error.kind.as_ref(), ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::UnexpectedEof)
    }

    fn relayed_failure(&self) -> Option<DriverError> {
        match &self.route {
            Route::Relayed(relay) => relay.failure().take(),
            Route::Dialed(_) => None,
        }
    }

    /// What the server is, from `buildInfo`. A login that may not run it
    /// still connects, without a version.
    pub(crate) async fn server_info(&self, client: &Client) -> ServerInfo {
        let admin = client.database("admin");
        let asked = admin.run_command(doc! { "buildInfo": 1_i32 });
        match tokio::time::timeout(self.liveness.login_timeout, asked).await {
            Ok(Ok(reply)) => server_version::server_info(reply.get_str("version").unwrap_or_default()),
            _ => server_version::server_info(""),
        }
    }

    pub(crate) fn cancel_grace(&self) -> Duration {
        self.liveness.cancel_grace
    }
}

// The library takes no verifier, and its own refuses a server whose certificate the person chose when it is marked as
// an authority, as `openssl req -x509` marks one. Discovery dials the members by name, which one relay can't follow.
fn relayed_for_its_ca_file(target: &NetworkTarget) -> bool {
    target.tls.mode == TlsMode::VerifyFull
        && target.tls.ca_file.is_some()
        && !target.options.dns_seed_list
        && !target.options.uses_host_list()
}

fn single_host(address: ServerAddress) -> ClientOptions {
    let mut options = ClientOptions::default();
    options.hosts = vec![address];
    // One host is the server the user named, as mongosh connects to it:
    // the servers a replica set lists by their own names may not be
    // reachable from here.
    options.direct_connection = Some(true);
    options
}

// The members named are seeds: the client finds the set from them, as mongosh does with a host list.
fn replica_set(first: &NetworkEndpoint, options: &NetworkOptions) -> Result<ClientOptions, DriverError> {
    let mut seeds = vec![first.clone()];
    seeds.extend(options.more_hosts(crate::capabilities::DEFAULT_PORT)?);
    let mut client = ClientOptions::default();
    client.hosts = seeds
        .into_iter()
        .map(|seed| ServerAddress::Tcp {
            host: seed.host().to_owned(),
            port: Some(seed.port()),
        })
        .collect();
    client.direct_connection = Some(false);
    Ok(client)
}

/// The servers the host's SRV records name, with the options its TXT
/// record sets, such as the replica set and the authentication database.
async fn seed_list(service: &NetworkEndpoint, credentials: &Credentials) -> Result<ClientOptions, DriverError> {
    let uri = seed_list_uri(service.host(), credentials);
    ClientOptions::parse(uri.as_str())
        .await
        .map_err(|error| map_error(&error, service, LossPhase::Connect))
}

// The crate puts a TXT record's authSource only on a login the string names, so the user goes in, never the password.
fn seed_list_uri(host: &str, credentials: &Credentials) -> String {
    let user = match credentials {
        Credentials::Password { username, .. } if !username.trim().is_empty() => {
            format!("{}@", percent_encoded(username.trim()))
        }
        _ => String::new(),
    };
    format!("mongodb+srv://{user}{}/", percent_encoded(host))
}

/// The login, checked in the database the user is defined in: the one
/// named for it, else for a seed list the one its TXT record names or
/// `admin`, else the connection's database, else `admin`, as the macOS
/// app and mongosh choose.
fn credential(target: &NetworkTarget) -> Result<Option<Credential>, DriverError> {
    let Credentials::Password { username, password } = &target.credentials else {
        return Err(ConfigError::AuthModeUnsupported.into());
    };
    if username.trim().is_empty() {
        return Ok(None);
    }
    let database = target
        .database
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let source = match (target.options.auth_database(), target.options.dns_seed_list, database) {
        (Some(explicit), _, _) => Some(explicit.to_owned()),
        (None, true, _) => None,
        (None, false, Some(database)) => Some(database.to_owned()),
        (None, false, None) => Some("admin".to_owned()),
    };
    let mut credential = Credential::default();
    credential.username = Some(username.trim().to_owned());
    credential.password = Some(password.expose_secret().to_owned());
    credential.source = source;
    Ok(Some(credential))
}

fn relay_tls(tls: &tablepro_core::TlsConfig, server_name: String) -> Result<Option<RelayTls>, DriverError> {
    let Some(config) = tablepro_net::tls::build_client_config(tls).map_err(setup_error)? else {
        return Ok(None);
    };
    let server_name =
        rustls_pki_types::ServerName::try_from(server_name).map_err(|_| ConfigError::InvalidServerName)?;
    Ok(Some(RelayTls {
        connector: tokio_rustls::TlsConnector::from(config),
        server_name,
    }))
}

pub(crate) fn setup_error(error: TlsSetupError) -> DriverError {
    match error {
        TlsSetupError::Config(error) => DriverError::Config(error),
        TlsSetupError::ClientIdentity(error) => DriverError::Tls {
            failure: TlsFailure::ClientIdentityInvalid,
            detail: error.to_string(),
        },
        other => DriverError::Tls {
            failure: TlsFailure::Other,
            detail: other.to_string(),
        },
    }
}

/// A host or a user name as it goes into a connection string, every
/// byte outside the unreserved set escaped.
fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;
    use tablepro_core::{NetworkOptions, TlsConfig, TransportError, TransportKind, TransportStream};
    use tablepro_test_fixtures::{PkiFile, TestPki};
    use tokio_rustls::rustls::{self, CertificateError, OtherError};

    use super::*;

    #[derive(Debug)]
    struct Direct(NetworkEndpoint);

    #[async_trait::async_trait]
    impl Transport for Direct {
        fn service_endpoint(&self) -> &NetworkEndpoint {
            &self.0
        }

        fn kind(&self) -> TransportKind {
            TransportKind::DirectTcp
        }

        fn route(&self) -> TransportRoute {
            TransportRoute::Tcp(self.0.clone())
        }

        async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
            let (client, _server) = tokio::io::duplex(64);
            Ok(Box::new(client))
        }

        async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
            Ok(Arc::new(Self(endpoint)))
        }

        async fn explain_closed_stream(&self) -> Option<TransportError> {
            None
        }
    }

    // An SSH route that only `open` reaches, as the in-process transport's forwards are.
    #[derive(Debug)]
    struct Tunnelled(NetworkEndpoint);

    #[async_trait::async_trait]
    impl Transport for Tunnelled {
        fn service_endpoint(&self) -> &NetworkEndpoint {
            &self.0
        }

        fn kind(&self) -> TransportKind {
            TransportKind::SshForward {
                destination: "bastion".to_owned(),
            }
        }

        fn route(&self) -> TransportRoute {
            TransportRoute::InProcess
        }

        async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
            Err(TransportError::Refused {
                endpoint: self.0.clone(),
            })
        }

        async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
            Ok(Arc::new(Self(endpoint)))
        }

        async fn explain_closed_stream(&self) -> Option<TransportError> {
            None
        }
    }

    fn tunnelled(options: NetworkOptions) -> NetworkTarget {
        NetworkTarget {
            transport: Arc::new(Tunnelled(
                NetworkEndpoint::new("db.example.com", 27017).expect("an endpoint"),
            )),
            ..target("ann", Some("shop"), options)
        }
    }

    fn target(username: &str, database: Option<&str>, options: NetworkOptions) -> NetworkTarget {
        NetworkTarget {
            transport: Arc::new(Direct(
                NetworkEndpoint::new("db.example.com", 27017).expect("an endpoint"),
            )),
            credentials: Credentials::Password {
                username: username.to_owned(),
                password: SecretString::from("secret"),
            },
            database: database.map(str::to_owned),
            tls: TlsConfig::disabled(),
            options,
        }
    }

    fn source(target: &NetworkTarget) -> Option<String> {
        credential(target)
            .expect("a login")
            .and_then(|credential| credential.source)
    }

    #[test]
    fn the_user_is_checked_where_it_is_defined() {
        let explicit = NetworkOptions {
            auth_database: Some(" users ".to_owned()),
            ..NetworkOptions::default()
        };
        let seed_list = NetworkOptions {
            dns_seed_list: true,
            ..NetworkOptions::default()
        };

        assert_eq!(source(&target("ann", Some("shop"), explicit)).as_deref(), Some("users"));
        assert_eq!(
            source(&target("ann", Some("shop"), NetworkOptions::default())).as_deref(),
            Some("shop")
        );
        assert_eq!(
            source(&target("ann", None, NetworkOptions::default())).as_deref(),
            Some("admin")
        );
        assert_eq!(
            source(&target("ann", Some("shop"), seed_list)),
            None,
            "the TXT record or admin"
        );
        assert!(
            credential(&target("  ", Some("shop"), NetworkOptions::default()))
                .expect("no login")
                .is_none()
        );
    }

    #[test]
    fn a_seed_list_names_the_user_and_never_the_password() {
        let login = |username: &str| Credentials::Password {
            username: username.to_owned(),
            password: SecretString::from("p@ss:word"),
        };
        let host = "cluster0.example.net";

        let named = seed_list_uri(host, &login(" a@b:c "));

        assert_eq!(named, "mongodb+srv://a%40b%3Ac@cluster0.example.net/");
        assert!(!named.contains("p%40ss") && !named.contains("p@ss"), "{named}");
        let parsed = mongodb::options::ConnectionString::parse(&named).expect("a connection string");
        let credential = parsed.credential.expect("a login");
        assert_eq!(credential.username.as_deref(), Some("a@b:c"));
        assert!(credential.password.is_none());
        assert_eq!(seed_list_uri(host, &login("  ")), "mongodb+srv://cluster0.example.net/");
        assert_eq!(
            seed_list_uri(host, &Credentials::Integrated),
            "mongodb+srv://cluster0.example.net/"
        );
    }

    #[tokio::test]
    async fn an_in_process_route_dials_the_relay() {
        let endpoint = MongoEndpoint::new(
            &tunnelled(NetworkOptions::default()),
            LivenessPolicy::DESKTOP,
            &ConnectEnvironment::new("test"),
        )
        .await
        .expect("an endpoint");

        let Route::Relayed(relay) = &endpoint.route else {
            panic!("the library would dial the server itself");
        };
        assert_eq!(endpoint.template.hosts, vec![relay.server_address()]);
        assert!(endpoint.template.tls.is_none(), "the relay does TLS");
        #[cfg(unix)]
        assert!(matches!(&endpoint.template.hosts[..], [ServerAddress::Unix { .. }]));
        #[cfg(not(unix))]
        assert!(matches!(&endpoint.template.hosts[..], [ServerAddress::Tcp { host, .. }] if host == "127.0.0.1"));
    }

    fn choosing_a_ca(target: NetworkTarget, ca: std::path::PathBuf) -> NetworkTarget {
        NetworkTarget {
            tls: TlsConfig {
                ca_file: Some(ca),
                ..TlsConfig::verify_full()
            },
            ..target
        }
    }

    #[tokio::test]
    async fn one_host_checked_against_a_ca_file_is_dialed_by_the_relay_under_its_own_name() {
        let pki = TestPki::generate().expect("a PKI");
        let chosen = choosing_a_ca(target("ann", None, NetworkOptions::default()), pki.path(PkiFile::Ca));
        let system_only = NetworkTarget {
            tls: TlsConfig::verify_full(),
            ..target("ann", None, NetworkOptions::default())
        };
        let host_list = choosing_a_ca(target("ann", None, replica_set_options()), pki.path(PkiFile::Ca));
        let open = |target: NetworkTarget| async move {
            MongoEndpoint::new(&target, LivenessPolicy::DESKTOP, &ConnectEnvironment::new("test"))
                .await
                .expect("an endpoint")
        };

        let relayed = open(chosen).await;

        assert!(matches!(relayed.route, Route::Relayed(_)));
        assert!(relayed.template.tls.is_none(), "the relay does TLS");
        assert_eq!(relayed.template.direct_connection, Some(true));
        assert_eq!(relayed.service.host(), "db.example.com");
        assert!(matches!(open(system_only).await.route, Route::Dialed(_)));
        assert!(matches!(open(host_list).await.route, Route::Dialed(_)));
    }

    #[tokio::test]
    async fn a_certificate_marked_as_an_authority_is_untrusted_where_choosing_it_helps() {
        let refused = || {
            let marked = CertificateError::Other(OtherError(Arc::new(webpki::Error::CaUsedAsEndEntity)));
            mongodb::error::Error::from(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                rustls::Error::InvalidCertificate(marked),
            ))
        };

        for (options, expected) in [
            (NetworkOptions::default(), TlsFailure::UnknownIssuer),
            (replica_set_options(), TlsFailure::Other),
        ] {
            let target = NetworkTarget {
                tls: TlsConfig::verify_full(),
                ..target("ann", None, options)
            };
            let endpoint = MongoEndpoint::new(&target, LivenessPolicy::DESKTOP, &ConnectEnvironment::new("test"))
                .await
                .expect("an endpoint");

            let explained = endpoint.explain(&refused(), LossPhase::Connect).await;

            assert!(
                matches!(&explained, DriverError::Tls { failure, detail } if *failure == expected && detail.contains("CaUsedAsEndEntity")),
                "{explained:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_relayed_open_the_system_holds_back_says_so() {
        let pki = TestPki::generate().expect("a PKI");
        let server = NetworkEndpoint::new("192.168.1.20", 27017).expect("an endpoint");
        let blocked = NetworkTarget {
            transport: Arc::new(Blocked(server.clone())),
            ..target("", None, NetworkOptions::default())
        };
        let endpoint = MongoEndpoint::new(
            &choosing_a_ca(blocked, pki.path(PkiFile::Ca)),
            LivenessPolicy::DESKTOP,
            &ConnectEnvironment::new("test"),
        )
        .await
        .expect("an endpoint");

        let opened = tokio::time::timeout(Duration::from_secs(5), endpoint.open(ClientUse::Own))
            .await
            .expect("the open ended");

        assert_eq!(
            opened.err(),
            Some(DriverError::Transport(TransportError::LocalNetworkBlocked {
                endpoint: server
            }))
        );
    }

    #[tokio::test]
    async fn a_seed_list_is_refused_over_an_in_process_route() {
        let seed_list = NetworkOptions {
            dns_seed_list: true,
            ..NetworkOptions::default()
        };

        let refused = MongoEndpoint::new(
            &tunnelled(seed_list),
            LivenessPolicy::DESKTOP,
            &ConnectEnvironment::new("test"),
        )
        .await;

        assert!(matches!(
            refused,
            Err(DriverError::Config(ConfigError::SeedListOverSsh))
        ));
    }

    fn replica_set_options() -> NetworkOptions {
        NetworkOptions {
            replica_set: Some("rs0".to_owned()),
            more_hosts: vec!["db2.example.com:27018".to_owned(), "db3.example.com".to_owned()],
            ..NetworkOptions::default()
        }
    }

    #[tokio::test]
    async fn a_host_list_seeds_the_replica_set() {
        let endpoint = MongoEndpoint::new(
            &target("ann", Some("shop"), replica_set_options()),
            LivenessPolicy::DESKTOP,
            &ConnectEnvironment::new("test"),
        )
        .await
        .expect("an endpoint");

        let hosts: Vec<String> = endpoint.template.hosts.iter().map(ToString::to_string).collect();
        assert_eq!(
            hosts,
            ["db.example.com:27017", "db2.example.com:27018", "db3.example.com:27017"]
        );
        assert_eq!(endpoint.template.repl_set_name.as_deref(), Some("rs0"));
        assert_eq!(endpoint.template.direct_connection, Some(false));
    }

    // A server the system keeps the app from, as a dial of the transport's own reports it.
    #[derive(Debug)]
    struct Blocked(NetworkEndpoint);

    #[async_trait::async_trait]
    impl Transport for Blocked {
        fn service_endpoint(&self) -> &NetworkEndpoint {
            &self.0
        }

        fn kind(&self) -> TransportKind {
            TransportKind::DirectTcp
        }

        fn route(&self) -> TransportRoute {
            TransportRoute::Tcp(self.0.clone())
        }

        async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
            Err(TransportError::LocalNetworkBlocked {
                endpoint: self.0.clone(),
            })
        }

        async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
            Ok(Arc::new(Self(endpoint)))
        }

        async fn explain_closed_stream(&self) -> Option<TransportError> {
            None
        }
    }

    // Servers the system keeps the app from: nothing answers, and only the transport knows why.
    #[derive(Debug)]
    struct HeldBack(NetworkEndpoint);

    #[async_trait::async_trait]
    impl Transport for HeldBack {
        fn service_endpoint(&self) -> &NetworkEndpoint {
            &self.0
        }

        fn kind(&self) -> TransportKind {
            TransportKind::DirectTcp
        }

        fn route(&self) -> TransportRoute {
            TransportRoute::Tcp(self.0.clone())
        }

        async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
            std::future::pending().await
        }

        async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
            Ok(Arc::new(Self(endpoint)))
        }

        async fn explain_closed_stream(&self) -> Option<TransportError> {
            None
        }

        async fn held_back(&self, endpoints: &[NetworkEndpoint]) -> TransportError {
            TransportError::LocalNetworkBlocked {
                endpoint: endpoints.last().expect("a server to dial").clone(),
            }
        }
    }

    #[tokio::test]
    async fn an_open_the_system_holds_back_says_so_and_asks_about_every_host() {
        // The kernel accepts for a listener nobody reads, so the library waits for a hello.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a listener");
        let port = silent.local_addr().expect("its address").port();
        let target = NetworkTarget {
            transport: Arc::new(HeldBack(NetworkEndpoint::new("127.0.0.1", port).expect("an endpoint"))),
            ..target(
                "",
                None,
                NetworkOptions {
                    replica_set: Some("rs0".to_owned()),
                    more_hosts: vec![format!("localhost:{port}")],
                    ..NetworkOptions::default()
                },
            )
        };
        let endpoint = MongoEndpoint::new(&target, LivenessPolicy::DESKTOP, &ConnectEnvironment::new("test"))
            .await
            .expect("an endpoint");

        let opened = tokio::time::timeout(Duration::from_secs(5), endpoint.open(ClientUse::Own))
            .await
            .expect("the open ended");

        assert_eq!(
            opened.err(),
            Some(DriverError::Transport(TransportError::LocalNetworkBlocked {
                endpoint: NetworkEndpoint::new("localhost", port).expect("an endpoint"),
            }))
        );
    }

    #[tokio::test]
    async fn a_host_list_is_refused_over_an_in_process_route() {
        let refused = MongoEndpoint::new(
            &tunnelled(replica_set_options()),
            LivenessPolicy::DESKTOP,
            &ConnectEnvironment::new("test"),
        )
        .await;

        assert!(matches!(
            refused,
            Err(DriverError::Config(ConfigError::HostListOverSsh))
        ));
    }

    #[test]
    fn a_host_is_escaped_for_a_connection_string() {
        assert_eq!(percent_encoded("cluster0.example.net"), "cluster0.example.net");
        assert_eq!(percent_encoded("a/b@c"), "a%2Fb%40c");
    }
}
