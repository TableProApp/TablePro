use std::collections::{HashMap, HashSet};

use aws_lc_rs::digest;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::DecodingKey;
use serde::Deserialize;

// (kid, RFC 8037 `x`) as tablepro-cloud's operations.md, Production entitlement key, publishes them.
// Rotation order is in api.md, Entitlement token.
const RELEASE_KEYS: &[(&str, &str)] = &[
    (
        "wLT5qcqj3sxp-0NB_21spMxboiyTAW1BwmsXhhgA-XA",
        "0ozC4TYUqinr-4JfyglENxCUuxFf-90uni0M0sCMR9g",
    ),
    // The next key, in AWS KMS. It signs nothing until most devices carry it (operations.md, TablePro's key move).
    (
        "0yrmf39RwtTR9HU4gTiEcxcH-aFy18sSrj92_mwL7vI",
        "CmDa2hpmaEf07xvjuMwFkk8I8Sprr-Q4LNK_W3rbppY",
    ),
];
// kids no build trusts any more, such as a leaked key's, shipped with updates (api.md, Entitlement token).
const REVOKED_KIDS: &[&str] = &[];

#[derive(Clone)]
pub struct EntitlementKeys {
    keys: HashMap<String, DecodingKey>,
    revoked: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{x:?} is not an Ed25519 public key in base64url")]
pub struct KeyError {
    x: String,
}

impl EntitlementKeys {
    pub fn release() -> Self {
        let keys = RELEASE_KEYS.iter().filter_map(|(_, x)| keyed(x).ok()).collect();
        Self::with_release_revocations(keys)
    }

    // A development build's or a test's keys, with the release build's revocations.
    pub fn from_public_keys<'a>(xs: impl IntoIterator<Item = &'a str>) -> Result<Self, KeyError> {
        let keys = xs.into_iter().map(keyed).collect::<Result<_, _>>()?;
        Ok(Self::with_release_revocations(keys))
    }

    fn with_release_revocations(keys: HashMap<String, DecodingKey>) -> Self {
        Self {
            keys,
            revoked: REVOKED_KIDS.iter().map(|kid| (*kid).to_owned()).collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn revoking(mut self, kid: &str) -> Self {
        self.revoked.insert(kid.to_owned());
        self
    }

    pub(crate) fn is_revoked(&self, kid: &str) -> bool {
        self.revoked.contains(kid)
    }

    // A company server's JWKS (RFC 7517), trusted only once its license verified. Each Ed25519 key is kept by its
    // RFC 7638 thumbprint; one whose `kid` is not that, or that is not a signing key, is left out.
    pub(crate) fn from_jwks(document: &[u8]) -> Result<Self, KeyError> {
        let set: Jwks = serde_json::from_slice(document).map_err(|_| KeyError {
            x: "the JWKS".to_owned(),
        })?;
        let keys: HashMap<_, _> = set
            .keys
            .into_iter()
            .filter(|key| key.kty == "OKP" && key.crv.as_deref() == Some("Ed25519"))
            .filter(|key| key.use_.as_deref().is_none_or(|use_| use_ == "sig"))
            .filter(|key| key.alg.as_deref().is_none_or(|alg| alg == "EdDSA"))
            .filter_map(|key| {
                let x = key.x?;
                let (kid, decoding) = keyed(&x).ok()?;
                match key.kid.as_deref().is_none_or(|named| named == kid) {
                    true => Some((kid, decoding)),
                    false => {
                        tracing::warn!(
                            code = crate::account_error::ENTITLEMENT,
                            named = ?key.kid,
                            "a JWKS key's kid is not its thumbprint, so it is left out"
                        );
                        None
                    }
                }
            })
            .collect();
        match keys.is_empty() {
            true => Err(KeyError {
                x: "the JWKS holds no Ed25519 signing key".to_owned(),
            }),
            false => Ok(Self::with_release_revocations(keys)),
        }
    }

    pub(crate) fn get(&self, kid: &str) -> Option<&DecodingKey> {
        self.keys.get(kid)
    }

    pub fn kids(&self) -> impl Iterator<Item = &str> {
        self.keys.keys().map(String::as_str)
    }
}

impl std::fmt::Debug for EntitlementKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.keys.keys()).finish()
    }
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    crv: Option<String>,
    x: Option<String>,
    kid: Option<String>,
    #[serde(rename = "use")]
    use_: Option<String>,
    alg: Option<String>,
}

pub(crate) fn keyed(x: &str) -> Result<(String, DecodingKey), KeyError> {
    let error = || KeyError { x: x.to_owned() };
    let raw = URL_SAFE_NO_PAD.decode(x).map_err(|_| error())?;
    if raw.len() != 32 {
        return Err(error());
    }
    let key = DecodingKey::from_ed_components(x).map_err(|_| error())?;
    Ok((thumbprint(x), key))
}

// RFC 7638. A base64url `x` needs no JSON escaping.
pub(crate) fn thumbprint(x: &str) -> String {
    let members = format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#);
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, members.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_8037_X: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";

    #[test]
    fn the_kid_is_the_rfc_7638_thumbprint() {
        let keys = EntitlementKeys::from_public_keys([RFC_8037_X]).expect("the RFC 8037 key");

        assert_eq!(
            keys.kids().collect::<Vec<_>>(),
            ["kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k"]
        );
    }

    #[test]
    fn what_is_not_a_32_byte_key_is_refused() {
        for x in ["", "not base64!", "AAAA", &format!("{RFC_8037_X}AA")] {
            assert!(EntitlementKeys::from_public_keys([x]).is_err(), "{x:?}");
        }
    }

    #[test]
    fn a_jwks_keeps_its_ed25519_signing_keys_by_their_thumbprints() {
        let document = format!(
            r#"{{"keys":[
            {{"kty":"OKP","crv":"Ed25519","x":"{RFC_8037_X}","kid":"kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k","use":"sig","alg":"EdDSA"}},
            {{"kty":"EC","crv":"P-256","x":"f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU","y":"x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0"}},
            {{"kty":"OKP","crv":"Ed25519","x":"{RFC_8037_X}","kid":"not-its-thumbprint"}},
            {{"kty":"OKP","crv":"Ed25519","x":"{RFC_8037_X}","use":"enc"}}]}}"#
        );

        let keys = EntitlementKeys::from_jwks(document.as_bytes()).expect("a key");

        assert_eq!(
            keys.kids().collect::<Vec<_>>(),
            ["kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k"]
        );
        for empty in [
            r#"{"keys":[]}"#,
            "not json",
            r#"{"keys":[{"kty":"OKP","crv":"Ed25519","x":"AAAA"}]}"#,
        ] {
            assert!(EntitlementKeys::from_jwks(empty.as_bytes()).is_err(), "{empty}");
        }
    }

    #[test]
    fn each_release_kid_is_the_rfc_7638_thumbprint_of_its_key() {
        let keys = EntitlementKeys::release();
        let mut kids: Vec<&str> = keys.kids().collect();
        let mut published: Vec<&str> = RELEASE_KEYS.iter().map(|(kid, _)| *kid).collect();

        assert!(
            !published.is_empty(),
            "a release build would verify no production entitlement"
        );
        for (kid, x) in RELEASE_KEYS {
            assert_eq!(thumbprint(x), *kid, "{x}");
        }
        kids.sort_unstable();
        published.sort_unstable();
        assert_eq!(kids, published);
    }
}
