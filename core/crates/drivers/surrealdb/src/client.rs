use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use serde_json::Value as Json;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::{call_error, refused};
use crate::rpc::{Envelope, QueryBody, StatementResult};
use crate::scope::Scope;

/// SurrealDB holds one RPC reply in memory, so its size is bounded here.
/// A whole result set stays under this; a larger export is cut by the
/// run's own limits before it is asked for.
const REPLY_LIMIT: usize = 64 << 20;

/// Enough for any refusal, from a proxy's error page too.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// The HTTP RPC link to one server. Each request dials a stream through
/// the transport, so an SSH forward carries it like any other.
pub(crate) struct SurrealClient {
    http: HttpClient,
    rpc: Uri,
    authorization: Option<HeaderValue>,
    agent: HeaderValue,
    next_id: AtomicU64,
}

impl SurrealClient {
    pub(crate) fn new(
        target: &NetworkTarget,
        route: &HttpRoute,
        liveness: &LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<(Self, CertificateRequests), DriverError> {
        let connector = TransportConnector::new(target.transport.clone(), liveness.connect_timeout);
        let mut tls = build_client_config(&target.tls)?;
        let certificate_requests = tls.as_mut().map(CertificateRequests::watch).unwrap_or_default();
        let builder = HyperClient::builder(TokioExecutor::new());
        let http = match tls {
            None => HttpClient::Plain(builder.build(connector)),
            Some(config) => HttpClient::Secured(builder.build(secured(connector, config, target.tls_server_name())?)),
        };
        let service = route.service_url();
        let rpc = format!("{service}/rpc")
            .parse::<Uri>()
            .map_err(|error| DriverError::Protocol(format!("{service}/rpc is not a URL: {error}")))?;
        let agent = format!("{APPLICATION_NAME}/{}", environment.client_version);
        let client = Self {
            http,
            rpc,
            authorization: authorization(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
            next_id: AtomicU64::new(1),
        };
        Ok((client, certificate_requests))
    }

    /// Run one `query` RPC in `scope` and return its statement results.
    pub(crate) async fn query(
        &self,
        stage: RequestStage,
        scope: &Scope,
        statement: &str,
        variables: Json,
    ) -> Result<Vec<StatementResult>, DriverError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let result = self
            .call(stage, scope, QueryBody::new(id, statement, variables))
            .await?;
        Ok(crate::rpc::statement_results(result))
    }

    /// The `version` RPC, the first authenticated request of a connect,
    /// where a refused password or a failed handshake surfaces.
    pub(crate) async fn version(&self, stage: RequestStage, scope: &Scope) -> Result<String, DriverError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let result = self.call(stage, scope, QueryBody::method(id, "version")).await?;
        match result {
            serde_json::Value::String(text) => Ok(text),
            other => Ok(other.as_str().unwrap_or_default().to_owned()),
        }
    }

    /// One RPC round trip. The scope headers go on every request so a
    /// query tab that moved namespace or database is honoured.
    async fn call(
        &self,
        stage: RequestStage,
        scope: &Scope,
        body: QueryBody,
    ) -> Result<serde_json::Value, DriverError> {
        let body = serde_json::to_vec(&body)
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(self.rpc.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .header(USER_AGENT, self.agent.clone());
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
        }
        for (name, value) in scope.headers() {
            request = request.header(name, value);
        }
        let request = request
            .body(Full::new(Bytes::from(body)))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        let response = answered.map_err(|error| network_error(&error, stage))?;
        let status = response.status();
        if status != StatusCode::OK {
            return Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?));
        }
        let read = collected(response, REPLY_LIMIT, stage).await?;
        let envelope: Envelope = serde_json::from_slice(&read)
            .map_err(|error| DriverError::Protocol(format!("the reply could not be read: {error}")))?;
        if let Some(error) = envelope.error {
            return Err(call_error(error));
        }
        Ok(envelope.result.unwrap_or(serde_json::Value::Null))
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

/// A username and password sign in with Basic, a password alone with a
/// bearer token. A namespace- or database-level login also needs the
/// `surreal-auth-ns`/`surreal-auth-db` headers, which the connection form
/// does not carry yet (see `docs/drivers/surrealdb.md`).
fn authorization(credentials: &Credentials) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    let header = match (username.trim(), secret.trim()) {
        ("", "") => return Ok(None),
        ("", token) => format!("Bearer {token}"),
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
    fn a_user_and_password_sign_in_with_basic_and_a_token_alone_with_bearer() {
        assert_eq!(header("", ""), None);
        assert_eq!(header("", " ey.J.x\n").unwrap(), "Bearer ey.J.x");
        assert_eq!(header("root", "root").unwrap(), "Basic cm9vdDpyb290");
        assert!(header("", "ey.J.x").unwrap().is_sensitive());
    }
}
