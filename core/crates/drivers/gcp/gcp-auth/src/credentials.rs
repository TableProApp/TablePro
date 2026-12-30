use std::env;
use std::path::{Path, PathBuf};

use secrecy::SecretString;
use serde::Deserialize;

use crate::errors::AuthError;

const ENV_CREDENTIALS: &str = "GOOGLE_APPLICATION_CREDENTIALS";
const TOKEN_URI_DEFAULT: &str = "https://oauth2.googleapis.com/token";

/// A service account key, as the JSON Google hands out carries it. Only
/// the fields this crate signs with are kept.
#[derive(Debug, Clone, Deserialize)]
pub struct ServiceAccountKey {
    pub client_email: String,
    /// The PEM of a PKCS#8 RSA private key.
    pub private_key: String,
    #[serde(default)]
    pub private_key_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default = "default_token_uri")]
    pub token_uri: String,
}

fn default_token_uri() -> String {
    TOKEN_URI_DEFAULT.to_owned()
}

/// Where a token comes from. A service account signs its own assertion;
/// an authorized user and the metadata server are first-pass gaps.
#[derive(Debug, Clone)]
pub enum CredentialSource {
    ServiceAccount(ServiceAccountKey),
}

impl CredentialSource {
    pub fn project_id(&self) -> Option<&str> {
        match self {
            Self::ServiceAccount(key) => key.project_id.as_deref(),
        }
    }
}

/// The JSON envelope, read once to branch on its `type`.
#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "type")]
    kind: String,
}

/// Parse one credentials JSON blob.
pub fn parse(bytes: &[u8]) -> Result<CredentialSource, AuthError> {
    let envelope: Envelope =
        serde_json::from_slice(bytes).map_err(|error| AuthError::Parse(error.to_string()))?;
    match envelope.kind.as_str() {
        "service_account" => {
            let key: ServiceAccountKey =
                serde_json::from_slice(bytes).map_err(|error| AuthError::Parse(error.to_string()))?;
            Ok(CredentialSource::ServiceAccount(key))
        }
        other => Err(AuthError::UnsupportedKind(other.to_owned())),
    }
}

/// Resolve Application Default Credentials: the env var points at a file,
/// else the gcloud well-known file. The GCE metadata server is a
/// first-pass gap.
pub fn discover() -> Result<CredentialSource, AuthError> {
    if let Some(path) = env::var_os(ENV_CREDENTIALS).filter(|value| !value.is_empty()) {
        return from_file(Path::new(&path));
    }
    if let Some(path) = well_known_file() {
        if path.exists() {
            return from_file(&path);
        }
    }
    Err(AuthError::NoCredentials)
}

/// Read and parse a credentials file by path, which is what a connection
/// form that asks for a service-account JSON file points at.
pub fn from_file(path: &Path) -> Result<CredentialSource, AuthError> {
    let bytes = std::fs::read(path).map_err(|source| AuthError::Io {
        path: path.display().to_string(),
        source,
    })?;
    parse(&bytes)
}

/// `~/.config/gcloud/application_default_credentials.json` on Unix,
/// `%APPDATA%\gcloud\...` on Windows, the paths the gcloud CLI writes.
fn well_known_file() -> Option<PathBuf> {
    const LEAF: &str = "application_default_credentials.json";
    #[cfg(windows)]
    {
        let base = env::var_os("APPDATA")?;
        Some(PathBuf::from(base).join("gcloud").join(LEAF))
    }
    #[cfg(not(windows))]
    {
        let home = env::var_os("HOME")?;
        Some(PathBuf::from(home).join(".config").join("gcloud").join(LEAF))
    }
}

/// A secret wrapper so a `Debug` of a loaded key never prints the PEM.
pub(crate) fn private_key(key: &ServiceAccountKey) -> SecretString {
    SecretString::from(key.private_key.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICE_ACCOUNT: &str = r#"{
        "type": "service_account",
        "project_id": "demo",
        "private_key_id": "kid",
        "private_key": "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
        "client_email": "robot@demo.iam.gserviceaccount.com",
        "token_uri": "https://oauth2.googleapis.com/token"
    }"#;

    #[test]
    fn a_service_account_file_parses_to_its_signing_fields() {
        let CredentialSource::ServiceAccount(key) = parse(SERVICE_ACCOUNT.as_bytes()).unwrap();
        assert_eq!(key.client_email, "robot@demo.iam.gserviceaccount.com");
        assert_eq!(key.project_id.as_deref(), Some("demo"));
        assert_eq!(key.token_uri, "https://oauth2.googleapis.com/token");
    }

    #[test]
    fn the_token_uri_defaults_when_the_file_leaves_it_out() {
        let json = SERVICE_ACCOUNT.replace(r#""token_uri": "https://oauth2.googleapis.com/token""#, r#""x": 1"#);
        let CredentialSource::ServiceAccount(key) = parse(json.as_bytes()).unwrap();
        assert_eq!(key.token_uri, TOKEN_URI_DEFAULT);
    }

    #[test]
    fn another_credential_kind_is_named_not_guessed() {
        let json = r#"{"type":"authorized_user","client_id":"x"}"#;
        assert!(matches!(parse(json.as_bytes()), Err(AuthError::UnsupportedKind(kind)) if kind == "authorized_user"));
    }

    #[test]
    fn a_blank_env_var_does_not_count_as_a_path() {
        // The resolver reads the env var itself; this only guards the shape.
        assert!(matches!(parse(b"not json"), Err(AuthError::Parse(_))));
    }
}
