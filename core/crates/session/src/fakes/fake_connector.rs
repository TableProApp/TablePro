use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;
use secrecy::SecretString;
use tablepro_core::credentials::{CredentialInteraction, CredentialPrompt, PromptPurpose, PromptReply};
use tablepro_core::{
    ConfigError, Credentials, DriverError, FileEndpoint, LivenessPolicy, NetworkEndpoint, SshFailure, TlsConfig,
    TransportError, WorkspaceSettings,
};
use tablepro_test_support::{ConnectionScript, FakeConnection, FakeDriver};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{FakeShellTunnel, FakeTunnel};
use crate::connect::{
    ConnectError, ConnectRequest, ConnectionMetadata, Connector, PendingSession, RequestTarget, SshTunnel,
};
use crate::link::EstablishedConnection;

/// One scripted `establish` result.
#[derive(Debug, Clone)]
pub enum FakeEstablish {
    Connect(ConnectionScript),
    // As Connect, with the connection running through `tunnel`.
    ConnectThrough {
        script: ConnectionScript,
        tunnel: Arc<FakeTunnel>,
    },
    // As Connect, through a tunnel whose SSH host opens shells.
    ConnectWithShells {
        script: ConnectionScript,
        tunnel: Arc<FakeShellTunnel>,
    },
    Fail(ConnectError),
    // Concurrent tests must finish their setup before a failure can change the visible state.
    FailAfterRelease {
        release: CancellationToken,
        error: ConnectError,
    },
    /// Connects after `after` whatever the cancel token says, the way a
    /// driver blocked in a C call does.
    Late {
        after: Duration,
        script: ConnectionScript,
    },
    /// Never connects; ends with `Cancelled` when cancelled.
    UntilCancelled,
    /// Asks about an unknown host key the way ssh does: through the
    /// prompter when attended, and never otherwise. A yes connects; a
    /// no, or nobody to ask, fails as a declined host key.
    AskHostKey {
        host: String,
        fingerprint: String,
        script: ConnectionScript,
    },
}

impl FakeEstablish {
    /// The error ssh gives for an unknown host key nobody accepted.
    pub fn declined_host_key(host: &str, fingerprint: &str) -> ConnectError {
        ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
            SshFailure::HostKeyUnknown {
                host: host.to_owned(),
                algorithm: "ED25519".to_owned(),
                sha256_fingerprint: fingerprint.to_owned(),
                trust_allowed: true,
                declined: true,
            },
        )))
    }
}

/// What one `establish` call was asked.
#[derive(Debug, Clone)]
pub struct EstablishCall {
    pub at: Instant,
    pub request: ConnectRequest,
    pub attended: bool,
}

#[derive(Default)]
struct State {
    replies: VecDeque<FakeEstablish>,
    otherwise: Option<FakeEstablish>,
    calls: Vec<EstablishCall>,
    connections: Vec<Arc<FakeConnection>>,
}

/// A `Connector` that answers from a script and builds sessions over
/// `FakeConnection`s, so tests see what each attempt left behind.
#[derive(Clone, Default)]
pub struct FakeConnector {
    state: Arc<Mutex<State>>,
}

impl FakeConnector {
    pub fn new(replies: impl IntoIterator<Item = FakeEstablish>) -> Self {
        let connector = Self::default();
        connector.lock().replies.extend(replies);
        connector
    }

    /// The reply once the scripted ones run out.
    pub fn always(self, reply: FakeEstablish) -> Self {
        self.lock().otherwise = Some(reply);
        self
    }

    pub fn calls(&self) -> Vec<EstablishCall> {
        self.lock().calls.clone()
    }

    /// Every connection an attempt built, in order, including ones that
    /// finished too late to be adopted.
    pub fn connections(&self) -> Vec<Arc<FakeConnection>> {
        self.lock().connections.clone()
    }

    /// A request for a file the fake driver opens, for tests that need
    /// a request and do not care where it goes.
    pub fn request() -> Result<ConnectRequest, ConfigError> {
        Ok(ConnectRequest {
            connect_timeout: None,
            metadata: ConnectionMetadata {
                id: Uuid::new_v4(),
                name: "Fake".to_owned(),
                driver_id: "fake".to_owned(),
            },
            driver: Arc::new(FakeDriver::connecting(
                &FakeDriver::FILE_CAPABILITIES,
                ConnectionScript::default(),
            )),
            target: RequestTarget::File(FileEndpoint::open_existing(tablepro_test_support::fake_db_path())?),
            workspace_settings: WorkspaceSettings::workspace(false),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            tls_not_used: false,
        })
    }

    /// A request for a server at `host:port`, for tests where the network
    /// has to reach it.
    pub fn network_request(host: &str, port: u16) -> Result<ConnectRequest, ConfigError> {
        Ok(ConnectRequest {
            target: RequestTarget::Network {
                endpoint: NetworkEndpoint::new(host, port)?,
                ssh: None,
                credentials: Credentials::Password {
                    username: "app".to_owned(),
                    password: SecretString::from("secret"),
                },
                database: None,
                tls: TlsConfig::disabled(),
                options: Default::default(),
            },
            driver: Arc::new(FakeDriver::connecting(
                &FakeDriver::NETWORK_CAPABILITIES,
                ConnectionScript::default(),
            )),
            ..Self::request()?
        })
    }

    /// A pending session over a new fake connection, without a connector.
    pub fn pending_session(request: ConnectRequest, script: ConnectionScript) -> (PendingSession, Arc<FakeConnection>) {
        Self::pending_session_through(request, script, None)
    }

    // As pending_session, with the connection running through `tunnel`.
    pub fn pending_session_through(
        request: ConnectRequest,
        script: ConnectionScript,
        tunnel: Option<Arc<dyn SshTunnel>>,
    ) -> (PendingSession, Arc<FakeConnection>) {
        let connection = Arc::new(FakeConnection::new(script));
        let pending = PendingSession::new(
            request,
            EstablishedConnection {
                connection: connection.clone(),
                ssh_session: tunnel,
                ssh_transport: None,
            },
            Vec::new(),
            Vec::new(),
            LivenessPolicy::DESKTOP.close_timeout,
        );
        (pending, connection)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn adopt(&self, request: ConnectRequest, script: ConnectionScript) -> PendingSession {
        self.adopt_through(request, script, None)
    }

    fn adopt_through(
        &self,
        request: ConnectRequest,
        script: ConnectionScript,
        tunnel: Option<Arc<dyn SshTunnel>>,
    ) -> PendingSession {
        let (pending, connection) = Self::pending_session_through(request, script, tunnel);
        self.lock().connections.push(connection);
        pending
    }
}

impl Connector for FakeConnector {
    fn establish(
        &self,
        request: ConnectRequest,
        interaction: CredentialInteraction,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<PendingSession, ConnectError>> {
        let reply = {
            let mut state = self.lock();
            state.calls.push(EstablishCall {
                at: Instant::now(),
                request: request.clone(),
                attended: matches!(interaction, CredentialInteraction::Attended(_)),
            });
            state.replies.pop_front().or_else(|| state.otherwise.clone())
        };
        let connector = self.clone();
        Box::pin(async move {
            match reply {
                Some(FakeEstablish::Connect(script)) => Ok(connector.adopt(request, script)),
                Some(FakeEstablish::ConnectThrough { script, tunnel }) => {
                    Ok(connector.adopt_through(request, script, Some(tunnel)))
                }
                Some(FakeEstablish::ConnectWithShells { script, tunnel }) => {
                    Ok(connector.adopt_through(request, script, Some(tunnel)))
                }
                Some(FakeEstablish::Fail(error)) => Err(error),
                Some(FakeEstablish::FailAfterRelease { release, error }) => {
                    tokio::select! {
                        () = release.cancelled() => Err(error),
                        () = cancel.cancelled() => Err(ConnectError::Cancelled),
                    }
                }
                Some(FakeEstablish::Late { after, script }) => {
                    tokio::time::sleep(after).await;
                    Ok(connector.adopt(request, script))
                }
                Some(FakeEstablish::UntilCancelled) => {
                    cancel.cancelled().await;
                    Err(ConnectError::Cancelled)
                }
                Some(FakeEstablish::AskHostKey {
                    host,
                    fingerprint,
                    script,
                }) => {
                    let reply = match interaction {
                        CredentialInteraction::Attended(prompter) => {
                            prompter
                                .prompt(CredentialPrompt {
                                    purpose: PromptPurpose::SshHostKeyConfirmation {
                                        host: host.clone(),
                                        algorithm: "ED25519".to_owned(),
                                        fingerprint: fingerprint.clone(),
                                    },
                                    target: host.clone(),
                                    fields: Vec::new(),
                                    offer_remember: false,
                                })
                                .await
                        }
                        CredentialInteraction::Unattended => PromptReply::Cancelled,
                    };
                    match reply {
                        PromptReply::Submitted { .. } => Ok(connector.adopt(request, script)),
                        PromptReply::Cancelled => Err(FakeEstablish::declined_host_key(&host, &fingerprint)),
                    }
                }
                None => Err(ConnectError::UnknownDriver(
                    "FakeConnector has no scripted establish result".to_owned(),
                )),
            }
        })
    }
}

impl std::fmt::Debug for FakeConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        f.debug_struct("FakeConnector")
            .field("queued", &state.replies.len())
            .field("calls", &state.calls.len())
            .finish_non_exhaustive()
    }
}
