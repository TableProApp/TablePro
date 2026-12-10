// What tablepro-cloud's access token says about its own sign-in (its api.md, OAuth, Access token). Read without
// checking the signature: the token came straight from the token endpoint over TLS, and the API checks it.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;
use serde::de::DeserializeOwned;

// The token's `auth_method`: how its refresh token family started (core ADR 0112).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignInMethod {
    // The sign-in page in the browser.
    Interactive,
    // The legacy license key exchange, which reaches no personal or history scope, writes no key and calls no team
    // operation (core ADR 0051, Interactive sign-in).
    LicenseKey,
    // The device grant, which no TablePro app starts.
    DeviceCode,
}

impl SignInMethod {
    // None for a token that names no method, or one this build does not know.
    pub fn of_access_token(access: &SecretString) -> Option<Self> {
        #[derive(Deserialize)]
        struct Claims {
            auth_method: Option<String>,
        }
        match claims::<Claims>(access)?.auth_method.as_deref()? {
            "interactive" => Some(Self::Interactive),
            "license_key" => Some(Self::LicenseKey),
            "device_code" => Some(Self::DeviceCode),
            _ => None,
        }
    }
}

pub(crate) fn claims<T: DeserializeOwned>(access: &SecretString) -> Option<T> {
    access
        .expose_secret()
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload).ok())
        .and_then(|json| serde_json::from_slice(&json).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(payload: &str) -> SecretString {
        SecretString::from(format!("e30.{}.c2ln", URL_SAFE_NO_PAD.encode(payload)))
    }

    #[test]
    fn each_method_the_server_names_is_read_from_the_token() {
        let cases = [
            (
                r#"{"sub":"acct_1","auth_method":"interactive"}"#,
                Some(SignInMethod::Interactive),
            ),
            (
                r#"{"sub":"acct_1","auth_method":"license_key","dev":"dev_1"}"#,
                Some(SignInMethod::LicenseKey),
            ),
            (r#"{"auth_method":"device_code"}"#, Some(SignInMethod::DeviceCode)),
        ];
        for (payload, method) in cases {
            assert_eq!(SignInMethod::of_access_token(&token(payload)), method, "{payload}");
        }
    }

    #[test]
    fn a_token_that_names_no_known_method_has_none() {
        for payload in [
            r#"{"sub":"acct_1"}"#,
            r#"{"auth_method":"passkey"}"#,
            r#"{"auth_method":7}"#,
            r#"{"auth_method":null}"#,
            "not json",
        ] {
            assert_eq!(SignInMethod::of_access_token(&token(payload)), None, "{payload}");
        }
        assert_eq!(SignInMethod::of_access_token(&SecretString::from("stub-access")), None);
        assert_eq!(SignInMethod::of_access_token(&SecretString::from("a.!!!.c")), None);
    }
}
