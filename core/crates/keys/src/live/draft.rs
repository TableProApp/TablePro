// What a device keeps of its live sessions between two runs (ADR 0164, The draft on the device), sealed under a random
// key that never leaves the device. No server and no other device ever sees one.

use std::fmt;

use zeroize::Zeroizing;

use crate::KeysError;
use crate::crypto::{self, NONCE_LEN};
use crate::encoding::{AccountId, Frame, Label, Origin, Scope, TeamId};
use crate::padding;
use crate::record_id::check_record_id;

// One for each account on a device. The device's key store has it.
#[derive(Clone)]
pub struct DraftKey(Zeroizing<[u8; 32]>);

impl DraftKey {
    pub fn random() -> Result<Self, KeysError> {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        crypto::random(&mut *bytes)?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, KeysError> {
        let mut key = Zeroizing::new([0_u8; 32]);
        if bytes.len() != key.len() {
            return Err(KeysError::encoding("a draft key of another length"));
        }
        key.copy_from_slice(bytes);
        Ok(Self(key))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for DraftKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DraftKey(redacted)")
    }
}

// The query a draft is of, and whose.
#[derive(Debug, Clone, Copy)]
pub struct DraftPlace<'a> {
    pub origin: &'a Origin,
    pub account: AccountId,
    pub vault: TeamId,
    pub kind: &'a str,
    pub record_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedDraft {
    pub nonce: [u8; NONCE_LEN],
    pub ct: Vec<u8>,
}

// `format` stands beside the sealed bytes, so a build can tell one it can't read without opening it.
pub(crate) fn draft_aad(place: &DraftPlace<'_>, format: u32) -> Result<Vec<u8>, KeysError> {
    check_record_id(place.record_id)?;
    let mut aad = Frame::new(Label::LiveDraft);
    aad.origin(place.origin)
        .id(place.account.0)
        .scope(Scope::Team(place.vault))
        .lp(place.kind.as_bytes())
        .lp(place.record_id.as_bytes())
        .u32(format);
    aad.finish()
}

pub fn seal_draft(
    key: &DraftKey,
    place: &DraftPlace<'_>,
    format: u32,
    plaintext: &[u8],
) -> Result<SealedDraft, KeysError> {
    seal_draft_with(key, place, format, plaintext, crypto::random_array()?)
}

pub(crate) fn seal_draft_with(
    key: &DraftKey,
    place: &DraftPlace<'_>,
    format: u32,
    plaintext: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<SealedDraft, KeysError> {
    let aad = draft_aad(place, format)?;
    let ct = crypto::aes_seal(key.expose(), &nonce, &aad, &padding::pad(plaintext)?)?;
    Ok(SealedDraft { nonce, ct })
}

pub fn open_draft(
    key: &DraftKey,
    place: &DraftPlace<'_>,
    format: u32,
    sealed: &SealedDraft,
) -> Result<Zeroizing<Vec<u8>>, KeysError> {
    let padded = crypto::aes_open(key.expose(), &sealed.nonce, &draft_aad(place, format)?, &sealed.ct)?;
    Ok(Zeroizing::new(padding::unpad(&padded)?.to_vec()))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn the_same_draft_never_seals_to_the_same_bytes() {
        let origin = Origin::parse("https://api.tablepro.app").unwrap();
        let place = DraftPlace {
            origin: &origin,
            account: AccountId(Uuid::from_u128(1)),
            vault: TeamId(Uuid::from_u128(2)),
            kind: "library_query",
            record_id: "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44",
        };
        let key = DraftKey::random().unwrap();
        let sealed = [(); 2].map(|()| seal_draft(&key, &place, 1, b"SELECT 1").unwrap());

        assert_ne!(sealed[0].nonce, sealed[1].nonce);
        assert_ne!(sealed[0].ct, sealed[1].ct);
        for draft in &sealed {
            assert_eq!(*open_draft(&key, &place, 1, draft).unwrap(), b"SELECT 1");
        }
    }

    #[test]
    fn a_draft_key_reads_back_whole_and_is_never_printed() {
        let key = DraftKey::random().unwrap();

        assert_eq!(DraftKey::from_bytes(key.expose()).unwrap().expose(), key.expose());
        assert_ne!(DraftKey::random().unwrap().expose(), key.expose());
        for length in [0, 31, 33] {
            assert!(DraftKey::from_bytes(&vec![7; length]).is_err(), "{length}");
        }
        assert_eq!(format!("{key:?}"), "DraftKey(redacted)");
    }
}
