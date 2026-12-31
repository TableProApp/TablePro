use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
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
            authorization: authorization(&target.credentials)?,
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
        let uri = parse_uri(next_uri)?;
        self.fetch(Method::GET, &uri, None, false, stage).await
    }

    /// Stop a running query on the coordinator. Best effort: a stop that
    /// cannot be sent leaves the query to its own timeout.
    pub(crate) async fn cancel(&self, uri: &str) -> Result<(), DriverError> {
        let uri = parse_uri(uri)?;
        let request = self.build(Method::DELETE, &uri, None, false)?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        answered.map_err(|error| network_error(&error, RequestStage::Statement))?;
        Ok(())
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

fn authorization(credentials: &Credentials) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    if secret.is_empty() {
        return Ok(None);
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
    use secrecy::SecretString;

    use super::*;

    fn credentials(username: &str, password: &str) -> Credentials {
        Credentials::Password {
            username: username.to_owned(),
            password: SecretString::from(password.to_owned()),
        }
    }

    #[test]
    fn a_password_makes_a_basic_header_and_no_password_makes_none() {
        assert_eq!(authorization(&credentials("ada", "")).unwrap(), None);
        let header = authorization(&credentials("ada", "pw")).unwrap().expect("a header");
        assert_eq!(header, "Basic YWRhOnB3");
        assert!(header.is_sensitive());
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
