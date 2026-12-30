use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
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
use crate::response::QueryResponse;

/// A connection kept longer may be one a proxy between has let go, and a
/// request on it would wait for an answer that never comes.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// A `/query` answer is held whole before it is read, so it is bounded.
/// A larger result is read by paging, not by one request.
const QUERY_LIMIT: usize = 64 << 20;

/// Enough for any refusal, from a proxy's error page too.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// The requests of one login to one server.
pub(crate) struct InfluxClient {
    http: HttpClient,
    query: Uri,
    ping: Uri,
    authorization: Option<HeaderValue>,
    agent: HeaderValue,
}

impl InfluxClient {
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
        let uri = |path: &str| {
            format!("{service}{path}")
                .parse::<Uri>()
                .map_err(|error| DriverError::Protocol(format!("{service}{path} is not a URL: {error}")))
        };
        let agent = format!("{APPLICATION_NAME}/{}", environment.client_version);
        let client = Self {
            http,
            query: uri("/query")?,
            ping: uri("/ping")?,
            authorization: authorization(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// The server's version, read from the header the health check
    /// answers. The route's own transport failure comes through here.
    pub(crate) async fn ping(&self, stage: RequestStage) -> Result<String, DriverError> {
        let request = self
            .base(Method::GET, &self.ping)
            .body(Full::new(Bytes::new()))
            .map_err(request_error)?;
        let response = self.send(stage, request).await?;
        if response.status() != StatusCode::NO_CONTENT && response.status() != StatusCode::OK {
            let status = response.status();
            return Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?));
        }
        Ok(response
            .headers()
            .get("x-influxdb-version")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned())
    }

    /// One InfluxQL statement against a database, answered whole. A `db`
    /// of `""` runs a statement that names no database, such as
    /// `SHOW DATABASES`.
    pub(crate) async fn run(
        &self,
        stage: RequestStage,
        database: &str,
        influxql: &str,
    ) -> Result<QueryResponse, DriverError> {
        // POST keeps a long statement out of the request line, and
        // `epoch=ns` returns `time` as integer nanoseconds, not a string.
        let mut form = format!("q={}&epoch=ns", form_encode(influxql));
        if !database.is_empty() {
            form.push_str("&db=");
            form.push_str(&form_encode(database));
        }
        let request = self
            .base(Method::POST, &self.query)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Full::new(Bytes::from(form)))
            .map_err(request_error)?;
        let response = self.send(stage, request).await?;
        let status = response.status();
        let body = collected(response, QUERY_LIMIT, stage).await?;
        if status != StatusCode::OK {
            return Err(refused(status, &body));
        }
        QueryResponse::parse(&body)
    }

    fn base(&self, method: Method, uri: &Uri) -> http::request::Builder {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri.clone())
            .header(USER_AGENT, self.agent.clone());
        if let Some(authorization) = &self.authorization {
            builder = builder.header(AUTHORIZATION, authorization.clone());
        }
        builder
    }

    async fn send(&self, stage: RequestStage, request: Request<Body>) -> Result<Response<Incoming>, DriverError> {
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        answered.map_err(|error| network_error(&error, stage))
    }
}

async fn collected(response: Response<Incoming>, limit: usize, stage: RequestStage) -> Result<Bytes, DriverError> {
    match Limited::new(response.into_body(), limit).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(DriverError::Protocol(format!(
            "the server's answer is longer than {limit} bytes"
        ))),
        Err(error) => Err(network_error(error.as_ref(), stage)),
    }
}

fn request_error(error: http::Error) -> DriverError {
    DriverError::Protocol(format!("a request could not be written: {error}"))
}

/// The token as InfluxDB takes it: `Authorization: Token <token>` for a
/// 2.x token given as the password alone, HTTP Basic for a 1.x user name
/// and password.
fn authorization(credentials: &Credentials) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    let header = match (username.trim(), secret.trim()) {
        ("", "") => return Ok(None),
        ("", token) => format!("Token {token}"),
        (username, _) => format!("Basic {}", STANDARD.encode(format!("{username}:{secret}"))),
    };
    let mut value = HeaderValue::from_str(&header).map_err(|_| DriverError::auth(None))?;
    value.set_sensitive(true);
    Ok(Some(value))
}

/// Percent-encode one `application/x-www-form-urlencoded` value. Only the
/// unreserved set stays, so `q` carries any InfluxQL whole.
fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;

    fn header(username: &str, password: &str) -> Option<HeaderValue> {
        authorization(&Credentials::Password {
            username: username.to_owned(),
            password: SecretString::from(password.to_owned()),
        })
        .unwrap()
    }

    #[test]
    fn a_password_alone_is_a_token_and_a_user_name_makes_it_a_login() {
        assert_eq!(header("", ""), None);
        assert_eq!(header("", " tok3n\n").unwrap(), "Token tok3n");
        assert_eq!(header("ada", "pw").unwrap(), "Basic YWRhOnB3");
        assert!(header("", "tok3n").unwrap().is_sensitive());
    }

    #[test]
    fn a_value_keeps_only_the_unreserved_set() {
        assert_eq!(form_encode("SELECT * FROM \"m\""), "SELECT%20%2A%20FROM%20%22m%22");
        assert_eq!(form_encode("a-b_c.d~e"), "a-b_c.d~e");
    }
}
