use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::meta::{ObjectInfo, ObjectScope, SchemaInfo};
use tablepro_core::{
    CallOptions, ConfigError, ConnectOptions, ConnectTarget, Connection, DriverError, LivenessPolicy, LocalSocket,
    NetworkEndpoint, NetworkTarget, TimeoutPhase, TlsMode, Transport, TransportError, UnsupportedFeature,
    is_local_socket_host,
};
use tablepro_net::DirectTcpTransport;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{ConnectError, ConnectRequest, ConnectServices, Connector, PendingSession, RequestTarget};
use crate::link::EstablishedConnection;
use crate::operation::{DeadlinePolicy, OperationKind};

/// The production connector: validate, build the transport, connect the
/// driver, read the first catalog.
///
/// Each stage gets the cancel token and runs to completion; cancelling
/// is checked between stages. A stage that finished after the cancel
/// closes what it built, because a driver blocked in a C call cannot be
/// interrupted and would otherwise leave its connection behind.
pub struct DriverConnector {
    pub services: ConnectServices,
    pub deadlines: Arc<dyn DeadlinePolicy>,
}

impl DriverConnector {
    pub fn new(services: ConnectServices, deadlines: Arc<dyn DeadlinePolicy>) -> Self {
        Self { services, deadlines }
    }
}

impl Connector for DriverConnector {
    fn establish(
        &self,
        request: ConnectRequest,
        interaction: CredentialInteraction,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<PendingSession, ConnectError>> {
        Box::pin(establish(
            self.services.clone(),
            self.deadlines.clone(),
            request,
            interaction,
            cancel,
        ))
    }
}

impl std::fmt::Debug for DriverConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverConnector")
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

async fn establish(
    services: ConnectServices,
    deadlines: Arc<dyn DeadlinePolicy>,
    request: ConnectRequest,
    interaction: CredentialInteraction,
    cancel: CancellationToken,
) -> Result<PendingSession, ConnectError> {
    let liveness = match request.connect_timeout {
        Some(budget) => services.liveness.within_connect_budget(budget),
        None => services.liveness,
    };
    validate(&request)?;
    if cancel.is_cancelled() {
        return Err(ConnectError::Cancelled);
    }

    let opened = match request.connect_timeout {
        Some(budget) => {
            within_budget(budget, &cancel, |attempt| {
                open(&services, &request, liveness, interaction, attempt)
            })
            .await
        }
        None => open(&services, &request, liveness, interaction, cancel.clone()).await,
    };
    let established = opened?;

    let deadline = deadlines.deadline(OperationKind::Metadata);
    match first_catalog(&*established.connection, deadline, &cancel).await {
        Ok(_) if cancel.is_cancelled() => {
            close(&established, liveness.close_timeout).await;
            Err(ConnectError::Cancelled)
        }
        Ok((schemas, objects)) => Ok(PendingSession::new(
            request,
            established,
            schemas,
            objects,
            liveness.close_timeout,
        )),
        Err(error) => {
            close(&established, liveness.close_timeout).await;
            Err(stage_error(&cancel, error))
        }
    }
}

/// The transport, then the driver's connect, each closing what it built
/// once `cancel` fires.
async fn open(
    services: &ConnectServices,
    request: &ConnectRequest,
    liveness: LivenessPolicy,
    interaction: CredentialInteraction,
    cancel: CancellationToken,
) -> Result<EstablishedConnection, ConnectError> {
    let (target, ssh_session, ssh_transport) = match &request.target {
        RequestTarget::File(endpoint) => (ConnectTarget::File(endpoint.clone()), None, None),
        RequestTarget::Network {
            endpoint,
            ssh,
            credentials,
            database,
            tls,
            options,
        } => {
            let (transport, ssh_session): (Arc<dyn Transport>, _) = match ssh {
                Some(config) => {
                    let session = services
                        .ssh
                        .open(config, liveness, interaction, cancel.child_token())
                        .await
                        .map_err(|error| stage_error(&cancel, error.into()))?;
                    if cancel.is_cancelled() {
                        return Err(ConnectError::Cancelled);
                    }
                    let transport = session
                        .clone()
                        .forward(endpoint.clone(), liveness)
                        .await
                        .map_err(|error| stage_error(&cancel, error.into()))?;
                    (transport, Some(session))
                }
                None => (direct_transport(request, endpoint, liveness)?, None),
            };
            let ssh_transport = ssh_session.as_ref().map(|_| transport.clone());
            let target = NetworkTarget {
                transport,
                credentials: credentials.clone(),
                database: database.clone(),
                tls: tls.clone(),
                options: options.clone(),
            };
            (ConnectTarget::Network(target), ssh_session, ssh_transport)
        }
    };
    if cancel.is_cancelled() {
        return Err(ConnectError::Cancelled);
    }

    let options = ConnectOptions {
        target,
        workspace_settings: request.workspace_settings,
        liveness,
        environment: services.environment.clone(),
    };
    let connection = request
        .driver
        .connect(options, cancel.clone())
        .await
        // Before the connection's own timeout is told, which also ends a sign-in the host is slow to answer.
        .map_err(|error| stage_error(&cancel, error).explaining_host(request.target.supabase_direct_host()))?;
    let established = EstablishedConnection {
        connection,
        ssh_session,
        ssh_transport,
    };
    if cancel.is_cancelled() {
        close(&established, liveness.close_timeout).await;
        return Err(ConnectError::Cancelled);
    }
    Ok(established)
}

/// The connection's connect timeout bounds the whole of opening it. Past
/// it the stages are cancelled and run to their end, as a cancel lets
/// them, so whatever they built is closed before the timeout is told.
async fn within_budget<F>(
    budget: Duration,
    cancel: &CancellationToken,
    stages: impl FnOnce(CancellationToken) -> F,
) -> Result<EstablishedConnection, ConnectError>
where
    F: Future<Output = Result<EstablishedConnection, ConnectError>>,
{
    let attempt = cancel.child_token();
    let stages = stages(attempt.clone());
    tokio::pin!(stages);
    tokio::select! {
        biased;
        outcome = &mut stages => outcome,
        () = tokio::time::sleep(budget) => {
            attempt.cancel();
            match stages.await {
                // It got through before it saw the cancel, so it stays.
                Ok(established) => Ok(established),
                Err(_) if cancel.is_cancelled() => Err(ConnectError::Cancelled),
                Err(_) => Err(ConnectError::Driver(DriverError::Transport(TransportError::Timeout {
                    phase: TimeoutPhase::Connect,
                }))),
            }
        }
    }
}

/// A host that is an absolute path is the server's own socket, named the
/// way the engine's client names it.
fn direct_transport(
    request: &ConnectRequest,
    endpoint: &NetworkEndpoint,
    liveness: LivenessPolicy,
) -> Result<Arc<dyn Transport>, ConnectError> {
    if !is_local_socket_host(endpoint.host()) {
        return Ok(Arc::new(DirectTcpTransport::new(endpoint.clone(), &liveness)));
    }
    let Some(naming) = request.driver.capabilities().local_socket() else {
        return Err(ConnectError::Driver(ConfigError::LocalSocketUnsupported.into()));
    };
    local_socket_transport(naming, endpoint, liveness)
}

#[cfg(unix)]
fn local_socket_transport(
    naming: LocalSocket,
    endpoint: &NetworkEndpoint,
    liveness: LivenessPolicy,
) -> Result<Arc<dyn Transport>, ConnectError> {
    let socket = naming.socket_file(std::path::Path::new(endpoint.host()), endpoint.port());
    Ok(Arc::new(tablepro_net::LocalSocketTransport::new(
        socket,
        endpoint.clone(),
        &liveness,
    )))
}

// No engine offers a socket here (its capabilities leave it out off Unix), so this is a saved file's.
#[cfg(not(unix))]
fn local_socket_transport(
    _naming: LocalSocket,
    _endpoint: &NetworkEndpoint,
    _liveness: LivenessPolicy,
) -> Result<Arc<dyn Transport>, ConnectError> {
    Err(ConnectError::Driver(ConfigError::LocalSocketUnsupported.into()))
}

/// A request the driver cannot serve is refused before anything is
/// opened: a saved file can name an auth mode or TLS option the driver
/// never had, and sending it anyway fails as a confusing login error.
fn validate(request: &ConnectRequest) -> Result<(), ConnectError> {
    let capabilities = request.driver.capabilities();
    let refuse = |error: DriverError| Err(ConnectError::Driver(error));
    match &request.target {
        RequestTarget::File(_) if !capabilities.is_file_based() => refuse(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseFile,
        }),
        RequestTarget::File(_) => Ok(()),
        RequestTarget::Network { .. } if capabilities.is_file_based() => refuse(DriverError::Unsupported {
            feature: UnsupportedFeature::NetworkConnection,
        }),
        RequestTarget::Network {
            endpoint,
            ssh,
            credentials,
            database,
            tls,
            options,
        } => {
            if !capabilities.supports(credentials.mode()) {
                return refuse(ConfigError::AuthModeUnsupported.into());
            }
            capabilities
                .check_socket_host(endpoint.host(), ssh.is_some(), tls.mode)
                .map_err(DriverError::from)?;
            if ssh.is_some() && endpoint.instance_to_find().is_some() {
                return refuse(ConfigError::NamedInstanceOverSsh.into());
            }
            match (&capabilities.tls, request.target.transport_class()) {
                (Some(caps), Some(route)) => tls.validate(caps, route).map_err(DriverError::from)?,
                _ if tls.mode != TlsMode::Disable => return refuse(ConfigError::UnsupportedTlsMode.into()),
                _ => {}
            }
            credentials.check(tls.mode).map_err(DriverError::from)?;
            if let Some(route) = request.target.transport_class() {
                options.validate(capabilities, route).map_err(DriverError::from)?;
            }
            let missing_database = database.as_deref().is_none_or(|name| name.trim().is_empty());
            if capabilities.database_required && missing_database {
                return refuse(ConfigError::DatabaseRequired.into());
            }
            Ok(())
        }
    }
}

async fn first_catalog(
    connection: &dyn Connection,
    deadline: Option<Duration>,
    cancel: &CancellationToken,
) -> Result<(Vec<SchemaInfo>, Vec<ObjectInfo>), DriverError> {
    let options = || CallOptions::new(deadline.map(|limit| Instant::now() + limit), cancel.child_token());
    let schemas = connection.list_schemas(options()).await?;
    let objects = connection.list_objects(&ObjectScope::DefaultSchema, options()).await?;
    Ok((schemas, objects))
}

fn stage_error(cancel: &CancellationToken, error: DriverError) -> ConnectError {
    if cancel.is_cancelled() {
        ConnectError::Cancelled
    } else {
        ConnectError::Driver(error)
    }
}

async fn close(established: &EstablishedConnection, close_timeout: Duration) {
    match tokio::time::timeout(close_timeout, established.connection.close()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(%error, "closing a connection nobody adopted failed"),
        Err(_) => tracing::warn!("a connection nobody adopted did not close in time"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use secrecy::SecretString;
    use tablepro_core::meta::ObjectKind;
    use tablepro_core::{
        ConnectEnvironment, Credentials, DriverCapabilities, FileEndpoint, LivenessPolicy, NetworkEndpoint, SshFailure,
        TlsConfig, TransportKind, WorkspaceSettings,
    };
    use tablepro_ssh::{SshAuth, SshConfig, SshDestination};
    use tablepro_test_support::{ConnectionScript, FakeDriver, FakeReply};
    use uuid::Uuid;

    use super::*;
    use crate::connect::{ConnectionMetadata, SshTunnel, SshTunnels};
    use crate::link::CloseReport;
    use crate::operation::DefaultDeadlines;

    const DATABASE_REQUIRED: DriverCapabilities = DriverCapabilities {
        database_required: true,
        ..FakeDriver::NETWORK_CAPABILITIES
    };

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

    fn connector() -> DriverConnector {
        let services = ConnectServices {
            environment: ConnectEnvironment::new("test"),
            ssh: Arc::new(NoSsh),
            liveness: LivenessPolicy::DESKTOP,
        };
        DriverConnector::new(services, Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)))
    }

    fn cataloguing() -> ConnectionScript {
        let mut script = ConnectionScript::default();
        script.list_schemas.always(FakeReply::ok(vec![SchemaInfo {
            name: "public".to_owned(),
            is_default: true,
            is_system: false,
        }]));
        script.list_objects.always(FakeReply::ok(vec![ObjectInfo {
            schema: Some("public".to_owned()),
            name: "orders".to_owned(),
            kind: ObjectKind::Table,
            parent_table: None,
        }]));
        script
    }

    fn request(driver: Arc<FakeDriver>, target: RequestTarget) -> ConnectRequest {
        ConnectRequest {
            connect_timeout: None,
            metadata: ConnectionMetadata {
                id: Uuid::new_v4(),
                name: "Fake".to_owned(),
                driver_id: "fake".to_owned(),
            },
            driver,
            target,
            workspace_settings: WorkspaceSettings::workspace(false),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            tls_not_used: false,
        }
    }

    fn file() -> RequestTarget {
        RequestTarget::File(FileEndpoint::open_existing(tablepro_test_support::fake_db_path()).unwrap())
    }

    fn network(credentials: Credentials, tls: TlsConfig, database: Option<&str>) -> RequestTarget {
        RequestTarget::Network {
            endpoint: NetworkEndpoint::new("db.example.com", 5432).unwrap(),
            ssh: None,
            credentials,
            database: database.map(str::to_owned),
            tls,
            options: Default::default(),
        }
    }

    fn password() -> Credentials {
        Credentials::Password {
            username: "app".to_owned(),
            password: SecretString::from("s3cret"),
        }
    }

    async fn establish(request: ConnectRequest, cancel: CancellationToken) -> Result<PendingSession, ConnectError> {
        connector()
            .establish(request, CredentialInteraction::Unattended, cancel)
            .await
    }

    #[tokio::test(start_paused = true)]
    async fn establish_reads_the_schemas_and_the_default_schema_objects() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, cataloguing()));

        let pending = establish(request(driver.clone(), file()), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(pending.schemas()[0].name, "public");
        assert_eq!(pending.objects()[0].name, "orders");
        assert_eq!(pending.metadata().name, "Fake");
        assert!(matches!(driver.requests()[0].target, ConnectTarget::File(_)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_named_instance_with_no_port_is_refused_before_a_tunnel_opens() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, cataloguing()));
        let mut target = network(password(), TlsConfig::verify_full(), Some("shop"));
        if let RequestTarget::Network { endpoint, ssh, .. } = &mut target {
            *endpoint = NetworkEndpoint::with_instance("sql01\\SALES", 1433, 1433).unwrap();
            *ssh = Some(SshConfig {
                destination: SshDestination::new("bastion", None, None).unwrap(),
                jump_hosts: Vec::new(),
                auth: SshAuth::Agent,
            });
        }

        let refused = establish(request(driver.clone(), target), CancellationToken::new()).await;

        assert!(matches!(
            refused.err(),
            Some(ConnectError::Driver(DriverError::Config(
                ConfigError::NamedInstanceOverSsh
            )))
        ));
        assert!(driver.requests().is_empty());
    }

    fn within(budget: u64, driver: Arc<FakeDriver>) -> ConnectRequest {
        ConnectRequest {
            connect_timeout: Some(Duration::from_secs(budget)),
            ..request(driver, network(password(), TlsConfig::verify_full(), Some("shop")))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connect_timeout_ends_the_whole_connect_as_a_connect_timeout() {
        let driver = Arc::new(FakeDriver::new(
            &FakeDriver::NETWORK_CAPABILITIES,
            [FakeReply::UntilStopped],
        ));
        let started = Instant::now();

        let outcome = establish(within(5, driver.clone()), CancellationToken::new()).await;

        assert_eq!(
            outcome.unwrap_err(),
            ConnectError::Driver(DriverError::Transport(TransportError::Timeout {
                phase: TimeoutPhase::Connect
            }))
        );
        assert_eq!(started.elapsed(), Duration::from_secs(5));
        let sent = driver.requests()[0].liveness;
        assert_eq!(sent.connect_timeout, Duration::from_secs(5));
        assert_eq!(sent.login_timeout, Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unreachable_supabase_direct_host_is_named_and_a_refused_password_is_not() {
        let direct = "db.abcdefghijklmnopqrst.supabase.co";
        let unreachable = DriverError::Transport(TransportError::Unreachable {
            endpoint: NetworkEndpoint::new(direct, 5432).unwrap(),
            detail: "network is unreachable".to_owned(),
        });
        let outcome = async |host: &str, error: &DriverError| {
            let driver = Arc::new(FakeDriver::new(
                &FakeDriver::NETWORK_CAPABILITIES,
                [FakeReply::err(error.clone())],
            ));
            let mut target = network(password(), TlsConfig::verify_full(), Some("postgres"));
            if let RequestTarget::Network { endpoint, .. } = &mut target {
                *endpoint = NetworkEndpoint::new(host, 5432).unwrap();
            }
            establish(request(driver, target), CancellationToken::new())
                .await
                .unwrap_err()
        };

        assert_eq!(
            outcome(direct, &unreachable).await,
            ConnectError::SupabaseDirectHost {
                host: direct.to_owned(),
                source: Box::new(unreachable.clone()),
            }
        );
        assert_eq!(
            outcome("aws-0-eu-central-1.pooler.supabase.com", &unreachable).await,
            ConnectError::Driver(unreachable)
        );
        let refused = DriverError::auth(None);
        assert_eq!(outcome(direct, &refused).await, ConnectError::Driver(refused));
    }

    #[tokio::test(start_paused = true)]
    async fn a_supabase_direct_host_slow_to_sign_in_keeps_the_timeout() {
        let driver = Arc::new(FakeDriver::new(
            &FakeDriver::NETWORK_CAPABILITIES,
            [FakeReply::UntilStopped],
        ));
        let mut slow = within(5, driver);
        if let RequestTarget::Network { endpoint, .. } = &mut slow.target {
            *endpoint = NetworkEndpoint::new("db.abcdefghijklmnopqrst.supabase.co", 5432).unwrap();
        }

        assert_eq!(
            establish(slow, CancellationToken::new()).await.unwrap_err(),
            ConnectError::Driver(DriverError::Transport(TransportError::Timeout {
                phase: TimeoutPhase::Connect
            }))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_connect_inside_its_timeout_connects_and_a_cancel_stays_a_cancel() {
        let slow = Arc::new(FakeDriver::new(
            &FakeDriver::NETWORK_CAPABILITIES,
            [FakeReply::Bounded {
                after: Duration::from_secs(3),
                outcome: Ok(cataloguing()),
            }],
        ));
        let pending = establish(within(5, slow), CancellationToken::new()).await;
        assert!(pending.is_ok(), "{:?}", pending.err());

        let stuck = Arc::new(FakeDriver::new(
            &FakeDriver::NETWORK_CAPABILITIES,
            [FakeReply::UntilStopped],
        ));
        let cancel = CancellationToken::new();
        let (cancelled, ()) = tokio::join!(establish(within(5, stuck), cancel.clone()), async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        });
        assert_eq!(cancelled.unwrap_err(), ConnectError::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn a_network_target_without_ssh_dials_direct_tcp() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, cataloguing()));
        let target = network(password(), TlsConfig::verify_full(), Some("shop"));

        let pending = establish(request(driver.clone(), target), CancellationToken::new())
            .await
            .unwrap();

        let ConnectTarget::Network(sent) = &driver.requests()[0].target else {
            panic!("a network request reached the driver as a file");
        };
        assert_eq!(sent.transport.kind(), TransportKind::DirectTcp);
        assert_eq!(sent.transport.service_endpoint().host(), "db.example.com");
        assert_eq!(sent.database.as_deref(), Some("shop"));
        assert!(pending.established().ssh_session.is_none());
    }

    const SOCKET_CAPABILITIES: DriverCapabilities = DriverCapabilities {
        network_options: &[tablepro_core::NetworkOption::LocalSocket(LocalSocket::Folder {
            file_prefix: ".s.PGSQL.",
            defaults: &["/run/postgresql"],
        })],
        ..FakeDriver::NETWORK_CAPABILITIES
    };

    const SOCKET_WITH_TLS: DriverCapabilities = DriverCapabilities {
        tls: Some(tablepro_core::TlsCapabilities {
            modes: &[TlsMode::Disable, TlsMode::VerifyFull],
            default_mode: TlsMode::Disable,
            tls_ports: &[],
            ca_file: false,
            client_identity: false,
            server_name_override: tablepro_core::ServerNameOverride::Unsupported,
        }),
        ..SOCKET_CAPABILITIES
    };

    fn socket_target() -> RequestTarget {
        RequestTarget::Network {
            endpoint: NetworkEndpoint::new("/run/postgresql", 5433).unwrap(),
            ssh: None,
            credentials: password(),
            database: Some("shop".to_owned()),
            tls: TlsConfig::disabled(),
            options: Default::default(),
        }
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn a_socket_host_dials_the_socket_the_engine_names() {
        let driver = Arc::new(FakeDriver::connecting(&SOCKET_CAPABILITIES, cataloguing()));

        let pending = establish(request(driver.clone(), socket_target()), CancellationToken::new())
            .await
            .unwrap();

        assert!(pending.established().ssh_session.is_none());
        let ConnectTarget::Network(sent) = &driver.requests()[0].target else {
            panic!("a network request reached the driver as a file");
        };
        assert_eq!(
            sent.transport.kind(),
            TransportKind::LocalSocket {
                path: PathBuf::from("/run/postgresql/.s.PGSQL.5433")
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_socket_host_is_refused_by_an_engine_without_one_and_over_tls() {
        let without = Arc::new(FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, cataloguing()));
        let refused = establish(request(without.clone(), socket_target()), CancellationToken::new()).await;
        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::LocalSocketUnsupported))
        );

        let driver = Arc::new(FakeDriver::connecting(&SOCKET_WITH_TLS, cataloguing()));
        let mut target = socket_target();
        if let RequestTarget::Network { tls, .. } = &mut target {
            *tls = TlsConfig::verify_full();
        }
        let refused = establish(request(driver.clone(), target), CancellationToken::new()).await;
        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::TlsOverLocalSocket))
        );
        assert!(without.requests().is_empty() && driver.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelled_establish_closes_late_connection() {
        let late = FakeReply::Late {
            after: Duration::from_secs(5),
            outcome: Ok(cataloguing()),
        };
        let driver = Arc::new(FakeDriver::new(&FakeDriver::FILE_CAPABILITIES, [late]));
        let cancel = CancellationToken::new();
        let cancelling = {
            let cancel = cancel.clone();
            async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                cancel.cancel();
            }
        };

        let (outcome, ()) = tokio::join!(establish(request(driver.clone(), file()), cancel), cancelling);

        assert_eq!(outcome.unwrap_err(), ConnectError::Cancelled);
        let connections = driver.connections();
        assert_eq!(connections.len(), 1, "the late connect never finished");
        assert!(connections[0].is_closed(), "the late connection was left open");
    }

    #[tokio::test(start_paused = true)]
    async fn kerberos_refused_for_driver_without_mode() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, cataloguing()));
        let target = network(Credentials::Integrated, TlsConfig::verify_full(), None);

        let refused = establish(request(driver.clone(), target), CancellationToken::new()).await;

        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::AuthModeUnsupported))
        );
        assert!(driver.requests().is_empty(), "the driver was asked anyway");
    }

    #[tokio::test(start_paused = true)]
    async fn an_access_token_that_cannot_be_sent_safely_never_reaches_the_driver() {
        static TOKEN: DriverCapabilities = DriverCapabilities {
            auth_modes: &[tablepro_core::AuthMode::EntraToken],
            ..FakeDriver::NETWORK_CAPABILITIES
        };
        let token = |text: &str| Credentials::AccessToken(SecretString::from(text));
        let cases = [
            (token("eyJ0"), TlsConfig::disabled(), ConfigError::AccessTokenNeedsTls),
            (token(" "), TlsConfig::verify_full(), ConfigError::AccessTokenMissing),
            (token("a b"), TlsConfig::verify_full(), ConfigError::AccessTokenInvalid),
        ];
        for (credentials, tls, expected) in cases {
            let driver = Arc::new(FakeDriver::connecting(&TOKEN, cataloguing()));

            let refused = establish(
                request(driver.clone(), network(credentials, tls, None)),
                CancellationToken::new(),
            )
            .await;

            assert_eq!(
                refused.unwrap_err(),
                ConnectError::Driver(DriverError::Config(expected))
            );
            assert!(driver.requests().is_empty(), "the driver was asked anyway");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_required_database_is_checked_before_connecting() {
        let driver = Arc::new(FakeDriver::connecting(&DATABASE_REQUIRED, cataloguing()));
        let target = network(password(), TlsConfig::verify_full(), Some("  "));

        let refused = establish(request(driver.clone(), target), CancellationToken::new()).await;

        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::DatabaseRequired))
        );
        assert!(driver.requests().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_driver_refuses_a_network_target() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, cataloguing()));
        let target = network(password(), TlsConfig::disabled(), None);

        let refused = establish(request(driver, target), CancellationToken::new()).await;

        assert!(matches!(
            refused,
            Err(ConnectError::Driver(DriverError::Unsupported { .. }))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_catalog_read_closes_the_connection() {
        let mut script = ConnectionScript::default();
        script
            .list_schemas
            .always(FakeReply::err(DriverError::server("no access")));
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, script));

        let refused = establish(request(driver.clone(), file()), CancellationToken::new()).await;

        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Driver(DriverError::server("no access"))
        );
        assert!(driver.connections()[0].is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn discard_closes_connection() {
        let driver = Arc::new(FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, cataloguing()));
        let pending = establish(request(driver.clone(), file()), CancellationToken::new())
            .await
            .unwrap();

        let report = pending.discard().await;

        assert_eq!(report, CloseReport::Closed);
        assert!(driver.connections()[0].is_closed());
    }
}
