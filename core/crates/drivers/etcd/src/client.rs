use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

use crate::errors::refused;
use crate::wire::{AuthRequest, AuthResponse};

/// A connection a proxy between may have let go while it sat idle.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// A range that asked for keys only stays small; a value is at most etcd's
/// request size, about 1.5 MB. This holds any answer with room to spare.
const ANSWER_LIMIT: usize = 16 << 20;

/// Enough for any refusal, a proxy's error page included.
const REFUSAL_LIMIT: usize = 64 << 10;

type Body = Full<Bytes>;

enum HttpClient {
    Plain(HyperClient<TransportConnector, Body>),
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
}

struct Login {
    name: String,
    password: SecretString,
}

/// The requests of one connection to one etcd gateway. etcd's auth token
/// lives here and is refreshed when the server stops honouring it.
pub(crate) struct EtcdClient {
    http: HttpClient,
    service: String,
    agent: HeaderValue,
    login: Option<Login>,
    token: Mutex<Option<String>>,
}

impl EtcdClient {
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
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
            login: login(&target.credentials)?,
            token: Mutex::new(None),
        };
        Ok((client, certificate_requests))
    }

    pub(crate) fn has_login(&self) -> bool {
        self.login.is_some()
    }

    /// Exchange the login for a token, kept for the requests that follow.
    /// A server that has not enabled auth refuses the exchange, which is
    /// left to the request itself to meet.
    pub(crate) async fn authenticate(&self, stage: RequestStage) -> Result<(), DriverError> {
        let Some(login) = &self.login else {
            return Ok(());
        };
        let body = AuthRequest {
            name: &login.name,
            password: login.password.expose_secret(),
        };
        let response: AuthResponse = match self.post_once(stage, "auth/authenticate", &body, None).await {
            Ok(response) => response,
            // etcd answers a login against an auth-disabled server with a
            // failed precondition, which the first real request handles.
            Err(DriverError::Server(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = response.token;
        Ok(())
    }

    /// POST a request to `suffix` under the API prefix, re-authenticating
    /// once if the server has stopped honouring the token.
    pub(crate) async fn post<Req, Resp>(
        &self,
        stage: RequestStage,
        suffix: &str,
        body: &Req,
    ) -> Result<Resp, DriverError>
    where
        Req: Serialize + Sync,
        Resp: DeserializeOwned,
    {
        let token = self.token.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match self.post_once(stage, suffix, body, token.as_deref()).await {
            Err(DriverError::Auth { .. }) if self.has_login() => {
                self.authenticate(stage).await?;
                let token = self.token.lock().unwrap_or_else(PoisonError::into_inner).clone();
                self.post_once(stage, suffix, body, token.as_deref()).await
            }
            other => other,
        }
    }

    async fn post_once<Req, Resp>(
        &self,
        stage: RequestStage,
        suffix: &str,
        body: &Req,
        token: Option<&str>,
    ) -> Result<Resp, DriverError>
    where
        Req: Serialize,
        Resp: DeserializeOwned,
    {
        let (status, body) = self.send(stage, suffix, body, token).await?;
        if status != StatusCode::OK {
            return Err(refused(status, &body));
        }
        serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the gateway's answer could not be read: {error}")))
    }

    async fn send<Req: Serialize>(
        &self,
        stage: RequestStage,
        suffix: &str,
        body: &Req,
        token: Option<&str>,
    ) -> Result<(StatusCode, Bytes), DriverError> {
        let uri: Uri = format!("{}/v3/{suffix}", self.service)
            .parse()
            .map_err(|error| DriverError::Protocol(format!("a request path could not be built: {error}")))?;
        let body = serde_json::to_vec(body)
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, self.agent.clone());
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(token).unwrap_or(HeaderValue::from_static(""));
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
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
        let limit = if status == StatusCode::OK {
            ANSWER_LIMIT
        } else {
            REFUSAL_LIMIT
        };
        Ok((status, collected(response, limit, stage).await?))
    }
}

async fn collected(response: Response<Incoming>, limit: usize, stage: RequestStage) -> Result<Bytes, DriverError> {
    match Limited::new(response.into_body(), limit).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(DriverError::Protocol(format!(
            "the gateway's answer is longer than {limit} bytes"
        ))),
        Err(error) => Err(network_error(error.as_ref(), stage)),
    }
}

/// etcd signs in with a user name and a password. An empty user name is a
/// connection to a server with auth disabled, which carries no token.
fn login(credentials: &Credentials) -> Result<Option<Login>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let username = username.trim();
    if username.is_empty() {
        return Ok(None);
    }
    Ok(Some(Login {
        name: username.to_owned(),
        password: password.clone(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials(username: &str, password: &str) -> Credentials {
        Credentials::Password {
            username: username.to_owned(),
            password: SecretString::from(password.to_owned()),
        }
    }

    #[test]
    fn a_user_name_is_a_login_and_an_empty_one_is_not() {
        assert!(login(&credentials("", "")).unwrap().is_none());
        assert!(login(&credentials("  ", "pw")).unwrap().is_none());
        let signed_in = login(&credentials("root", "pw")).unwrap().unwrap();
        assert_eq!(signed_in.name, "root");
        assert_eq!(signed_in.password.expose_secret(), "pw");
        assert!(login(&Credentials::Integrated).is_err());
    }
}
