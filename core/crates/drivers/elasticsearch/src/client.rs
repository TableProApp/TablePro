use std::time::Duration;

use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use serde::de::DeserializeOwned;
use tablepro_core::{APPLICATION_NAME, ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::auth::authorization;
use crate::errors::refused;

/// A connection a proxy between may have let go while it sat idle.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// A metadata answer the driver reads whole. A document page comes through
/// `_search` with a bounded `size`, so this caps `_cat`, `_mapping` and
/// `_count`, not a scan.
const ANSWER_LIMIT: usize = 32 << 20;

/// Enough for any refusal, a proxy's error page included.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// What one answer carries: the status the editor shows and the body the
/// driver reads.
pub(crate) struct RawResponse {
    pub(crate) status: StatusCode,
    pub(crate) body: Bytes,
}

/// The HTTP link to one cluster. Every request runs on whichever pooled
/// connection is free, over the target's transport, with TLS checked
/// against the service name rather than the socket.
pub(crate) struct ElasticsearchClient {
    http: HttpClient,
    service: String,
    authorization: Option<HeaderValue>,
    agent: HeaderValue,
}

impl ElasticsearchClient {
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
            authorization: authorization(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// A request whose body is parsed from a 2xx answer. A non-2xx answer
    /// is the server's refusal.
    pub(crate) async fn json<T: DeserializeOwned>(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<T, DriverError> {
        let bytes = self.checked(stage, method, path, body).await?;
        serde_json::from_slice(&bytes)
            .map_err(|error| DriverError::Protocol(format!("the cluster's answer could not be read: {error}")))
    }

    /// A request whose answer the caller reads whatever its status, so the
    /// editor can show a refusal's own body.
    pub(crate) async fn raw(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<RawResponse, DriverError> {
        let response = self.send(stage, method, path, body).await?;
        let status = response.status();
        let limit = if status.is_success() {
            ANSWER_LIMIT
        } else {
            REFUSAL_LIMIT
        };
        Ok(RawResponse {
            status,
            body: collected(response, limit, stage).await?,
        })
    }

    async fn checked(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<Bytes, DriverError> {
        let response = self.send(stage, method, path, body).await?;
        let status = response.status();
        if status.is_success() {
            return collected(response, ANSWER_LIMIT, stage).await;
        }
        Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?))
    }

    async fn send(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<Response<Incoming>, DriverError> {
        let uri = format!("{}{path}", self.service);
        let has_body = body.is_some();
        let mut request = Request::builder()
            .method(method)
            .uri(&uri)
            .header(ACCEPT, "application/json")
            .header(USER_AGENT, self.agent.clone());
        if has_body {
            request = request.header(CONTENT_TYPE, "application/json");
        }
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
        }
        let request = request
            .body(Full::new(body.unwrap_or_default()))
            .map_err(|error| DriverError::Protocol(format!("a request to {uri} could not be built: {error}")))?;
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
            "the cluster's answer is longer than {limit} bytes"
        ))),
        Err(error) => Err(network_error(error.as_ref(), stage)),
    }
}
