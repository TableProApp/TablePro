use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode};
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

/// A connection a proxy let go sits idle no longer than this before a new
/// request opens its own.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// An object page or a GraphQL answer read whole. A vector of a few
/// thousand floats to a row keeps this generous.
const RESPONSE_LIMIT: usize = 64 << 20;

/// Enough for any refusal, a proxy's error page included.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// One answer from the server: the status, and the body already read.
pub(crate) struct HttpAnswer {
    pub(crate) status: StatusCode,
    pub(crate) body: Bytes,
}

/// The requests of one login to one Weaviate cluster. The base URL names
/// the service the transport reaches, which is what the Host header and
/// the certificate are about, not the socket it opens.
pub(crate) struct WeaviateClient {
    http: HttpClient,
    base: String,
    authorization: Option<HeaderValue>,
    agent: HeaderValue,
}

impl WeaviateClient {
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
        let agent = format!("{APPLICATION_NAME}/{}", environment.client_version);
        let client = Self {
            http,
            base: route.service_url(),
            authorization: authorization(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// One request, its body read whole. The caller reads the status: a
    /// create answers 200 or 201, a delete 204, a missing object 404, and
    /// `errors::refused` turns anything else into the app's error.
    pub(crate) async fn send(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<HttpAnswer, DriverError> {
        let uri = format!("{}{path}", self.base);
        let mut request = Request::builder()
            .method(method)
            .uri(uri.as_str())
            .header(USER_AGENT, self.agent.clone());
        if body.is_some() {
            request = request.header(CONTENT_TYPE, "application/json");
        }
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
        }
        let request = request
            .body(Full::new(body.unwrap_or_default()))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        let response = answered.map_err(|error| network_error(&error, stage))?;
        let status = response.status();
        let body = collected(response, RESPONSE_LIMIT.max(REFUSAL_LIMIT), stage).await?;
        Ok(HttpAnswer { status, body })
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

/// The API key as Weaviate takes it, a Bearer token. A user name beside
/// it makes an HTTP Basic login, which a proxy in front may want.
fn authorization(credentials: &Credentials) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    let header = match (username.trim(), secret.trim()) {
        ("", "") => return Ok(None),
        ("", key) => format!("Bearer {key}"),
        (username, _) => format!("Basic {}", STANDARD.encode(format!("{username}:{secret}"))),
    };
    let mut value = HeaderValue::from_str(&header).map_err(|_| DriverError::auth(None))?;
    value.set_sensitive(true);
    Ok(Some(value))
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
    fn a_key_alone_is_a_bearer_token_and_a_user_name_makes_it_basic() {
        assert_eq!(header("", ""), None);
        assert_eq!(header("", " key-123\n").unwrap(), "Bearer key-123");
        assert_eq!(header("ada", "pw").unwrap(), "Basic YWRhOnB3");
        assert!(header("", "key-123").unwrap().is_sensitive());
    }
}
