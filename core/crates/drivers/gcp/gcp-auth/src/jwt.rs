use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::ExposeSecret;
use serde::Serialize;

use crate::credentials::{ServiceAccountKey, private_key};
use crate::errors::AuthError;

/// One hour, the longest Google signs a self-made assertion for.
const ASSERTION_LIFETIME: u64 = 3600;

#[derive(Serialize)]
struct Header {
    alg: &'static str,
    typ: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    kid: Option<String>,
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: u64,
    exp: u64,
}

/// A signed JWT bearer assertion for `scope`, which the token endpoint
/// exchanges for an access token. `now` is seconds since the Unix epoch.
pub(crate) fn signed_assertion(key: &ServiceAccountKey, scope: &str, now: u64) -> Result<String, AuthError> {
    let header = Header {
        alg: "RS256",
        typ: "JWT",
        kid: key.private_key_id.clone(),
    };
    let claims = Claims {
        iss: &key.client_email,
        scope,
        aud: &key.token_uri,
        iat: now,
        exp: now + ASSERTION_LIFETIME,
    };
    let signing_input = format!("{}.{}", encode(&header)?, encode(&claims)?);
    let signature = sign(key, signing_input.as_bytes())?;
    Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature)))
}

fn encode(value: &impl Serialize) -> Result<String, AuthError> {
    let json = serde_json::to_vec(value).map_err(|error| AuthError::Signing(error.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(json))
}

fn sign(key: &ServiceAccountKey, message: &[u8]) -> Result<Vec<u8>, AuthError> {
    let der = pkcs8_der(private_key(key).expose_secret())?;
    let key_pair = RsaKeyPair::from_pkcs8(&der).map_err(|error| AuthError::Signing(error.to_string()))?;
    let mut signature = vec![0u8; key_pair.public_modulus_len()];
    key_pair
        .sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), message, &mut signature)
        .map_err(|error| AuthError::Signing(error.to_string()))?;
    Ok(signature)
}

/// The DER bytes of a PEM `PRIVATE KEY` block. Google ships service-account
/// keys as PKCS#8, which is what `RsaKeyPair::from_pkcs8` reads.
fn pkcs8_der(pem: &str) -> Result<Vec<u8>, AuthError> {
    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";
    let start = pem
        .find(BEGIN)
        .ok_or_else(|| AuthError::Signing("the key is not a PKCS#8 PRIVATE KEY block".to_owned()))?;
    let after = start + BEGIN.len();
    let end = pem[after..]
        .find(END)
        .ok_or_else(|| AuthError::Signing("the key's PEM footer is missing".to_owned()))?;
    let body: String = pem[after..after + end].split_whitespace().collect();
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|error| AuthError::Signing(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pem_body_loses_its_header_footer_and_blanks() {
        let pem = "-----BEGIN PRIVATE KEY-----\nAAAA\nBBBB\n-----END PRIVATE KEY-----\n";
        // AAAABBBB is 6 bytes of base64 payload.
        assert_eq!(pkcs8_der(pem).unwrap().len(), 6);
    }

    #[test]
    fn a_pem_without_the_block_markers_is_refused() {
        assert!(matches!(pkcs8_der("not a key"), Err(AuthError::Signing(_))));
    }
}
