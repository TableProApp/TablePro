use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::HeaderValue;
use secrecy::ExposeSecret;
use tablepro_core::{ConfigError, Credentials, DriverError};

/// The Authorization header one login sends, or `None` for a cluster with
/// security off.
///
/// A username beside the secret is HTTP basic auth. The secret on its own
/// is an API key, sent as `ApiKey <base64>`: Elasticsearch takes the
/// `id:api_key` pair already base64 encoded, which is what the console and
/// the security API hand out, so it is sent as given.
pub(crate) fn authorization(credentials: &Credentials) -> Result<Option<HeaderValue>, DriverError> {
    let Credentials::Password { username, password } = credentials else {
        return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
    };
    let secret = password.expose_secret();
    let header = match (username.trim(), secret.trim()) {
        ("", "") => return Ok(None),
        ("", key) => format!("ApiKey {key}"),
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
    fn a_user_and_password_make_basic_auth() {
        assert_eq!(header("elastic", "pw").unwrap(), "Basic ZWxhc3RpYzpwdw==");
        assert!(header("elastic", "pw").unwrap().is_sensitive());
    }

    #[test]
    fn a_secret_alone_is_an_api_key_and_both_empty_is_no_header() {
        assert_eq!(header("", " VuaE9r \n").unwrap(), "ApiKey VuaE9r");
        assert_eq!(header("", ""), None);
    }
}
