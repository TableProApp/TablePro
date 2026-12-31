use std::time::Duration;

use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use serde::Serialize;
use tablepro_core::{APPLICATION_NAME, ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::auth::{Authorization, TOKEN_TYPE, TOKEN_TYPE_HEADER};
use crate::errors::refused;
use crate::rest::{ErrorResponse, StatementResponse};

/// A connection a proxy between may have let go while it sat idle.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// Snowflake holds a statement's inline answer to a few MB and sends the
/// rest as further partitions. A body past this is not one it wrote.
const RESPONSE_LIMIT: usize = 64 << 20;

/// Enough for any refusal, a proxy's error page included.
const REFUSAL_LIMIT: usize = 256 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// What a statement request came back as.
pub(crate) enum Answer {
    /// The result, whole or its first partition.
    Ready(Box<StatementResponse>),
    /// A long statement the server is still running, named by its handle.
    Running(String),
}

/// The requests of one login to one Snowflake account.
pub(crate) struct SnowflakeClient {
    http: HttpClient,
    service: String,
    authorization: Authorization,
    agent: HeaderValue,
    token_type: HeaderValue,
}

impl SnowflakeClient {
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
            authorization: Authorization::from_credentials(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
            token_type: HeaderValue::from_static(TOKEN_TYPE),
        };
        Ok((client, certificate_requests))
    }

    /// Submit a statement to run.
    pub(crate) async fn submit(&self, stage: RequestStage, request: &impl Serialize) -> Result<Answer, DriverError> {
        let response = self
            .send(stage, Method::POST, "/api/v2/statements", Some(request))
            .await?;
        self.answer(stage, response).await
    }

    /// Poll a running statement, or fetch one partition of a finished
    /// one. Partition 0 comes back with the first answer.
    pub(crate) async fn fetch(
        &self,
        stage: RequestStage,
        handle: &str,
        partition: Option<u64>,
    ) -> Result<Answer, DriverError> {
        let path = match partition {
            Some(partition) => format!("/api/v2/statements/{handle}?partition={partition}"),
            None => format!("/api/v2/statements/{handle}"),
        };
        let response = self.send(stage, Method::GET, &path, None::<&()>).await?;
        self.answer(stage, response).await
    }

    /// Ask the server to stop a running statement. A stop that the server
    /// never saw leaves the statement to its own timeout.
    pub(crate) async fn cancel(&self, handle: &str) -> Result<(), DriverError> {
        let path = format!("/api/v2/statements/{handle}/cancel");
        let response = self
            .send(RequestStage::Statement, Method::POST, &path, None::<&()>)
            .await?;
        // A cancel that is refused (the statement already ended) is not an
        // error the caller acts on.
        let _ = collected(response, REFUSAL_LIMIT, RequestStage::Statement).await;
        Ok(())
    }

    async fn answer(&self, stage: RequestStage, response: Response<Incoming>) -> Result<Answer, DriverError> {
        let status = response.status();
        if status == StatusCode::OK {
            let body = collected(response, RESPONSE_LIMIT, stage).await?;
            let parsed: StatementResponse = serde_json::from_slice(&body)
                .map_err(|error| DriverError::Protocol(format!("the statement's answer could not be read: {error}")))?;
            return Ok(Answer::Ready(Box::new(parsed)));
        }
        if status == StatusCode::ACCEPTED {
            let body = collected(response, REFUSAL_LIMIT, stage).await?;
            let parsed: ErrorResponse = serde_json::from_slice(&body)
                .map_err(|error| DriverError::Protocol(format!("the statement's answer could not be read: {error}")))?;
            return parsed.statement_handle.map(Answer::Running).ok_or_else(|| {
                DriverError::Protocol("the server ran the statement but named no handle to poll".to_owned())
            });
        }
        Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?))
    }

    async fn send(
        &self,
        stage: RequestStage,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Result<Response<Incoming>, DriverError> {
        let uri: Uri = format!("{}{path}", self.service)
            .parse()
            .map_err(|error| DriverError::Protocol(format!("{}{path} is not a URL: {error}", self.service)))?;
        let bytes = match body {
            Some(body) => serde_json::to_vec(body)
                .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?,
            None => Vec::new(),
        };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .header(USER_AGENT, self.agent.clone())
            .header(AUTHORIZATION, self.authorization.bearer.clone())
            .header(TOKEN_TYPE_HEADER, self.token_type.clone())
            .body(Full::new(Bytes::from(bytes)))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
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
