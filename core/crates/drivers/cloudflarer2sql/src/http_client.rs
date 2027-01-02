use std::time::Duration;

use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use tablepro_core::{
    APPLICATION_NAME, ConfigError, ConnectEnvironment, Credentials, DriverError, LivenessPolicy, NetworkTarget,
};
use tablepro_net::http::{HttpRoute, RequestStage, TransportConnector, network_error, path_segment, secured};
use tablepro_net::tls::{CertificateRequests, build_client_config};

/// A reused connection a proxy let go would wait for an answer that never
/// comes, so idle ones are dropped quickly.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

/// One query returns at most 10,000 rows, but a wide row has no bound, so
/// the whole reply is held to a generous cap.
const REPLY_LIMIT: usize = 64 << 20;

/// Enough for any refusal, from a proxy's error page too.
const REFUSAL_LIMIT: usize = 64 << 10;

// Cloudflare renamed the query API path from `r2-sql` to `basin-sql` when R2 SQL became Basin SQL at GA; `r2-sql` is
// undocumented now and deprecated. https://developers.cloudflare.com/r2-sql/query-data/
/// What stands before the account in every request's path.
pub(crate) const ACCOUNTS_PATH: &str = "/api/v1/accounts/";

const QUERY_PATH_SEGMENT: &str = "basin-sql";

type Body = Full<Bytes>;

enum Inner {
    Secured(HyperClient<HttpsConnector<TransportConnector>, Body>),
    Plain(HyperClient<TransportConnector, Body>),
}

/// The requests of one connection to one bucket's R2 SQL endpoint.
///
/// A redirect is never followed: the target names the only host this
/// token is for, and an SSH forward reaches no other.
pub(crate) struct HttpClient {
    inner: Inner,
    query: Uri,
    authorization: HeaderValue,
    agent: HeaderValue,
}

impl HttpClient {
    pub(crate) fn new(
        target: &NetworkTarget,
        route: &HttpRoute,
        liveness: &LivenessPolicy,
        environment: &ConnectEnvironment,
    ) -> Result<(Self, CertificateRequests), DriverError> {
        let (account, token) = account_and_token(&target.credentials)?;
        let bucket = target
            .database
            .as_deref()
            .map(str::trim)
            .filter(|bucket| !bucket.is_empty())
            .ok_or(DriverError::Config(ConfigError::DatabaseRequired))?;
        let connector = TransportConnector::new(target.transport.clone(), liveness.connect_timeout);
        let mut tls = build_client_config(&target.tls)?;
        let certificate_requests = tls.as_mut().map(CertificateRequests::watch).unwrap_or_default();
        let mut builder = HyperClient::builder(TokioExecutor::new());
        builder.pool_idle_timeout(POOL_IDLE_TIMEOUT);
        let inner = match tls {
            Some(config) => Inner::Secured(builder.build(secured(connector, config, target.tls_server_name())?)),
            None => Inner::Plain(builder.build(connector)),
        };
        let query = address(&route.service_url(), &account, bucket)?;
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| DriverError::auth(None))?;
        authorization.set_sensitive(true);
        let agent = format!("{APPLICATION_NAME}/{}", environment.client_version);
        let client = Self {
            inner,
            query,
            authorization,
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static(APPLICATION_NAME)),
        };
        Ok((client, certificate_requests))
    }

    /// Run `sql` and return the answer's status and body.
    pub(crate) async fn post(&self, stage: RequestStage, body: Vec<u8>) -> Result<(StatusCode, Bytes), DriverError> {
        let request = Request::builder()
            .method(Method::POST)
            .uri(self.query.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .header(AUTHORIZATION, self.authorization.clone())
            .header(USER_AGENT, self.agent.clone())
            .body(Full::new(Bytes::from(body)))
            .map_err(|error| DriverError::Protocol(format!("a request could not be written: {error}")))?;
        let answered = match &self.inner {
            Inner::Secured(client) => client.request(request).await,
            Inner::Plain(client) => client.request(request).await,
        };
        let response = answered.map_err(|error| network_error(&error, stage))?;
        let status = response.status();
        let limit = if status == StatusCode::OK {
            REPLY_LIMIT
        } else {
            REFUSAL_LIMIT
        };
        Ok((status, collected(response, limit, stage).await?))
    }
}

/// Where a query goes. An error names no address: a token typed as the
/// account would be in it.
fn address(service: &str, account: &str, bucket: &str) -> Result<Uri, DriverError> {
    let invalid = |what: &str| DriverError::Protocol(format!("the {what} isn't valid"));
    let account = path_segment(account).ok_or_else(|| invalid("account ID"))?;
    let bucket = path_segment(bucket).ok_or_else(|| invalid("bucket's name"))?;
    format!("{service}{ACCOUNTS_PATH}{account}/{QUERY_PATH_SEGMENT}/query/{bucket}")
        .parse()
        .map_err(|_| invalid("address of R2 SQL"))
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

/// The account id rides in the username and the token in the password,
/// since the target has no field of its own for either.
fn account_and_token(credentials: &Credentials) -> Result<(String, String), DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let account = username.trim();
    let token = password.expose_secret().trim();
    if account.is_empty() || token.is_empty() {
        return Err(DriverError::auth(None));
    }
    Ok((account.to_owned(), token.to_owned()))
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;

    #[test]
    fn the_account_and_token_come_from_the_username_and_password() {
        let credentials = Credentials::Password {
            username: " 1a2b ".to_owned(),
            password: SecretString::from(" tok-123 ".to_owned()),
        };

        assert_eq!(
            account_and_token(&credentials).expect("credentials"),
            ("1a2b".to_owned(), "tok-123".to_owned())
        );
    }

    #[test]
    fn an_account_with_any_character_stays_one_part_of_the_path() {
        let query = address("https://api.sql.cloudflarestorage.com", "Bearer abc", "logs/../x").expect("an address");

        assert_eq!(
            query.path(),
            "/api/v1/accounts/Bearer%20abc/basin-sql/query/logs%2F..%2Fx"
        );
        assert!(address("https://api.sql.cloudflarestorage.com", "..", "logs").is_err());
        assert!(address("https://api.sql.cloudflarestorage.com", "1a2b", ".").is_err());
        let error = address("https://not a host", "Bearer abc", "logs").expect_err("no address");
        for text in [error.to_string(), format!("{error:?}")] {
            assert!(!text.contains("Bearer") && !text.contains("abc"), "{text}");
        }
    }

    #[test]
    fn a_missing_account_or_token_is_an_auth_error() {
        let missing = Credentials::Password {
            username: String::new(),
            password: SecretString::from("tok".to_owned()),
        };

        assert!(matches!(account_and_token(&missing), Err(DriverError::Auth { .. })));
    }
}
