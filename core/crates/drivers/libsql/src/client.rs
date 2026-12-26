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
use serde::Serialize;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::cursor_reader::CursorReader;
use crate::errors::refused;
use crate::hrana::{Batch, CursorBody, PipelineAnswer, PipelineBody, StreamRequest};

/// A connection kept longer may be one a proxy between has let go, and a
/// request on it would wait for an answer that never comes.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// The server holds a pipeline's answer to 10 MB itself. Rows come
/// through a cursor, which has no such bound and is read as it arrives.
const PIPELINE_LIMIT: usize = 32 << 20;

/// Enough for any refusal, from a proxy's error page too.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

/// The requests of one login to one server.
///
/// A stream's answer may name a `base_url` its next requests are to go
/// to. It is not followed: the target names the only host this login's
/// token is for, and an SSH forward reaches no other.
pub(crate) struct HranaClient {
    http: HttpClient,
    pipeline: Uri,
    cursor: Uri,
    authorization: Option<HeaderValue>,
    agent: HeaderValue,
}

impl HranaClient {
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
            pipeline: uri("/v3/pipeline")?,
            cursor: uri("/v3/cursor")?,
            authorization: authorization(&target.credentials)?,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// Requests that run in order on one stream, answered together.
    pub(crate) async fn pipeline(
        &self,
        stage: RequestStage,
        baton: Option<&str>,
        requests: &[StreamRequest],
    ) -> Result<PipelineAnswer, DriverError> {
        let response = self
            .send(stage, &self.pipeline, &PipelineBody { baton, requests })
            .await?;
        let body = collected(response, PIPELINE_LIMIT, stage).await?;
        serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the pipeline's answer could not be read: {error}")))
    }

    /// A batch whose rows are read as the server finds them. Dropping the
    /// reader before its end stops the batch on the server.
    pub(crate) async fn cursor(&self, baton: Option<&str>, batch: &Batch) -> Result<CursorReader, DriverError> {
        let stage = RequestStage::Statement;
        let response = self.send(stage, &self.cursor, &CursorBody { baton, batch }).await?;
        CursorReader::open(response.into_body()).await
    }

    async fn send(
        &self,
        stage: RequestStage,
        uri: &Uri,
        body: &impl Serialize,
    ) -> Result<Response<Incoming>, DriverError> {
        let body = serde_json::to_vec(body)
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, self.agent.clone());
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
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
        if status == StatusCode::OK {
            return Ok(response);
        }
        Err(refused(status, &collected(response, REFUSAL_LIMIT, stage).await?))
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

/// The token as a libSQL server and Turso take it. A user name beside it
/// is a server's own `--http-auth` login instead.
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
    fn a_password_alone_is_a_token_and_a_user_name_makes_it_a_login() {
        assert_eq!(header("", ""), None);
        assert_eq!(header("", " ey.J.x\n").unwrap(), "Bearer ey.J.x");
        assert_eq!(header("ada", "pw").unwrap(), "Basic YWRhOnB3");
        assert!(header("", "ey.J.x").unwrap().is_sensitive());
    }
}
