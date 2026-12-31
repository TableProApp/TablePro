use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use http::{Method, Request};
use http_body_util::{BodyExt, Full, Limited};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use secrecy::{ExposeSecret, SecretString};
use serde_json::value::RawValue;
use tablepro_core::{
    ConnectEnvironment, Credentials, DriverError, EngineStop, LivenessPolicy, NetworkTarget, StopDelivery, StopRequest,
    TimeoutPhase,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::{send_error, status_error};

/// A pooled HTTP connection is dropped a little before the server's own
/// keep-alive, so a request never lands on one the server is closing.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// The most one answer is held whole. Vectors make a page large, but a
/// bounded read never asks for more points than its limit.
const MAX_RESPONSE_BYTES: usize = 64 << 20;

/// What Qdrant answered: the HTTP status and the body, held whole.
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) body: Bytes,
}

impl Answer {
    pub(crate) fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The answer as its JSON `result`, or a server error for a non-2xx
    /// status.
    pub(crate) fn result(&self, stage: RequestStage) -> Result<serde_json::Value, DriverError> {
        if !self.ok() {
            return Err(status_error(self.status, &self.body, stage));
        }
        let value: serde_json::Value = serde_json::from_slice(&self.body)
            .map_err(|error| DriverError::Protocol(format!("Qdrant sent a body that is not JSON: {error}")))?;
        Ok(value.get("result").cloned().unwrap_or(serde_json::Value::Null))
    }

    /// The answer's `result` field as its raw JSON text, so a cell keeps
    /// the server's own digits and key order. `result()` guards a non-2xx
    /// status and a body that is not JSON, so an odd shape here reads as
    /// null rather than erroring twice.
    pub(crate) fn result_raw(&self, stage: RequestStage) -> Result<Box<RawValue>, DriverError> {
        if !self.ok() {
            return Err(status_error(self.status, &self.body, stage));
        }
        let mut fields: BTreeMap<String, Box<RawValue>> = match serde_json::from_slice(&self.body) {
            Ok(fields) => fields,
            Err(_) => return Ok(RawValue::NULL.to_owned()),
        };
        Ok(fields.remove("result").unwrap_or_else(|| RawValue::NULL.to_owned()))
    }
}

/// hyper over the target's transport, with or without TLS, and the API
/// key it sends on every request.
pub(crate) struct QdrantHttp {
    backend: Backend,
    service_url: String,
    api_key: Option<SecretString>,
}

enum Backend {
    Plain(Client<TransportConnector, Full<Bytes>>),
    Tls(Client<HttpsConnector<TransportConnector>, Full<Bytes>>),
}

impl QdrantHttp {
    /// The crate's TLS is unused: TLS is negotiated over the transport's
    /// stream against the name the target carries, through `secured`.
    pub(crate) fn new(
        target: &NetworkTarget,
        route: &HttpRoute,
        liveness: &LivenessPolicy,
        _environment: &ConnectEnvironment,
    ) -> Result<(Self, CertificateRequests), DriverError> {
        let connector = TransportConnector::new(target.transport.clone(), liveness.connect_timeout);
        let mut tls = build_client_config(&target.tls)?;
        let certificate_requests = tls.as_mut().map(CertificateRequests::watch).unwrap_or_default();
        let mut builder = Client::builder(TokioExecutor::new());
        builder.pool_idle_timeout(POOL_IDLE_TIMEOUT);
        let backend = match tls {
            None => Backend::Plain(builder.build(connector)),
            Some(config) => {
                let https = secured(connector, config, target.tls_server_name())?;
                Backend::Tls(builder.build(https))
            }
        };
        let api_key = api_key(&target.credentials)?;
        let http = Self {
            backend,
            service_url: route.service_url(),
            api_key,
        };
        Ok((http, certificate_requests))
    }

    /// Send one request and read its answer whole, stopping if the call
    /// is stopped before the server answers. The request's body is not
    /// resent, so the server runs one request at most.
    pub(crate) async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        stage: RequestStage,
        stop: &StopRequest,
    ) -> Result<Answer, DriverError> {
        let request = self.build(method, path, body)?;
        tokio::select! {
            biased;
            () = stop.requested() => Err(crate::reads::stopped(stop)),
            answered = self.round_trip(request, stage) => answered,
        }
    }

    /// Send one request within `bound`, for a connect or a probe that has
    /// no call behind it.
    pub(crate) async fn send_within(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        stage: RequestStage,
        bound: Duration,
    ) -> Result<Answer, DriverError> {
        let request = self.build(method, path, body)?;
        match tokio::time::timeout(bound, self.round_trip(request, stage)).await {
            Ok(answered) => answered,
            Err(_) => Err(DriverError::Timeout {
                phase: timeout_phase(stage),
                server_cancelled: false,
            }),
        }
    }

    fn build(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> Result<Request<Full<Bytes>>, DriverError> {
        let mut builder = Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.service_url))
            .header(http::header::CONTENT_TYPE, "application/json");
        if let Some(key) = &self.api_key {
            builder = builder.header("api-key", key.expose_secret());
        }
        builder
            .body(Full::new(Bytes::from(body.unwrap_or_default())))
            .map_err(|error| DriverError::Protocol(format!("the request could not be built: {error}")))
    }

    async fn round_trip(&self, request: Request<Full<Bytes>>, stage: RequestStage) -> Result<Answer, DriverError> {
        let response = match &self.backend {
            Backend::Plain(client) => client.request(request).await,
            Backend::Tls(client) => client.request(request).await,
        };
        let response = response.map_err(|error| send_error(&error, stage))?;
        let status = response.status().as_u16();
        let collected = Limited::new(response.into_body(), MAX_RESPONSE_BYTES).collect().await;
        let body = collected
            .map_err(|_| DriverError::Protocol(format!("Qdrant's answer ran past {} MiB", MAX_RESPONSE_BYTES >> 20)))?
            .to_bytes();
        Ok(Answer { status, body })
    }
}

/// The API key a request sends, from the connection's password. A server
/// with no API key takes none, so an empty password sends no header.
fn api_key(credentials: &Credentials) -> Result<Option<SecretString>, DriverError> {
    let Credentials::Password { password, .. } = credentials else {
        return Err(tablepro_core::ConfigError::AuthModeUnsupported.into());
    };
    let key = password.expose_secret().trim();
    Ok((!key.is_empty()).then(|| SecretString::from(key.to_owned())))
}

fn timeout_phase(stage: RequestStage) -> TimeoutPhase {
    match stage {
        RequestStage::Login { .. } => TimeoutPhase::Login,
        _ => TimeoutPhase::Statement,
    }
}

/// Qdrant's REST API has no request cancel, so a stop is carried by the
/// running request itself: `OwnedCalls` drops the work, which closes the
/// connection, and never sends an out-of-band stop.
pub(crate) struct HttpStop;

#[async_trait]
impl EngineStop for HttpStop {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::InBand
    }

    async fn stop(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn acknowledged(&self, _error: &DriverError) -> bool {
        false
    }
}

pub(crate) fn http_stop() -> Arc<HttpStop> {
    Arc::new(HttpStop)
}
