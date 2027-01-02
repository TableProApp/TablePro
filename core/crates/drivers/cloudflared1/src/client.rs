use std::time::Duration;

use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use serde::Serialize;
use serde_json::Value as Json;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::api_error;
use crate::wire::{BatchBody, Envelope, QueryBody, RawResult};

/// A connection kept longer may be one a proxy between has let go, and a
/// request on it would wait for an answer that never comes.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// D1 holds a whole result set in one answer, since the REST API has no
/// cursor. A large table's export is bounded by this and by D1's own
/// response cap (see docs/drivers/cloudflared1.md).
const RESPONSE_LIMIT: usize = 128 << 20;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// The requests of one login to one D1 database.
pub(crate) struct D1Client {
    http: HttpClient,
    query: Uri,
    databases: Uri,
    authorization: HeaderValue,
    agent: HeaderValue,
}

impl D1Client {
    pub(crate) fn new(
        target: &NetworkTarget,
        route: &HttpRoute,
        liveness: &LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<(Self, CertificateRequests), DriverError> {
        let Credentials::Password { username, password } = &target.credentials else {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        };
        let connector = TransportConnector::new(target.transport.clone(), liveness.connect_timeout);
        let mut tls = build_client_config(&target.tls)?;
        let certificate_requests = tls.as_mut().map(CertificateRequests::watch).unwrap_or_default();
        let mut builder = HyperClient::builder(TokioExecutor::new());
        builder.pool_idle_timeout(POOL_IDLE_TIMEOUT);
        let http = match tls {
            None => HttpClient::Plain(builder.build(connector)),
            Some(config) => HttpClient::Secured(builder.build(secured(connector, config, target.tls_server_name())?)),
        };
        let account = username.trim();
        let database = target.database.as_deref().unwrap_or_default().trim();
        let service = route.service_url();
        let url = |path: String| {
            format!("{service}{path}")
                .parse::<Uri>()
                .map_err(|error| DriverError::Protocol(format!("{service}{path} is not a URL: {error}")))
        };
        let query = url(format!("/client/v4/accounts/{account}/d1/database/{database}/raw"))?;
        let databases = url(format!("/client/v4/accounts/{account}/d1/database?per_page=1"))?;
        let token = password.expose_secret();
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {}", token.trim())).map_err(|_| DriverError::auth(None))?;
        authorization.set_sensitive(true);
        let agent = format!("{APPLICATION_NAME}/{}", environment.client_version);
        let client = Self {
            http,
            query,
            databases,
            authorization,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// One statement, its results decoded one set per statement in the
    /// text. A read sends one statement, so the answer holds one.
    pub(crate) async fn query(
        &self,
        stage: RequestStage,
        sql: &str,
        params: &[Json],
    ) -> Result<Vec<RawResult>, DriverError> {
        self.answer(stage, &QueryBody { sql, params }).await
    }

    /// Several statements in one request, one result for each.
    pub(crate) async fn batch(
        &self,
        stage: RequestStage,
        batch: &[QueryBody<'_>],
    ) -> Result<Vec<RawResult>, DriverError> {
        self.answer(stage, &BatchBody { batch }).await
    }

    /// Ask the API something that no database answers. D1 runs one
    /// statement at a time, so anything about the database itself waits
    /// for a statement the driver has given up on.
    pub(crate) async fn reach(&self, stage: RequestStage) -> Result<(), DriverError> {
        let response = self.send(stage, Method::GET, &self.databases, Bytes::new()).await?;
        let status = response.status();
        let bytes = collected(response, stage).await?;
        match status {
            StatusCode::OK => Ok(()),
            _ => Err(api_error(status, serde_json::from_slice(&bytes).unwrap_or_default())),
        }
    }

    async fn answer(&self, stage: RequestStage, body: &impl Serialize) -> Result<Vec<RawResult>, DriverError> {
        let body = serde_json::to_vec(body)
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let response = self.send(stage, Method::POST, &self.query, Bytes::from(body)).await?;
        let status = response.status();
        let bytes = collected(response, stage).await?;
        if status != StatusCode::OK {
            return Err(api_error(status, serde_json::from_slice(&bytes).unwrap_or_default()));
        }
        let envelope: Envelope = serde_json::from_slice(&bytes)
            .map_err(|error| DriverError::Protocol(format!("the D1 answer could not be read: {error}")))?;
        if !envelope.success || !envelope.errors.is_empty() {
            return Err(api_error(status, envelope));
        }
        Ok(envelope.results())
    }

    async fn send(
        &self,
        stage: RequestStage,
        method: Method,
        uri: &Uri,
        body: Bytes,
    ) -> Result<Response<Incoming>, DriverError> {
        let request = Request::builder()
            .method(method)
            .uri(uri.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, self.agent.clone())
            .header(AUTHORIZATION, self.authorization.clone())
            .body(Full::new(body))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let answered = match &self.http {
            HttpClient::Plain(client) => client.request(request).await,
            HttpClient::Secured(client) => client.request(request).await,
        };
        answered.map_err(|error| network_error(&error, stage))
    }
}

async fn collected(response: Response<Incoming>, stage: RequestStage) -> Result<Bytes, DriverError> {
    match Limited::new(response.into_body(), RESPONSE_LIMIT).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(DriverError::Protocol(format!(
            "the D1 answer is longer than {RESPONSE_LIMIT} bytes"
        ))),
        Err(error) => Err(network_error(error.as_ref(), stage)),
    }
}
