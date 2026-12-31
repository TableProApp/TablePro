//! The credentials a Snowflake request carries.
//!
//! The password is a bearer token: an OAuth access token or a
//! programmatic access token (PAT). Keypair-JWT is not built yet; it
//! needs RSA signing and a public-key fingerprint, which the first pass
//! leaves to a follow-up.

use http::HeaderValue;
use secrecy::ExposeSecret;
use tablepro_core::{ConfigError, Credentials, DriverError};

/// The header that tells Snowflake how to read the bearer token.
pub(crate) const TOKEN_TYPE_HEADER: &str = "X-Snowflake-Authorization-Token-Type";

/// OAuth and PAT tokens are both sent as `Bearer`; the token-type header
/// says which. A PAT reads as `OAUTH` to the SQL API too, so this one
/// value covers both.
pub(crate) const TOKEN_TYPE: &str = "OAUTH";

pub(crate) struct Authorization {
    pub bearer: HeaderValue,
}

impl Authorization {
    pub(crate) fn from_credentials(credentials: &Credentials) -> Result<Self, DriverError> {
        let Credentials::Password { password, .. } = credentials else {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        };
        let token = password.expose_secret().trim();
        if token.is_empty() {
            return Err(DriverError::auth(None));
        }
        let mut bearer = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| DriverError::auth(None))?;
        bearer.set_sensitive(true);
        Ok(Self { bearer })
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;

    fn authorize(password: &str) -> Result<Authorization, DriverError> {
        Authorization::from_credentials(&Credentials::Password {
            username: String::new(),
            password: SecretString::from(password.to_owned()),
        })
    }

    #[test]
    fn a_token_becomes_a_sensitive_bearer_header() {
        let authorization = authorize("  ey.J.x\n").unwrap();
        assert_eq!(authorization.bearer, "Bearer ey.J.x");
        assert!(authorization.bearer.is_sensitive());
    }

    #[test]
    fn an_empty_token_is_a_failed_login() {
        assert!(matches!(authorize("   "), Err(DriverError::Auth { .. })));
    }
}
