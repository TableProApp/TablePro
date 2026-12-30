// What a copy of the database gives up to someone with an account's keys. It reads the rows with the key crate alone, so
// no rule of the sync engine about versions or members stands between the keys and the text.

use std::collections::BTreeMap;

use secrecy::ExposeSecret;
use serde_json::Value;
use tablepro_keys::body::{KeyBody, KeyObject, parse_sealed};
use tablepro_keys::encoding::{AccountId, KeyPurpose, Origin, Scope, TeamId, Version};
use tablepro_keys::envelope::{EnvelopeId, open_envelope};
use tablepro_keys::keys::{AccountKeys, Ed25519Public, ScopeKey};
use tablepro_keys::record::{RecordReader, open_record};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Ring, VersionRecord};
use tablepro_keys::wrap::{Recipient, Wrap};

use crate::stack::StoredRecord;

#[derive(Debug, Clone)]
pub struct Text {
    pub kv: u32,
    // None of a sealed deletion.
    pub fields: Option<Value>,
}

#[derive(Default)]
struct TeamRows {
    versions: BTreeMap<u32, VersionRecord>,
    rings: BTreeMap<u32, Ring>,
    wraps: Vec<Wrap>,
    signers: BTreeMap<(AccountId, u32), Ed25519Public>,
}

pub fn is_sealed(record: &StoredRecord) -> bool {
    record.fields["ct"].is_string() && (record.kind.starts_with("library_") || record.kind == "secret_envelope")
}

fn rows(records: &[StoredRecord]) -> TeamRows {
    let mut rows = TeamRows::default();
    for record in records.iter().filter(|record| record.kind.starts_with("key.")) {
        let fields = record.fields.to_string();
        let object = KeyObject::parse(&record.kind, &record.record_id, fields.as_bytes()).expect("a key object");
        if let Some(version) = object.version_record() {
            rows.versions.insert(version.key.version.get(), version);
        } else if let Some(wrap) = object.wrap() {
            rows.wraps.push(wrap);
        } else if let (KeyRecordId::Ring(key), KeyBody::Ring(ring)) = (&object.id, &object.body) {
            rows.rings.insert(key.version.get(), ring.clone());
        } else if let (KeyRecordId::Member { account, av }, KeyBody::Member(body)) = (&object.id, &object.body) {
            rows.signers.insert((*account, av.get()), body.ask);
        }
    }
    rows
}

// The versions of the team's key wrapped to an account, at the account's key version `up_to` or below.
pub fn named_in(records: &[StoredRecord], account: AccountId, up_to: Option<Version>) -> Vec<u32> {
    let mut named: Vec<u32> = rows(records)
        .wraps
        .iter()
        .map(|wrap| wrap.target)
        .filter(|target| target.recipient == Recipient::Account(account))
        .filter(|target| up_to.is_none_or(|av| target.recipient_version <= av))
        .map(|target| target.version.get())
        .collect();
    named.sort_unstable();
    named
}

// Who signed the newest version of the team's key.
pub fn newest_signer(records: &[StoredRecord]) -> (u32, AccountId) {
    let rows = rows(records);
    let (version, record) = rows.versions.last_key_value().expect("a team key");
    (*version, record.signer)
}

// Every version of the team's key the account's keys reach: through any wrap they open, whomever it names, and every
// ring below one.
fn team_keys(origin: &Origin, team: TeamId, rows: &TeamRows, keys: &AccountKeys) -> BTreeMap<u32, ScopeKey> {
    let own = keys.public().expect("the account's public keys").aek;
    let mut held = BTreeMap::new();
    for wrap in &rows.wraps {
        let signer = rows.signers.get(&(wrap.wrapper.account, wrap.wrapper.av.get()));
        let (Some(signer), Some(record)) = (signer, rows.versions.get(&wrap.target.version.get())) else {
            continue;
        };
        if let Ok(key) = wrap.open_scope_key(origin, &keys.aek, &own, signer, record) {
            held.insert(wrap.target.version.get(), key);
        }
    }
    for version in rows.versions.keys().rev() {
        let below = version - 1;
        let (Some(newer), Some(ring), Some(record)) =
            (held.get(version), rows.rings.get(version), rows.versions.get(&below))
        else {
            continue;
        };
        let key = KeyRef {
            owner: team.0,
            purpose: KeyPurpose::Team,
            version: Version::new(*version).expect("a version"),
        };
        let older = ring
            .open(origin, key, newer, record)
            .expect("a ring of the version it goes with");
        held.insert(below, older);
    }
    held
}

pub struct Opened {
    // The versions of the team's key within reach.
    pub versions: Vec<u32>,
    // `kind id` of each row that opened.
    pub texts: BTreeMap<String, Text>,
}

pub fn open(origin: &Origin, team: TeamId, records: &[StoredRecord], keys: &AccountKeys) -> Opened {
    let held = team_keys(origin, team, &rows(records), keys);
    let mut texts = BTreeMap::new();
    for record in records.iter().filter(|record| is_sealed(record)) {
        let sealed = parse_sealed(record.fields.to_string().as_bytes()).expect("a sealed body");
        let Some(key) = held.get(&sealed.kv.get()) else {
            continue;
        };
        let fields = if record.kind == "secret_envelope" {
            let id = EnvelopeId::parse(&record.record_id).expect("an envelope's id");
            open_envelope(key, origin, Scope::Team(team), &id, &sealed)
                .map(|opened| Some(Value::from(opened.secret.expose_secret())))
        } else {
            open_record(
                key,
                origin,
                RecordReader::Team(team),
                &record.kind,
                &record.record_id,
                &sealed,
            )
            .map(|opened| {
                let fields = opened.fields().map(tablepro_keys::json::JsonValue::to_json);
                fields.map(|text| serde_json::from_str(&text).expect("the fields"))
            })
        };
        if let Ok(fields) = fields {
            let kv = sealed.kv.get();
            texts.insert(name(record), Text { kv, fields });
        }
    }
    Opened {
        versions: held.into_keys().collect(),
        texts,
    }
}

pub fn name(record: &StoredRecord) -> String {
    format!("{} {}", record.kind, record.record_id.to_lowercase())
}
