//! Google Cloud authentication shared by the four GCP engine drivers.
//!
//! It finds Application Default Credentials or reads a service-account
//! JSON file, signs a JWT bearer assertion with aws-lc-rs, and exchanges
//! it for an OAuth2 access token over rustls on aws-lc-rs. Tokens are
//! cached per scope and refreshed before they expire.
//!
//! First pass: only service-account keys are handled. Authorized-user
//! credentials and the GCE metadata server are gaps the engine crates
//! surface as an auth error.

mod credentials;
mod errors;
mod exchange;
mod jwt;
mod token;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tokio::sync::Mutex;

pub use credentials::{CredentialSource, ServiceAccountKey, discover, from_file, parse};
pub use errors::AuthError;
pub use token::AccessToken;

use exchange::TokenClient;

/// Scopes the engine drivers ask for.
pub mod scopes {
    pub const CLOUD_PLATFORM: &str = "https://www.googleapis.com/auth/cloud-platform";
    pub const BIGQUERY: &str = "https://www.googleapis.com/auth/bigquery";
    pub const BIGTABLE_DATA: &str = "https://www.googleapis.com/auth/bigtable.data";
    pub const SPANNER_DATA: &str = "https://www.googleapis.com/auth/spanner.data";
    pub const DATASTORE: &str = "https://www.googleapis.com/auth/datastore";
}

/// A source of access tokens for one set of credentials, shared by a
/// connection's calls. Tokens are cached per scope string.
#[derive(Debug)]
pub struct TokenProvider {
    source: CredentialSource,
    client: TokenClient,
    cache: Mutex<HashMap<String, AccessToken>>,
}

impl TokenProvider {
    /// Build a provider from a resolved credential source. `agent` is the
    /// `User-Agent` the token requests carry.
    pub fn new(source: CredentialSource, agent: impl Into<String>) -> Result<Arc<Self>, AuthError> {
        Ok(Arc::new(Self {
            source,
            client: TokenClient::new(agent)?,
            cache: Mutex::new(HashMap::new()),
        }))
    }

    /// From a service-account JSON file at `path`.
    pub fn from_file(path: &Path, agent: impl Into<String>) -> Result<Arc<Self>, AuthError> {
        Self::new(from_file(path)?, agent)
    }

    /// From Application Default Credentials.
    pub fn from_adc(agent: impl Into<String>) -> Result<Arc<Self>, AuthError> {
        Self::new(discover()?, agent)
    }

    pub fn project_id(&self) -> Option<&str> {
        self.source.project_id()
    }

    /// A fresh access token for `scope`, minting a new one only when the
    /// cached one is spent.
    pub async fn token(&self, scope: &str) -> Result<AccessToken, AuthError> {
        if let Some(token) = self.cache.lock().await.get(scope) {
            if token.is_fresh() {
                return Ok(token.clone());
            }
        }
        let token = match &self.source {
            CredentialSource::ServiceAccount(key) => self.client.fetch(key, scope).await?,
        };
        self.cache.lock().await.insert(scope.to_owned(), token.clone());
        Ok(token)
    }

    /// The bearer header value for `scope`, for a request builder.
    pub async fn bearer(&self, scope: &str) -> Result<SecretString, AuthError> {
        Ok(SecretString::from(self.token(scope).await?.bearer()))
    }
}
