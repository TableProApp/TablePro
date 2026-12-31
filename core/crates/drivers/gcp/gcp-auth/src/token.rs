use std::time::{Duration, Instant};

use secrecy::SecretString;

/// A clock-skew margin: a token within this of expiry is treated as
/// spent, so a request never leaves with one about to be refused.
const EXPIRY_SKEW: Duration = Duration::from_secs(60);

/// An OAuth2 access token and when it stops being usable.
#[derive(Clone)]
pub struct AccessToken {
    value: SecretString,
    expires_at: Instant,
}

impl AccessToken {
    pub(crate) fn new(value: SecretString, lifetime: Duration) -> Self {
        Self {
            value,
            expires_at: Instant::now() + lifetime,
        }
    }

    pub fn secret(&self) -> &SecretString {
        &self.value
    }

    /// The `Authorization` header value, `Bearer <token>`.
    pub fn bearer(&self) -> String {
        use secrecy::ExposeSecret;
        format!("Bearer {}", self.value.expose_secret())
    }

    pub fn is_fresh(&self) -> bool {
        Instant::now() + EXPIRY_SKEW < self.expires_at
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessToken")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_near_expiry_is_not_fresh() {
        let token = AccessToken::new(SecretString::from("t"), Duration::from_secs(30));
        assert!(!token.is_fresh(), "within the skew margin");
    }

    #[test]
    fn a_fresh_token_bears_its_value_and_hides_it_from_debug() {
        let token = AccessToken::new(SecretString::from("abc"), Duration::from_secs(3600));
        assert!(token.is_fresh());
        assert_eq!(token.bearer(), "Bearer abc");
        assert!(!format!("{token:?}").contains("abc"));
    }
}
