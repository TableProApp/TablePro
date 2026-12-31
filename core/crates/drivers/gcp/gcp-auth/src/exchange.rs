use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::header::{CONTENT_TYPE, USER_AGENT};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use secrecy::SecretString;
use serde::Deserialize;
use tablepro_core::TlsConfig;
use tablepro_net::tls::build_client_config;

use crate::credentials::ServiceAccountKey;
use crate::errors::AuthError;
use crate::jwt::signed_assertion;
use crate::token::AccessToken;

const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
const ANSWER_LIMIT: usize = 64 << 10;

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// The HTTPS client to Google's token endpoint. The endpoint is Google's
/// own fixed host, reached directly on the platform's trust store with
/// rustls on aws-lc-rs.
pub(crate) struct TokenClient {
    http: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    agent: String,
}

impl TokenClient {
    pub(crate) fn new(agent: impl Into<String>) -> Result<Self, AuthError> {
        // The token endpoint is HTTPS with the system trust, built on
        // aws-lc-rs through the shared TLS path.
        let config = build_client_config(&TlsConfig::verify_full())
            .map_err(|error| AuthError::Transport(error.to_string()))?
            .ok_or_else(|| AuthError::Transport("VerifyFull built no TLS config".to_owned()))?;
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config((*config).clone())
            .https_only()
            .enable_http1()
            .build();
        Ok(Self {
            http: Client::builder(TokioExecutor::new()).build(https),
            agent: agent.into(),
        })
    }

    /// Sign an assertion for `scope` and exchange it for an access token.
    pub(crate) async fn fetch(&self, key: &ServiceAccountKey, scope: &str) -> Result<AccessToken, AuthError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| AuthError::Signing(error.to_string()))?
            .as_secs();
        let assertion = signed_assertion(key, scope, now)?;
        let form = format!("grant_type={}&assertion={}", encode(GRANT_TYPE), encode(&assertion));
        let request = Request::builder()
            .method(Method::POST)
            .uri(&key.token_uri)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(USER_AGENT, &self.agent)
            .body(Full::new(Bytes::from(form)))
            .map_err(|error| AuthError::Protocol(error.to_string()))?;
        let response = self
            .http
            .request(request)
            .await
            .map_err(|error| AuthError::Transport(error.to_string()))?;
        let status = response.status();
        let body = Limited::new(response.into_body(), ANSWER_LIMIT)
            .collect()
            .await
            .map_err(|error| AuthError::Transport(error.to_string()))?
            .to_bytes();
        if status != StatusCode::OK {
            return Err(AuthError::Refused {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&body).trim().to_owned(),
            });
        }
        let answer: TokenAnswer =
            serde_json::from_slice(&body).map_err(|error| AuthError::Protocol(error.to_string()))?;
        let lifetime = Duration::from_secs(answer.expires_in.unwrap_or(3600));
        Ok(AccessToken::new(SecretString::from(answer.access_token), lifetime))
    }
}

/// The two characters an `application/x-www-form-urlencoded` body must
/// not carry raw in these fields. The assertion is base64url and the
/// grant type is a fixed URN, so nothing else needs escaping.
fn encode(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('&', "%26")
        .replace('=', "%3D")
        .replace('+', "%2B")
}

/// Hide the token endpoint client from `Debug`, which could otherwise
/// print the agent and connector.
impl std::fmt::Debug for TokenClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenClient").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding_escapes_the_separators() {
        assert_eq!(encode("a+b=c&d%e"), "a%2Bb%3Dc%26d%25e");
    }
}
