// Personal records sealed whole under PK, and the keyed ids that name them on the wire (ADR 0114).

use std::fmt;

use zeroize::Zeroizing;

use crate::KeysError;
use crate::base32;
use crate::crypto::{self, NONCE_LEN};
use crate::encoding::{AccountId, Frame, Label, Origin, Scope, Version};
use crate::envelope::{Sealed, check_sealed_len};
use crate::json::{self, JsonValue, Members, push_string};
use crate::keys::ScopeKey;
use crate::padding;
use crate::record_id::check_record_id;
use crate::trust::check_format;

const WIRE_ID_PREFIX: char = '~';
const WIRE_ID_SYMBOLS: usize = 52;

// NK: the key that names records on the wire.
#[derive(Clone)]
pub struct RecordIdKey(Zeroizing<[u8; 32]>);

impl RecordIdKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn wire_id(&self, kind: &str, local_id: &str) -> Result<String, KeysError> {
        let mac = crypto::hmac_sha256(self.expose(), &wire_id_input(kind, local_id)?);
        let mut id = String::with_capacity(1 + WIRE_ID_SYMBOLS);
        id.push(WIRE_ID_PREFIX);
        id.push_str(&base32::encode(&mac));
        Ok(id)
    }
}

impl fmt::Debug for RecordIdKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecordIdKey(redacted)")
    }
}

fn wire_id_input(kind: &str, local_id: &str) -> Result<Vec<u8>, KeysError> {
    let mut input = Frame::empty();
    input.lp(kind.as_bytes()).lp(local_id.as_bytes());
    input.finish()
}

fn record_id_info(origin: &Origin, account: AccountId) -> Result<Vec<u8>, KeysError> {
    let mut info = Frame::new(Label::RecordId);
    info.origin(origin).scope(Scope::Personal(account));
    info.finish()
}

// `pk_root` is the PK version with `start` 1 the current version descends from, so a rotation keeps every wire
// id and only a kind 3 reset changes them.
pub fn record_id_key(pk_root: &ScopeKey, origin: &Origin, account: AccountId) -> Result<RecordIdKey, KeysError> {
    crypto::hkdf32(pk_root.expose(), &record_id_info(origin, account)?).map(RecordIdKey)
}

pub fn is_wire_id(text: &str) -> bool {
    text.strip_prefix(WIRE_ID_PREFIX).is_some_and(|symbols| {
        symbols.len() == WIRE_ID_SYMBOLS && base32::decode(symbols).is_ok_and(|bytes| bytes.len() == 32)
    })
}

#[derive(Clone, Copy)]
pub enum RecordBody<'a> {
    Fields(&'a JsonValue),
    Deleted,
}

impl fmt::Debug for RecordBody<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Fields(_) => "Fields(redacted)",
            Self::Deleted => "Deleted",
        })
    }
}

pub fn record_plaintext(local_id: &str, rv: Version, body: RecordBody<'_>) -> Result<Zeroizing<String>, KeysError> {
    check_record_id(local_id)?;
    const HEAD: &str = "{\"v\":1,\"id\":";
    const RV: &str = ",\"rv\":";
    const FIELDS: &str = ",\"fields\":";
    const DELETED: &str = ",\"deleted\":true";
    let tail = match body {
        RecordBody::Fields(fields) if fields.is_object() => FIELDS.len() + fields.encoded_len(),
        RecordBody::Fields(_) => return Err(KeysError::encoding("`fields` is not an object")),
        RecordBody::Deleted => DELETED.len(),
    };
    let rv = rv.get().to_string();
    let len = HEAD.len() + json::string_len(local_id) + RV.len() + rv.len() + tail + 1;
    let mut out = Zeroizing::new(String::with_capacity(len));
    out.push_str(HEAD);
    push_string(&mut *out, local_id);
    out.push_str(RV);
    out.push_str(&rv);
    match body {
        RecordBody::Fields(fields) => {
            out.push_str(FIELDS);
            fields.write(&mut *out);
        }
        RecordBody::Deleted => out.push_str(DELETED),
    }
    out.push('}');
    Ok(out)
}

pub(crate) fn record_subkey(
    key: &ScopeKey,
    origin: &Origin,
    account: AccountId,
    kind: &str,
    wire_id: &str,
) -> Result<Zeroizing<[u8; 32]>, KeysError> {
    let mut info = Frame::new(Label::RecordKey);
    info.origin(origin)
        .scope(Scope::Personal(account))
        .lp(kind.as_bytes())
        .lp(wire_id.as_bytes());
    crypto::hkdf32(key.expose(), &info.finish()?)
}

pub fn record_aad(
    origin: &Origin,
    account: AccountId,
    kind: &str,
    wire_id: &str,
    kv: Version,
) -> Result<Vec<u8>, KeysError> {
    let mut aad = Frame::new(Label::Record);
    aad.origin(origin)
        .scope(Scope::Personal(account))
        .lp(kind.as_bytes())
        .lp(wire_id.as_bytes())
        .u32(kv.get());
    aad.finish()
}

// `key` is PK at `kv`; `plaintext` is what `record_plaintext` wrote.
pub fn seal_record(
    key: &ScopeKey,
    origin: &Origin,
    account: AccountId,
    kind: &str,
    wire_id: &str,
    kv: Version,
    plaintext: &str,
) -> Result<Sealed, KeysError> {
    seal_record_plaintext(
        key,
        origin,
        account,
        kind,
        wire_id,
        kv,
        plaintext.as_bytes(),
        crypto::random_array()?,
    )
}

#[expect(clippy::too_many_arguments, reason = "the AAD's inputs, the plaintext and the nonce")]
pub(crate) fn seal_record_plaintext(
    key: &ScopeKey,
    origin: &Origin,
    account: AccountId,
    kind: &str,
    wire_id: &str,
    kv: Version,
    plaintext: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<Sealed, KeysError> {
    let padded = padding::pad(plaintext)?;
    let subkey = record_subkey(key, origin, account, kind, wire_id)?;
    let ct = crypto::aes_seal(
        &subkey,
        &nonce,
        &record_aad(origin, account, kind, wire_id, kv)?,
        &padded,
    )?;
    Ok(Sealed { kv, nonce, ct })
}

// `key` is PK at `sealed.kv`. The subkey and the AAD stop a body moved to another record; the `id` check stops a
// body sealed for one local id served under another's wire id.
pub fn open_record(
    key: &ScopeKey,
    origin: &Origin,
    account: AccountId,
    kind: &str,
    wire_id: &str,
    ids: &RecordIdKey,
    sealed: &Sealed,
) -> Result<RecordPlaintext, KeysError> {
    check_sealed_len(&sealed.ct)?;
    let subkey = record_subkey(key, origin, account, kind, wire_id)?;
    let padded = crypto::aes_open(
        &subkey,
        &sealed.nonce,
        &record_aad(origin, account, kind, wire_id, sealed.kv)?,
        &sealed.ct,
    )?;
    let plaintext = parse_record_plaintext(padding::unpad(&padded)?)?;
    if ids.wire_id(kind, plaintext.id())? != wire_id {
        return Err(KeysError::Mismatch {
            what: "a sealed record's id does not give its wire id",
        });
    }
    Ok(plaintext)
}

// `{"v": 1, "id": <local id>, "rv": <rv>}` with `"fields": <object>` or `"deleted": true`, after the padding is
// removed. A member this reader does not know is taken, so a later writer can add one.
pub fn parse_record_plaintext(plaintext: &[u8]) -> Result<RecordPlaintext, KeysError> {
    let mut value = Zeroizing::new(json::parse(plaintext)?);
    let (rv, deleted) = {
        let mut members = Members::of(&value)?;
        check_format(&mut members)?;
        check_record_id(members.string("id")?)?;
        let rv = members.version("rv")?;
        let deleted = match (members.optional("fields"), members.optional("deleted")) {
            (Some(fields), None) if fields.is_object() => false,
            (Some(_), None) => return Err(KeysError::encoding("`fields` is not an object")),
            (None, Some(JsonValue::Bool(true))) => true,
            (None, Some(_)) => return Err(KeysError::encoding("`deleted` is not true")),
            (Some(_), Some(_)) => return Err(KeysError::encoding("both `fields` and `deleted`")),
            (None, None) => return Err(KeysError::encoding("neither `fields` nor `deleted`")),
        };
        (rv, deleted)
    };
    let id = Zeroizing::new(value.take_string("id").unwrap_or_default());
    let fields = (!deleted).then(|| Zeroizing::new(value.take_member("fields").unwrap_or(JsonValue::Null)));
    Ok(RecordPlaintext { id, rv, fields })
}

// Wiped on drop; Debug never prints the fields or the id, which can name a table.
pub struct RecordPlaintext {
    id: Zeroizing<String>,
    rv: Version,
    fields: Option<Zeroizing<JsonValue>>,
}

impl RecordPlaintext {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn rv(&self) -> Version {
        self.rv
    }

    pub fn fields(&self) -> Option<&JsonValue> {
        self.fields.as_deref()
    }

    pub fn is_deleted(&self) -> bool {
        self.fields.is_none()
    }
}

impl fmt::Debug for RecordPlaintext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordPlaintext")
            .field("rv", &self.rv)
            .field("deleted", &self.is_deleted())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{
        RecordBody, RecordIdKey, is_wire_id, open_record, parse_record_plaintext, record_id_key, record_plaintext,
        seal_record,
    };
    use crate::KeysError;
    use crate::encoding::{AccountId, Origin, Version};
    use crate::envelope::Sealed;
    use crate::json::parse;
    use crate::keys::ScopeKey;

    const CONNECTION: &str = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44";

    fn origin() -> Origin {
        Origin::parse("https://sync.example.com").unwrap()
    }

    fn account() -> AccountId {
        AccountId(Uuid::from_u128(1))
    }

    fn v(value: u32) -> Version {
        Version::new(value).unwrap()
    }

    struct Fixture {
        pk: ScopeKey,
        ids: RecordIdKey,
        wire_id: String,
    }

    fn fixture() -> Fixture {
        let root = ScopeKey::generate().unwrap();
        let ids = record_id_key(&root, &origin(), account()).unwrap();
        let wire_id = ids.wire_id("connection", CONNECTION).unwrap();
        Fixture {
            pk: ScopeKey::generate().unwrap(),
            ids,
            wire_id,
        }
    }

    fn seal(fixture: &Fixture, plaintext: &str) -> Sealed {
        seal_record(
            &fixture.pk,
            &origin(),
            account(),
            "connection",
            &fixture.wire_id,
            v(3),
            plaintext,
        )
        .unwrap()
    }

    fn open(fixture: &Fixture, sealed: &Sealed) -> Result<super::RecordPlaintext, KeysError> {
        open_record(
            &fixture.pk,
            &origin(),
            account(),
            "connection",
            &fixture.wire_id,
            &fixture.ids,
            sealed,
        )
    }

    #[test]
    fn a_live_record_and_a_deletion_round_trip() {
        let fixture = fixture();
        let fields = parse(br#"{"name":"orders","host":"db.internal","port":5432}"#).unwrap();
        let live = record_plaintext(CONNECTION, v(7), RecordBody::Fields(&fields)).unwrap();
        assert_eq!(
            &*live,
            r#"{"v":1,"id":"6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44","rv":7,"fields":{"name":"orders","host":"db.internal","port":5432}}"#
        );
        let sealed = seal(&fixture, &live);
        assert_eq!(sealed.ct.len(), 128 + 16);
        let opened = open(&fixture, &sealed).unwrap();
        assert_eq!(
            (opened.id(), opened.rv(), opened.is_deleted()),
            (CONNECTION, v(7), false)
        );
        assert!(opened.fields().unwrap().same_as(&fields));

        let deletion = record_plaintext(CONNECTION, v(Version::MAX), RecordBody::Deleted).unwrap();
        assert_eq!(
            &*deletion,
            r#"{"v":1,"id":"6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44","rv":2147483647,"deleted":true}"#
        );
        let opened = open(&fixture, &seal(&fixture, &deletion)).unwrap();
        assert_eq!(
            (opened.id(), opened.rv(), opened.is_deleted()),
            (CONNECTION, v(Version::MAX), true)
        );
        assert!(opened.fields().is_none());
    }

    #[test]
    fn each_subkey_and_aad_input_changed_does_not_open() {
        let fixture = fixture();
        let fields = parse(br#"{"name":"orders"}"#).unwrap();
        let sealed = seal(
            &fixture,
            &record_plaintext(CONNECTION, v(1), RecordBody::Fields(&fields)).unwrap(),
        );
        let other_origin = Origin::parse("https://sync.example.org").unwrap();
        let other_account = AccountId(Uuid::from_u128(2));
        let other_id = fixture
            .ids
            .wire_id("connection", "0B9E4A27-5C1D-4F38-8E62-7A0D3C9B1E55")
            .unwrap();
        let wire_id = fixture.wire_id.as_str();
        let tries: [(&Origin, AccountId, &str, &str); 4] = [
            (&other_origin, account(), "connection", wire_id),
            (&origin(), other_account, "connection", wire_id),
            (&origin(), account(), "ssh_profile", wire_id),
            (&origin(), account(), "connection", &other_id),
        ];
        for (origin, account, kind, wire_id) in tries {
            assert_eq!(
                open_record(&fixture.pk, origin, account, kind, wire_id, &fixture.ids, &sealed).unwrap_err(),
                KeysError::Open,
                "{origin} {kind} {wire_id}"
            );
        }
        let other_kv = Sealed {
            kv: v(2),
            ..sealed.clone()
        };
        assert_eq!(open(&fixture, &other_kv).unwrap_err(), KeysError::Open);
        let mut flipped = sealed.clone();
        flipped.ct[0] ^= 1;
        assert_eq!(open(&fixture, &flipped).unwrap_err(), KeysError::Open);
        let other_key = Fixture {
            pk: ScopeKey::generate().unwrap(),
            ids: fixture.ids.clone(),
            wire_id: fixture.wire_id.clone(),
        };
        assert_eq!(open(&other_key, &sealed).unwrap_err(), KeysError::Open);
    }

    #[test]
    fn a_body_moved_to_another_wire_id_does_not_open() {
        let fixture = fixture();
        let other = "0B9E4A27-5C1D-4F38-8E62-7A0D3C9B1E55";
        let fields = parse(br#"{"name":"orders"}"#).unwrap();
        let sealed = seal(
            &fixture,
            &record_plaintext(CONNECTION, v(1), RecordBody::Fields(&fields)).unwrap(),
        );
        let moved_to = fixture.ids.wire_id("connection", other).unwrap();
        assert_eq!(
            open_record(
                &fixture.pk,
                &origin(),
                account(),
                "connection",
                &moved_to,
                &fixture.ids,
                &sealed
            )
            .unwrap_err(),
            KeysError::Open
        );
    }

    #[test]
    fn a_plaintext_id_that_does_not_give_the_wire_id_is_a_mismatch() {
        let fixture = fixture();
        let fields = parse(br#"{"name":"orders"}"#).unwrap();
        let other = "0B9E4A27-5C1D-4F38-8E62-7A0D3C9B1E55";
        let sealed = seal(
            &fixture,
            &record_plaintext(other, v(1), RecordBody::Fields(&fields)).unwrap(),
        );
        assert_eq!(
            open(&fixture, &sealed).unwrap_err(),
            KeysError::Mismatch {
                what: "a sealed record's id does not give its wire id"
            }
        );
        let other_root = record_id_key(&ScopeKey::generate().unwrap(), &origin(), account()).unwrap();
        let sealed = seal(
            &fixture,
            &record_plaintext(CONNECTION, v(1), RecordBody::Fields(&fields)).unwrap(),
        );
        assert_eq!(
            open_record(
                &fixture.pk,
                &origin(),
                account(),
                "connection",
                &fixture.wire_id,
                &other_root,
                &sealed
            )
            .unwrap_err()
            .code(),
            "keys.mismatch",
            "an id key under another root names the record otherwise"
        );
    }

    #[test]
    fn a_wire_id_is_a_tilde_and_52_symbols_stable_for_its_inputs() {
        let root = ScopeKey::from_bytes([7; 32]);
        let ids = record_id_key(&root, &origin(), account()).unwrap();
        let id = ids.wire_id("connection", CONNECTION).unwrap();
        assert_eq!(id.len(), 53);
        assert!(id.starts_with('~'));
        assert!(is_wire_id(&id));
        assert_eq!(id, ids.wire_id("connection", CONNECTION).unwrap());
        assert_eq!(
            id,
            record_id_key(&root, &origin(), account())
                .unwrap()
                .wire_id("connection", CONNECTION)
                .unwrap()
        );
        let others = [
            ids.wire_id("ssh_profile", CONNECTION).unwrap(),
            ids.wire_id("connection", "0B9E4A27-5C1D-4F38-8E62-7A0D3C9B1E55")
                .unwrap(),
            record_id_key(&root, &Origin::parse("https://sync.example.org").unwrap(), account())
                .unwrap()
                .wire_id("connection", CONNECTION)
                .unwrap(),
            record_id_key(&root, &origin(), AccountId(Uuid::from_u128(2)))
                .unwrap()
                .wire_id("connection", CONNECTION)
                .unwrap(),
            record_id_key(&ScopeKey::from_bytes([8; 32]), &origin(), account())
                .unwrap()
                .wire_id("connection", CONNECTION)
                .unwrap(),
            // LP keeps the split between kind and id.
            ids.wire_id("connectio", &format!("n{CONNECTION}")).unwrap(),
        ];
        for other in &others {
            assert!(is_wire_id(other));
            assert_ne!(other, &id);
        }
        assert_eq!(format!("{ids:?}"), "RecordIdKey(redacted)");
    }

    #[test]
    fn only_a_tilde_and_52_canonical_symbols_are_a_wire_id() {
        let id = RecordIdKey::from_bytes([1; 32]).wire_id("tag", "x").unwrap();
        let symbols = &id[1..];
        assert!(is_wire_id(&id));
        assert!(!is_wire_id(symbols), "no tilde");
        assert!(!is_wire_id(&format!("~{}", &symbols[..51])), "51 symbols");
        assert!(!is_wire_id(&format!("{id}0")), "53 symbols");
        assert!(!is_wire_id(&id.to_lowercase()), "lower case");
        assert!(!is_wire_id(&format!("~{}U", &symbols[..51])), "U is not a symbol");
        // The last symbol holds one bit of the MAC and four zero bits.
        assert!(!is_wire_id(&format!("~{}1", &symbols[..51])), "non-zero final bits");
        assert!(!is_wire_id(CONNECTION));
        assert!(!is_wire_id(""));
        assert!(!is_wire_id("~"));
    }

    #[test]
    fn the_plaintext_rules() {
        let parsed = |text: &str| parse_record_plaintext(text.as_bytes());
        let refused = |text: &str| parsed(text).unwrap_err().code();
        let id = CONNECTION;
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":0,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":2147483648,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1.0,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":"1","fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(refused(r#"{"v":1,"rv":1,"fields":{}}"#), "keys.encoding");
        assert_eq!(refused(r#"{"v":1,"id":"","rv":1,"fields":{}}"#), "keys.encoding");
        assert_eq!(refused(r#"{"v":1,"id":7,"rv":1,"fields":{}}"#), "keys.encoding");
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1,"fields":{{}},"deleted":true}}"#)),
            "keys.encoding"
        );
        assert_eq!(refused(&format!(r#"{{"v":1,"id":"{id}","rv":1}}"#)), "keys.encoding");
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1,"deleted":false}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1,"deleted":1}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1,"fields":[]}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":2,"id":"{id}","rv":1,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"id":"{id}","rv":1,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(
            refused(&format!(r#"{{"v":1,"id":"{id}","rv":1,"rv":2,"fields":{{}}}}"#)),
            "keys.encoding"
        );
        assert_eq!(refused(r#"[]"#), "keys.encoding");

        let taken = parsed(&format!(
            r#"{{"later":{{"a":1}},"v":1,"id":"{id}","rv":2147483647,"fields":{{"name":"orders"}}}}"#
        ))
        .unwrap();
        assert_eq!((taken.id(), taken.rv()), (id, v(Version::MAX)));
        assert!(
            taken
                .fields()
                .unwrap()
                .same_as(&parse(br#"{"name":"orders"}"#).unwrap())
        );
        let printed = format!("{taken:?}");
        assert!(!printed.contains(id) && !printed.contains("orders"), "{printed}");
    }

    #[test]
    fn the_writer_refuses_fields_that_are_not_an_object_and_a_bad_id() {
        let array = parse(b"[]").unwrap();
        assert!(record_plaintext(CONNECTION, v(1), RecordBody::Fields(&array)).is_err());
        assert!(record_plaintext("", v(1), RecordBody::Deleted).is_err());
        assert!(record_plaintext("a\0b", v(1), RecordBody::Deleted).is_err());
        let quoted = record_plaintext("a\"b", v(1), RecordBody::Deleted).unwrap();
        assert_eq!(parse_record_plaintext(quoted.as_bytes()).unwrap().id(), "a\"b");
    }
}
