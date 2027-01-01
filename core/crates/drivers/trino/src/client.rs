use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::uri::Scheme;
use http::{HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget, TlsMode,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::refused;
use crate::protocol::QueryResults;

/// A connection kept longer may be one a proxy between has let go.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Enough for one batch's JSON. Rows are read batch by batch, so no one
/// answer holds a whole result.
const ANSWER_LIMIT: usize = 64 << 20;

/// Enough for any refusal, from a proxy's error page too.
const REFUSAL_LIMIT: usize = 64 << 10;

/// A busy coordinator answers a poll with 503 and a `Retry-After`; the
/// client tries again a few times before it gives up.
const BUSY_RETRIES: u32 = 5;
const BUSY_BACKOFF: Duration = Duration::from_millis(100);

const TRINO_USER: HeaderName = HeaderName::from_static("x-trino-user");
const TRINO_SOURCE: HeaderName = HeaderName::from_static("x-trino-source");
const TRINO_CATALOG: HeaderName = HeaderName::from_static("x-trino-catalog");
const TRINO_SCHEMA: HeaderName = HeaderName::from_static("x-trino-schema");
const TRINO_TIME_ZONE: HeaderName = HeaderName::from_static("x-trino-time-zone");

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// The requests of one login to one coordinator.
pub(crate) struct TrinoClient {
    http: HttpClient,
    statement: Uri,
    user: HeaderValue,
    source: HeaderValue,
    agent: HeaderValue,
    authorization: Option<HeaderValue>,
    catalog: Option<HeaderValue>,
    schema: Option<HeaderValue>,
    time_zone: HeaderValue,
}

impl TrinoClient {
    pub(crate) fn new(
        target: &NetworkTarget,
        route: &HttpRoute,
        liveness: &LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<(Self, CertificateRequests), DriverError> {
        let authorization = authorization(&target.credentials, target.tls.mode)?;
        let connector = TransportConnector::new(target.transport.clone(), liveness.connect_timeout);
        let mut tls = build_client_config(&target.tls)?;
        let certificate_requests = tls.as_mut().map(CertificateRequests::watch).unwrap_or_default();
        let mut builder = HyperClient::builder(TokioExecutor::new());
        builder.pool_idle_timeout(POOL_IDLE_TIMEOUT);
        let http = match tls {
            None => HttpClient::Plain(builder.build(connector)),
            Some(config) => HttpClient::Secured(builder.build(secured(connector, config, target.tls_server_name())?)),
        };
        let service = route.service_url();
        let statement = format!("{service}/v1/statement")
            .parse::<Uri>()
            .map_err(|error| DriverError::Protocol(format!("{service}/v1/statement is not a URL: {error}")))?;
        let user = user_header(&target.credentials)?;
        let agent = HeaderValue::from_str(&format!("{APPLICATION_NAME}/{}", environment.client_version))
            .unwrap_or(HeaderValue::from_static(APPLICATION_NAME));
        let client = Self {
            http,
            statement,
            user,
            source: HeaderValue::from_static(APPLICATION_NAME),
            agent,
            authorization,
            catalog: optional_header(target.database.as_deref()),
            schema: None,
            time_zone: HeaderValue::from_static("UTC"),
        };
        Ok((client, certificate_requests))
    }

    /// Submit a statement. The first answer carries the `nextUri` that
    /// every poll and the stop then follow.
    pub(crate) async fn start(&self, sql: &str, stage: RequestStage) -> Result<QueryResults, DriverError> {
        let uri = self.statement.clone();
        self.fetch(Method::POST, &uri, Some(Bytes::from(sql.to_owned())), true, stage)
            .await
    }

    /// Bring the next batch of a running query.
    pub(crate) async fn advance(&self, next_uri: &str, stage: RequestStage) -> Result<QueryResults, DriverError> {
        let uri = self.follow(next_uri)?;
        self.fetch(Method::GET, &uri, None, false, stage).await
    }

    /// Stop a running query on the coordinator. Best effort: a stop that
    /// cannot be sent leaves the query to its own timeout.
    pub(crate) async fn cancel(&self, uri: &str) -> Result<(), DriverError> {
        let uri = self.follow(uri)?;
        let request = self.build(Method::DELETE, &uri, None, false)?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        answered.map_err(|error| network_error(&error, RequestStage::Statement))?;
        Ok(())
    }

    // An address the coordinator named. The connector refuses plain HTTP after TLS without saying why.
    fn follow(&self, uri: &str) -> Result<Uri, DriverError> {
        let uri = parse_uri(uri)?;
        if matches!(self.http, HttpClient::Secured(_)) && uri.scheme() != Some(&Scheme::HTTPS) {
            return Err(DriverError::Protocol(
                "the coordinator answered an HTTPS request with a plain http:// address, so it was not followed. A \
                 coordinator behind a TLS proxy needs http-server.process-forwarded=true"
                    .to_owned(),
            ));
        }
        Ok(uri)
    }

    async fn fetch(
        &self,
        method: Method,
        uri: &Uri,
        body: Option<Bytes>,
        statement_headers: bool,
        stage: RequestStage,
    ) -> Result<QueryResults, DriverError> {
        let mut attempt = 0;
        loop {
            let request = self.build(method.clone(), uri, body.clone(), statement_headers)?;
            let answered = match &self.http {
                HttpClient::Plain(client) => client.request(request).await,
                HttpClient::Secured(client) => client.request(request).await,
            };
            let response = answered.map_err(|error| network_error(&error, stage))?;
            let status = response.status();
            if status == StatusCode::OK {
                let body = collected(response, ANSWER_LIMIT, stage).await?;
                return serde_json::from_slice(&body).map_err(|error| {
                    DriverError::Protocol(format!("the coordinator's answer could not be read: {error}"))
                });
            }
            if busy(status) && attempt < BUSY_RETRIES {
                attempt += 1;
                tokio::time::sleep(BUSY_BACKOFF).await;
                continue;
            }
            return Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?));
        }
    }

    fn build(
        &self,
        method: Method,
        uri: &Uri,
        body: Option<Bytes>,
        statement_headers: bool,
    ) -> Result<Request<Body>, DriverError> {
        let mut request = Request::builder()
            .method(method)
            .uri(uri.clone())
            .header(USER_AGENT, self.agent.clone())
            .header(TRINO_USER, self.user.clone())
            .header(TRINO_SOURCE, self.source.clone())
            .header(TRINO_TIME_ZONE, self.time_zone.clone());
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
        }
        if statement_headers {
            request = request.header(CONTENT_TYPE, "text/plain");
            if let Some(catalog) = &self.catalog {
                request = request.header(TRINO_CATALOG, catalog.clone());
            }
            if let Some(schema) = &self.schema {
                request = request.header(TRINO_SCHEMA, schema.clone());
            }
        }
        request
            .body(Full::new(body.unwrap_or_default()))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))
    }
}

/// A coordinator too busy to take the request now, which the client
/// tries again.
fn busy(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::BAD_GATEWAY | StatusCode::TOO_MANY_REQUESTS
    )
}

fn parse_uri(uri: &str) -> Result<Uri, DriverError> {
    uri.parse::<Uri>().map_err(|error| {
        DriverError::Protocol(format!(
            "the coordinator named a URL the driver could not read: {error}"
        ))
    })
}

async fn collected(response: Response<Incoming>, limit: usize, stage: RequestStage) -> Result<Bytes, DriverError> {
    match Limited::new(response.into_body(), limit).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(DriverError::Protocol(format!(
            "the coordinator's answer is longer than {limit} bytes"
        ))),
        Err(error) => Err(network_error(error.as_ref(), stage)),
    }
}

fn user_header(credentials: &Credentials) -> Result<HeaderValue, DriverError> {
    let Credentials::Password { username, .. } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    HeaderValue::from_str(username).map_err(|_| DriverError::auth(None))
}

fn authorization(credentials: &Credentials, tls: TlsMode) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    if secret.is_empty() {
        return Ok(None);
    }
    // As on the Mac, through a tunnel and to this machine too.
    if !tls.requires_tls() {
        return Err(DriverError::Config(ConfigError::PasswordNeedsTls));
    }
    let encoded = STANDARD.encode(format!("{username}:{secret}"));
    let mut value = HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|_| DriverError::auth(None))?;
    value.set_sensitive(true);
    Ok(Some(value))
}

fn optional_header(value: Option<&str>) -> Option<HeaderValue> {
    value
        .filter(|value| !value.is_empty())
        .and_then(|value| HeaderValue::from_str(value).ok())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use secrecy::SecretString;
    use tablepro_core::{
        ConnectOptions, ConnectTarget, DatabaseDriver, NetworkEndpoint, TlsConfig, Transport, TransportError,
        TransportKind, TransportRoute, TransportStream, WorkspaceSettings,
    };
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::driver::TrinoDriver;

    fn credentials(username: &str, password: &str) -> Credentials {
        Credentials::Password {
            username: username.to_owned(),
            password: SecretString::from(password.to_owned()),
        }
    }

    #[test]
    fn a_password_makes_a_basic_header_and_no_password_makes_none() {
        for tls in [TlsMode::Disable, TlsMode::VerifyFull] {
            assert_eq!(authorization(&credentials("ada", ""), tls).unwrap(), None, "{tls:?}");
        }
        let header = authorization(&credentials("ada", "pw"), TlsMode::Require)
            .unwrap()
            .expect("a header");
        assert_eq!(header, "Basic YWRhOnB3");
        assert!(header.is_sensitive());
    }

    // Counts the streams asked of it, and opens none.
    #[derive(Debug)]
    struct Counted {
        service: NetworkEndpoint,
        kind: TransportKind,
        opened: AtomicUsize,
    }

    #[async_trait]
    impl Transport for Counted {
        fn service_endpoint(&self) -> &NetworkEndpoint {
            &self.service
        }

        fn kind(&self) -> TransportKind {
            self.kind.clone()
        }

        fn route(&self) -> TransportRoute {
            TransportRoute::InProcess
        }

        async fn open(&self) -> Result<Box<dyn TransportStream>, TransportError> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            Err(TransportError::Refused {
                endpoint: self.service.clone(),
            })
        }

        async fn reroute(&self, endpoint: NetworkEndpoint) -> Result<Arc<dyn Transport>, TransportError> {
            Err(TransportError::Refused { endpoint })
        }

        async fn explain_closed_stream(&self) -> Option<TransportError> {
            None
        }
    }

    fn target(host: &str, kind: TransportKind, password: &str, tls: TlsConfig) -> (NetworkTarget, Arc<Counted>) {
        let transport = Arc::new(Counted {
            service: NetworkEndpoint::new(host, 8080).unwrap(),
            kind,
            opened: AtomicUsize::new(0),
        });
        let target = NetworkTarget {
            transport: transport.clone(),
            credentials: credentials("ada", password),
            database: None,
            tls,
            options: Default::default(),
        };
        (target, transport)
    }

    async fn connect(target: NetworkTarget) -> DriverError {
        let options = ConnectOptions {
            target: ConnectTarget::Network(target),
            workspace_settings: WorkspaceSettings::workspace(false),
            liveness: LivenessPolicy::DESKTOP,
            environment: ConnectEnvironment::new("test"),
        };
        match TrinoDriver.connect(options, CancellationToken::new()).await {
            Ok(_) => panic!("nothing listens"),
            Err(error) => error,
        }
    }

    #[tokio::test]
    async fn a_password_is_refused_without_tls_before_anything_is_dialed() {
        let ssh = TransportKind::SshForward {
            destination: "bastion".to_owned(),
        };
        for (host, kind) in [
            ("trino.example.com", TransportKind::DirectTcp),
            ("localhost", TransportKind::DirectTcp),
            ("trino.example.com", ssh),
        ] {
            let (refused, transport) = target(host, kind.clone(), "pw", TlsConfig::disabled());

            assert_eq!(
                connect(refused).await,
                DriverError::Config(ConfigError::PasswordNeedsTls),
                "{host} {kind:?}"
            );
            assert_eq!(transport.opened.load(Ordering::SeqCst), 0, "{host} {kind:?}");

            let (without_password, transport) = target(host, kind.clone(), "", TlsConfig::disabled());

            assert_ne!(
                connect(without_password).await,
                DriverError::Config(ConfigError::PasswordNeedsTls),
                "{host} {kind:?}"
            );
            assert_ne!(transport.opened.load(Ordering::SeqCst), 0, "{host} {kind:?}");
        }
    }

    #[tokio::test]
    async fn a_plain_address_after_tls_is_neither_polled_nor_deleted() {
        let tls = TlsConfig {
            mode: TlsMode::Require,
            ..TlsConfig::disabled()
        };
        let (target, transport) = target("trino.example.com", TransportKind::DirectTcp, "pw", tls);
        let liveness = LivenessPolicy::DESKTOP;
        let route = HttpRoute::new(&target, &liveness);
        let (client, _) = TrinoClient::new(&target, &route, &liveness, &ConnectEnvironment::new("test")).unwrap();
        let plain = "http://trino.example.com:8080/v1/statement/executing/q1/y/1";

        let polled = client.advance(plain, RequestStage::Statement).await;
        let deleted = client.cancel(plain).await;

        assert!(matches!(polled, Err(DriverError::Protocol(text)) if text.contains("process-forwarded")));
        assert!(matches!(deleted, Err(DriverError::Protocol(_))));
        assert_eq!(transport.opened.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_user_header_carries_the_name() {
        assert_eq!(user_header(&credentials("ada", "pw")).unwrap(), "ada");
    }

    #[test]
    fn a_busy_answer_is_retried() {
        assert!(busy(StatusCode::SERVICE_UNAVAILABLE));
        assert!(busy(StatusCode::TOO_MANY_REQUESTS));
        assert!(!busy(StatusCode::NOT_FOUND));
    }
}
