//! The HTTP client of one login to one Typesense server, and the REST
//! calls the driver makes on it.
//!
//! Every connection is dialled through the target's transport, so the URL
//! only names the service for the Host header and the TLS name: a direct
//! socket and an SSH forward take the same path, and a forward never
//! reaches a DNS lookup of a name only the far side can resolve.

use std::time::Duration;

use http::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use http::{HeaderName, HeaderValue, Method, Request, Response, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use serde::Deserialize;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::refused;

/// A connection a proxy between may have let go is never kept long enough
/// for a request on it to wait for an answer that never comes.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Enough for a collection list, a schema or a refusal. A search's hits
/// come under the search's own bound, which the caller sets.
pub(crate) const METADATA_LIMIT: usize = 8 << 20;

/// The header that carries the one key every request is signed with.
const API_KEY_HEADER: &str = "x-typesense-api-key";

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// A Typesense collection's schema, which the sidebar reads as a table
/// and the grid as its columns.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Collection {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) num_documents: u64,
    #[serde(default)]
    pub(crate) fields: Vec<Field>,
    #[serde(default)]
    pub(crate) default_sorting_field: Option<String>,
}

/// One field of a collection's schema.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Field {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) field_type: String,
    #[serde(default)]
    pub(crate) optional: bool,
    #[serde(default)]
    pub(crate) facet: bool,
}

/// What `/debug` says the server is.
#[derive(Debug, Default, Deserialize)]
struct Debug {
    #[serde(default)]
    version: String,
}

/// The requests of one login to one server.
pub(crate) struct TypesenseApi {
    http: HttpClient,
    service: String,
    api_key: HeaderValue,
    agent: HeaderValue,
}

impl TypesenseApi {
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
            service: route.service_url(),
            api_key: api_key(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// `/health`, the one call that needs no key: the login's first
    /// request, where a wrong key or a failed handshake shows up. The
    /// key is sent anyway, so a server behind an auth proxy also answers.
    pub(crate) async fn health(&self, stage: RequestStage) -> Result<(), DriverError> {
        self.get(stage, "/health", METADATA_LIMIT).await.map(|_| ())
    }

    /// The server's version, read from `/debug`.
    pub(crate) async fn version(&self) -> Result<String, DriverError> {
        let body = self
            .get(RequestStage::Login { tls_requested: false }, "/debug", METADATA_LIMIT)
            .await?;
        let debug: Debug = serde_json::from_slice(&body).map_err(|error| {
            DriverError::Protocol(format!("the server's `/debug` answer could not be read: {error}"))
        })?;
        Ok(debug.version)
    }

    pub(crate) async fn collections(&self) -> Result<Vec<Collection>, DriverError> {
        let body = self
            .get(RequestStage::Statement, "/collections", METADATA_LIMIT)
            .await?;
        serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the collection list could not be read: {error}")))
    }

    pub(crate) async fn collection(&self, name: &str) -> Result<Collection, DriverError> {
        let path = format!("/collections/{}", escape(name));
        let body = self.get(RequestStage::Statement, &path, METADATA_LIMIT).await?;
        serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the collection schema could not be read: {error}")))
    }

    /// A console request: the verb, the path and body the user typed. The
    /// caller has already decided it may run on a read-only connection.
    pub(crate) async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Bytes, DriverError> {
        self.send(RequestStage::Statement, method, path, body, limit).await
    }

    async fn get(&self, stage: RequestStage, path: &str, limit: usize) -> Result<Bytes, DriverError> {
        self.send(stage, Method::GET, path, None, limit).await
    }

    async fn send(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Bytes, DriverError> {
        let uri: Uri = format!("{}{path}", self.service)
            .parse()
            .map_err(|error| DriverError::Protocol(format!("{}{path} is not a URL: {error}", self.service)))?;
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(ACCEPT, "application/json")
            .header(USER_AGENT, self.agent.clone())
            .header(HeaderName::from_static(API_KEY_HEADER), self.api_key.clone());
        let payload = match body {
            Some(bytes) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Full::new(Bytes::from(bytes))
            }
            None => Full::new(Bytes::new()),
        };
        let request = request
            .body(payload)
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        let response = answered.map_err(|error| network_error(&error, stage))?;
        let status = response.status();
        let collected = collected(response, limit, stage).await?;
        if status.is_success() {
            return Ok(collected);
        }
        Err(refused(status, &collected))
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

/// The API key the connection form carries in the password field, since
/// Typesense has no username. An empty or unsendable key is refused here
/// rather than after a round trip that the server would answer 401.
fn api_key(credentials: &Credentials) -> Result<HeaderValue, DriverError> {
    let Credentials::Password { password, .. } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let key = password.expose_secret();
    if key.is_empty() {
        return Err(DriverError::auth(None));
    }
    HeaderValue::from_str(key).map_err(|_| DriverError::auth(None))
}

/// A collection name in a path. Typesense names allow no slash, so this
/// only guards a name that would otherwise break the path.
fn escape(name: &str) -> String {
    name.replace('/', "%2F")
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;

    fn password(key: &str) -> Credentials {
        Credentials::Password {
            username: String::new(),
            password: SecretString::from(key.to_owned()),
        }
    }

    #[test]
    fn the_key_rides_the_password_field() {
        let header = api_key(&password("xyz")).expect("a key");
        assert_eq!(header.to_str().ok(), Some("xyz"));
    }

    #[test]
    fn an_empty_key_is_refused_before_any_request() {
        assert!(matches!(api_key(&password("")), Err(DriverError::Auth { .. })));
    }
}
