use secrecy::{ExposeSecret, SecretString};

use crate::auth_mode::AuthMode;
use crate::config_error::ConfigError;
use crate::tls_mode::TlsMode;

/// What a network connection logs in with.
///
/// The password is a `SecretString`, so a `Debug` print of a connect
/// request never shows it.
#[derive(Debug, Clone)]
pub enum Credentials {
    Password {
        username: String,
        password: SecretString,
    },
    /// The operating system's own login, so nothing is sent from here.
    Integrated,
    // A Microsoft Entra ID access token as typed; access_token() gives the one to send.
    AccessToken(SecretString),
}

impl Credentials {
    pub fn mode(&self) -> AuthMode {
        match self {
            Self::Password { .. } => AuthMode::Password,
            Self::Integrated => AuthMode::Kerberos,
            Self::AccessToken(_) => AuthMode::EntraToken,
        }
    }

    // What is stored as the connection's password, None where nothing is.
    pub fn secret(&self) -> Option<&SecretString> {
        match self {
            Self::Password { password, .. } => Some(password),
            Self::AccessToken(token) => Some(token),
            Self::Integrated => None,
        }
    }

    pub fn secret_mut(&mut self) -> Option<&mut SecretString> {
        match self {
            Self::Password { password, .. } => Some(password),
            Self::AccessToken(token) => Some(token),
            Self::Integrated => None,
        }
    }

    pub fn check(&self, tls: TlsMode) -> Result<(), ConfigError> {
        match self {
            Self::AccessToken(token) => access_token(token, tls).map(|_| ()),
            Self::Password { .. } | Self::Integrated => Ok(()),
        }
    }
}

// The token to send under `tls`. Whoever reads a token off the wire can sign in with it, so it needs encryption.
pub fn access_token(typed: &SecretString, tls: TlsMode) -> Result<SecretString, ConfigError> {
    // Prefer falls back to the clear.
    if matches!(tls, TlsMode::Disable | TlsMode::Prefer) {
        return Err(ConfigError::AccessTokenNeedsTls);
    }
    let token = typed.expose_secret().trim();
    if token.is_empty() {
        return Err(ConfigError::AccessTokenMissing);
    }
    if !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(ConfigError::AccessTokenInvalid);
    }
    Ok(SecretString::from(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrated_credentials_log_in_with_kerberos() {
        let password = Credentials::Password {
            username: "deploy".to_owned(),
            password: SecretString::from("hunter2"),
        };

        assert_eq!(password.mode(), AuthMode::Password);
        assert_eq!(Credentials::Integrated.mode(), AuthMode::Kerberos);
    }

    #[test]
    fn a_debug_print_never_shows_the_password() {
        let credentials = Credentials::Password {
            username: "deploy".to_owned(),
            password: SecretString::from("hunter2"),
        };

        let printed = format!("{credentials:?}");

        assert!(printed.contains("deploy"));
        assert!(!printed.contains("hunter2"), "the password leaked: {printed}");
    }

    #[test]
    fn a_debug_print_never_shows_the_access_token() {
        let printed = format!("{:?}", Credentials::AccessToken(SecretString::from("eyJ0.a.b")));

        assert!(!printed.contains("eyJ0"), "the token leaked: {printed}");
    }

    #[test]
    fn an_access_token_is_sent_without_the_blanks_around_it() {
        let pasted = SecretString::from(" eyJ0.eyJh.c2ln\r\n");

        let sent = access_token(&pasted, TlsMode::VerifyFull).unwrap();

        assert_eq!(sent.expose_secret(), "eyJ0.eyJh.c2ln");
    }

    #[test]
    fn text_that_is_no_access_token_is_refused() {
        let refused = |typed: &str| access_token(&SecretString::from(typed), TlsMode::VerifyFull).unwrap_err();

        assert_eq!(refused(""), ConfigError::AccessTokenMissing);
        assert_eq!(refused(" \n"), ConfigError::AccessTokenMissing);
        assert_eq!(refused("eyJ0 eyJh"), ConfigError::AccessTokenInvalid);
        assert_eq!(refused("eyJ0\neyJh"), ConfigError::AccessTokenInvalid);
        assert_eq!(refused("eyJ0\u{0}"), ConfigError::AccessTokenInvalid);
        assert_eq!(refused("eyJ\u{f6}"), ConfigError::AccessTokenInvalid);
    }

    #[test]
    fn an_access_token_is_never_sent_in_the_clear() {
        let login = Credentials::AccessToken(SecretString::from("eyJ0.eyJh.c2ln"));

        for tls in [TlsMode::Disable, TlsMode::Prefer] {
            assert_eq!(login.check(tls), Err(ConfigError::AccessTokenNeedsTls), "{tls:?}");
        }
        for tls in [TlsMode::Require, TlsMode::VerifyFull, TlsMode::Strict] {
            assert_eq!(login.check(tls), Ok(()), "{tls:?}");
        }
        assert_eq!(Credentials::Integrated.check(TlsMode::Disable), Ok(()));
    }
}
