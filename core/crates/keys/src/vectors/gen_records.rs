use super::fixtures::{ACCOUNT_A, ACCOUNT_M, ORIGIN, account_id, draw, origin, scope_key, team_id, v};
use super::gen_sealed::{PADDING_SIZES, scope_json};
use super::out::{arr, case, fields, file, h, n, raw, refused, s};
use crate::body::sealed_json;
use crate::crypto;
use crate::encoding::{AccountId, Frame, Label, Scope, TeamId, Version};
use crate::envelope::Sealed;
use crate::json::JsonValue;
use crate::keys::ScopeKey;
use crate::padding;
use crate::record::{
    RecordBody, RecordIdKey, RecordScope, record_aad, record_id_key, record_plaintext, record_subkey,
    seal_record_plaintext,
};

const CONNECTION: &str = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44";
const OTHER_CONNECTION: &str = "0B9E4A27-5C1D-4F38-8E62-7A0D3C9B1E55";
const KV: u32 = 3;

// ADR 0052: the SHA-256 of the table's path, here with no `|` or `\` to escape.
fn favourite_table(connection: &str, database: &str, schema: &str, name: &str) -> String {
    hex::encode(crypto::sha256(
        format!("{connection}|{database}|{schema}|{name}").as_bytes(),
    ))
}

// ADR 0052: every UTF-8 byte but an ASCII letter or digit as `%` and two upper-case hex digits.
fn column_layout(connection: &str, database: &str, schema: &str, table: &str) -> String {
    let encoded = |text: &str| {
        text.bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() {
                    char::from(byte).to_string()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect::<String>()
    };
    format!(
        "columnLayout.{}.{}.{}.{}",
        encoded(connection),
        encoded(database),
        encoded(schema),
        encoded(table)
    )
}

fn wire_id_case(name: &str, root: &ScopeKey, kind: &str, local_id: &str) -> JsonValue {
    let account = account_id(ACCOUNT_A);
    let ids = record_id_key(root, &origin(), account).unwrap();
    let mut info = Frame::new(Label::RecordId);
    info.origin(&origin()).scope(Scope::Personal(account));
    let mut mac_input = Frame::empty();
    mac_input.lp(kind.as_bytes()).lp(local_id.as_bytes());
    let mac_input = mac_input.finish().unwrap();
    case(
        name,
        "wire_id",
        vec![
            ("origin", s(ORIGIN)),
            ("account", s(ACCOUNT_A)),
            ("pk_root_hex", h(root.expose())),
            ("kind", s(kind)),
            ("local_id", s(local_id)),
        ],
        vec![
            ("nk_info_hex", h(&info.finish().unwrap())),
            ("nk_hex", h(ids.expose())),
            ("mac_input_hex", h(&mac_input)),
            ("mac_hex", h(&crypto::hmac_sha256(ids.expose(), &mac_input))),
            ("wire_id", s(&ids.wire_id(kind, local_id).unwrap())),
        ],
    )
}

struct Keys {
    pk: ScopeKey,
    ids: RecordIdKey,
}

fn record_case(name: &str, keys: &Keys, kind: &str, local_id: &str, plaintext: &str) -> JsonValue {
    let account = account_id(ACCOUNT_A);
    let wire_id = keys.ids.wire_id(kind, local_id).unwrap();
    let nonce: [u8; 12] = draw(&format!("records/{name}/nonce"));
    let sealed = seal_record_plaintext(
        &keys.pk,
        &origin(),
        RecordScope::Personal(account),
        kind,
        &wire_id,
        v(KV),
        plaintext.as_bytes(),
        nonce,
    )
    .unwrap();
    let mut info = Frame::new(Label::RecordKey);
    info.origin(&origin())
        .scope(Scope::Personal(account))
        .lp(kind.as_bytes())
        .lp(wire_id.as_bytes());
    case(
        name,
        "record",
        vec![
            ("origin", s(ORIGIN)),
            ("account", s(ACCOUNT_A)),
            ("kind", s(kind)),
            ("local_id", s(local_id)),
            ("wire_id", s(&wire_id)),
            ("kv", n(u64::from(KV))),
            ("key_hex", h(keys.pk.expose())),
            ("nk_hex", h(keys.ids.expose())),
            ("plaintext", s(plaintext)),
            ("nonce_hex", h(&nonce)),
        ],
        vec![
            ("subkey_info_hex", h(&info.finish().unwrap())),
            (
                "subkey_hex",
                h(&*record_subkey(&keys.pk, &origin(), RecordScope::Personal(account), kind, &wire_id).unwrap()),
            ),
            (
                "aad_hex",
                h(&record_aad(&origin(), RecordScope::Personal(account), kind, &wire_id, v(KV)).unwrap()),
            ),
            ("plaintext_len", n(plaintext.len() as u64)),
            ("padded_len", n(padding::padded_len(plaintext.len()).unwrap() as u64)),
            ("ct_hex", h(&sealed.ct)),
            ("fields", fields(&sealed_json(&sealed))),
        ],
    )
}

// The filler length that makes `plaintext_with` write exactly `size` bytes; the filler is ASCII.
fn filler_len(size: usize, plaintext_with: impl Fn(usize) -> String) -> usize {
    let len = size - plaintext_with(0).len();
    assert_eq!(
        plaintext_with(len).len(),
        size,
        "the filler grows the plaintext byte for byte"
    );
    len
}

fn live_cases(keys: &Keys) -> Vec<JsonValue> {
    let mut cases = Vec::new();
    for size in PADDING_SIZES {
        for rv in [1, Version::MAX] {
            // Below 127 bytes only a short id leaves room for fields: a settings category's.
            let (kind, local_id) = if size < 127 {
                ("macos_settings", "editor")
            } else {
                ("connection", CONNECTION)
            };
            let plaintext_with = |len: usize| {
                let fields = if size < 127 {
                    raw(&format!(r#"{{"font":"{}"}}"#, "f".repeat(len)))
                } else {
                    raw(&format!(
                        r#"{{"name":"{}","host":"db.internal","port":5432}}"#,
                        "n".repeat(len)
                    ))
                };
                record_plaintext(local_id, v(rv), RecordBody::Fields(&fields))
                    .unwrap()
                    .to_string()
            };
            let plaintext = plaintext_with(filler_len(size, plaintext_with));
            cases.push(record_case(
                &format!("a live record of {size} bytes at rv {rv}"),
                keys,
                kind,
                local_id,
                &plaintext,
            ));
        }
    }
    cases
}

// A deletion is its id and 37 to 46 bytes more. Every 0052 id of a personal data kind is ASCII and at most 255
// bytes, so no deletion reaches 512.
fn deletion_cases(keys: &Keys) -> Vec<JsonValue> {
    let mut cases = Vec::new();
    for size in [63, 64, 127, 128, 255, 256] {
        for rv in [1, Version::MAX] {
            let name = format!("a deletion of {size} bytes at rv {rv}");
            let filler = hex::encode(draw::<128>(&format!("records/{name}/id")));
            // A theme's id is short enough for the first step, a column layout's long enough for the others.
            let local_id_with = |len: usize| {
                if size < 127 {
                    format!("theme.user.{}", &filler[..len])
                } else {
                    column_layout(CONNECTION, "shop", "public", &filler[..len])
                }
            };
            let plaintext_with = |len: usize| {
                record_plaintext(&local_id_with(len), v(rv), RecordBody::Deleted)
                    .unwrap()
                    .to_string()
            };
            let local_id = local_id_with(filler_len(size, plaintext_with));
            let plaintext = record_plaintext(&local_id, v(rv), RecordBody::Deleted).unwrap();
            cases.push(record_case(&name, keys, "macos_settings", &local_id, &plaintext));
        }
    }
    cases
}

fn wire_id_cases(root: &ScopeKey, reset_root: &ScopeKey) -> Vec<JsonValue> {
    let local_ids = [
        ("a connection's UUID", "connection", CONNECTION.to_owned()),
        (
            "a favourite table's id, orders.public.line_items",
            "favourite_table",
            favourite_table(CONNECTION, "orders", "public", "line_items"),
        ),
        (
            "a column layout's id, a table with a non-ASCII name in an SQLite file",
            "macos_settings",
            column_layout(CONNECTION, "/Users/me/data/shop.sqlite", "", "Đơn hàng"),
        ),
        ("a theme's id", "macos_settings", "theme.user.5f3e9a1c".to_owned()),
    ];
    let mut cases = Vec::new();
    for (root_name, root) in [
        ("under the root at version 1", root),
        ("under the root after a kind 3 reset", reset_root),
    ] {
        for (name, kind, local_id) in &local_ids {
            cases.push(wire_id_case(&format!("{name}, {root_name}"), root, kind, local_id));
        }
    }
    cases
}

impl Keys {
    fn wire_id(&self, local_id: &str) -> String {
        self.ids.wire_id("connection", local_id).unwrap()
    }

    fn seal(&self, name: &str, plaintext: &str) -> Sealed {
        seal_record_plaintext(
            &self.pk,
            &origin(),
            RecordScope::Personal(account_id(ACCOUNT_A)),
            "connection",
            &self.wire_id(CONNECTION),
            v(KV),
            plaintext.as_bytes(),
            draw(&format!("records/{name}/nonce")),
        )
        .unwrap()
    }

    fn open_input(
        &self,
        origin: &str,
        account: &str,
        kind: &str,
        wire_id: &str,
        sealed: &Sealed,
    ) -> Vec<(&'static str, JsonValue)> {
        vec![
            ("origin", s(origin)),
            ("account", s(account)),
            ("kind", s(kind)),
            ("wire_id", s(wire_id)),
            ("key_hex", h(self.pk.expose())),
            ("nk_hex", h(self.ids.expose())),
            ("fields", fields(&sealed_json(sealed))),
        ]
    }
}

fn open_cases(keys: &Keys) -> Vec<JsonValue> {
    let record = r#"{"name":"orders","host":"db.internal","port":5432,"user":"app"}"#;
    let sealed = keys.seal(
        "a connection",
        &record_plaintext(CONNECTION, v(7), RecordBody::Fields(&raw(record))).unwrap(),
    );
    let wire_id = keys.wire_id(CONNECTION);
    let mut flipped = sealed.clone();
    let middle = flipped.ct.len() / 2;
    flipped.ct[middle] ^= 0x01;
    let older = Sealed {
        kv: v(KV - 1),
        ..sealed.clone()
    };
    [
        (
            "another origin",
            keys.open_input("https://sync.example.net", ACCOUNT_A, "connection", &wire_id, &sealed),
        ),
        (
            "another account",
            keys.open_input(ORIGIN, ACCOUNT_M, "connection", &wire_id, &sealed),
        ),
        (
            "another kind",
            keys.open_input(ORIGIN, ACCOUNT_A, "ssh_profile", &wire_id, &sealed),
        ),
        (
            "another record's wire id",
            keys.open_input(
                ORIGIN,
                ACCOUNT_A,
                "connection",
                &keys.wire_id(OTHER_CONNECTION),
                &sealed,
            ),
        ),
        (
            "another kv",
            keys.open_input(ORIGIN, ACCOUNT_A, "connection", &wire_id, &older),
        ),
        (
            "one byte of ct changed",
            keys.open_input(ORIGIN, ACCOUNT_A, "connection", &wire_id, &flipped),
        ),
    ]
    .into_iter()
    .map(|(name, input)| refused(name, "open_record", input, "keys.open"))
    .collect()
}

// Each sealed as a writer would seal it, so only the plaintext is wrong.
fn plaintext_cases(keys: &Keys) -> Vec<JsonValue> {
    let fields_json = r#"{"name":"orders"}"#;
    let id = CONNECTION;
    let other = OTHER_CONNECTION;
    let refusals = [
        (
            "rv 0",
            format!(r#"{{"v":1,"id":"{id}","rv":0,"fields":{fields_json}}}"#),
            "keys.encoding",
        ),
        (
            "rv 2^31",
            format!(r#"{{"v":1,"id":"{id}","rv":2147483648,"fields":{fields_json}}}"#),
            "keys.encoding",
        ),
        (
            "a missing id",
            format!(r#"{{"v":1,"rv":1,"fields":{fields_json}}}"#),
            "keys.encoding",
        ),
        (
            "both fields and deleted",
            format!(r#"{{"v":1,"id":"{id}","rv":1,"fields":{fields_json},"deleted":true}}"#),
            "keys.encoding",
        ),
        (
            "neither fields nor deleted",
            format!(r#"{{"v":1,"id":"{id}","rv":1}}"#),
            "keys.encoding",
        ),
        (
            "deleted false",
            format!(r#"{{"v":1,"id":"{id}","rv":1,"deleted":false}}"#),
            "keys.encoding",
        ),
        (
            "an unknown v",
            format!(r#"{{"v":2,"id":"{id}","rv":1,"fields":{fields_json}}}"#),
            "keys.encoding",
        ),
        (
            "an id that does not give the wire id",
            format!(r#"{{"v":1,"id":"{other}","rv":1,"fields":{fields_json}}}"#),
            "keys.mismatch",
        ),
    ];
    let input = |name: &str, plaintext: &str| {
        let mut input = keys.open_input(
            ORIGIN,
            ACCOUNT_A,
            "connection",
            &keys.wire_id(CONNECTION),
            &keys.seal(name, plaintext),
        );
        input.push(("plaintext", s(plaintext)));
        input
    };
    let mut cases: Vec<JsonValue> = refusals
        .iter()
        .map(|(name, plaintext, error)| refused(name, "open_record", input(name, plaintext), error))
        .collect();
    let name = "a member the reader does not know";
    let later = format!(r#"{{"v":1,"id":"{id}","rv":7,"fields":{fields_json},"later":{{"by":"a later writer"}}}}"#);
    cases.push(case(
        name,
        "open_record",
        input(name, &later),
        vec![("id", s(id)), ("rv", n(7)), ("fields", raw(fields_json))],
    ));
    cases
}

pub(super) fn records() -> JsonValue {
    let root = scope_key("records/PK 1");
    let keys = Keys {
        pk: scope_key("records/PK 3"),
        ids: record_id_key(&root, &origin(), account_id(ACCOUNT_A)).unwrap(),
    };
    file(
        "records",
        "Personal records sealed whole under PK and named on the wire by a keyed id (ADR 0114, The sealed record; Record ids on the wire): NK and wire ids under two roots, a live record and a deletion at rv 1 and 2^31-1 on each side of every padding step they reach, and what a reader refuses. A case with `plaintext` in an `open_record` input shows what its body holds.",
        vec![
            (
                "wire_ids",
                arr(wire_id_cases(
                    &root,
                    &scope_key("records/PK 4, the first after a kind 3 reset"),
                )),
            ),
            ("live", arr(live_cases(&keys))),
            ("deletions", arr(deletion_cases(&keys))),
            ("open", arr(open_cases(&keys))),
            ("plaintext", arr(plaintext_cases(&keys))),
        ],
    )
}

const TEAM_CONNECTION: &str = "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44";
const OTHER_TEAM_CONNECTION: &str = "0b9e4a27-5c1d-4f38-8e62-7a0d3c9b1e55";

fn seal_team(tk: &ScopeKey, name: &str, scope: RecordScope, record_id: &str, plaintext: &str) -> Sealed {
    seal_record_plaintext(
        tk,
        &origin(),
        scope,
        "library_connection",
        record_id,
        v(KV),
        plaintext.as_bytes(),
        draw(&format!("team_records/{name}/nonce")),
    )
    .unwrap()
}

fn team_record_case(name: &str, tk: &ScopeKey, plaintext: &str) -> JsonValue {
    let scope = RecordScope::Team(team_id());
    let (kind, record_id) = ("library_connection", TEAM_CONNECTION);
    let sealed = seal_team(tk, name, scope, record_id, plaintext);
    let mut info = Frame::new(Label::RecordKey);
    info.origin(&origin())
        .scope(scope.into())
        .lp(kind.as_bytes())
        .lp(record_id.as_bytes());
    case(
        name,
        "team_record",
        vec![
            ("origin", s(ORIGIN)),
            ("scope", scope_json(scope.into())),
            ("kind", s(kind)),
            ("record_id", s(record_id)),
            ("kv", n(u64::from(KV))),
            ("key_hex", h(tk.expose())),
            ("plaintext", s(plaintext)),
            ("nonce_hex", h(&sealed.nonce)),
        ],
        vec![
            ("subkey_info_hex", h(&info.finish().unwrap())),
            (
                "subkey_hex",
                h(&*record_subkey(tk, &origin(), scope, kind, record_id).unwrap()),
            ),
            (
                "aad_hex",
                h(&record_aad(&origin(), scope, kind, record_id, v(KV)).unwrap()),
            ),
            ("plaintext_len", n(plaintext.len() as u64)),
            ("padded_len", n(padding::padded_len(plaintext.len()).unwrap() as u64)),
            ("ct_hex", h(&sealed.ct)),
            ("fields", fields(&sealed_json(&sealed))),
        ],
    )
}

fn team_live_cases(tk: &ScopeKey) -> Vec<JsonValue> {
    let mut cases = Vec::new();
    // A connection's id, name and host alone pass the first step's 63 and 64 bytes.
    for size in PADDING_SIZES.into_iter().filter(|size| *size >= 127) {
        for rv in [1, Version::MAX] {
            let plaintext_with = |len: usize| {
                let fields = raw(&format!(r#"{{"name":"{}","host":"db.internal"}}"#, "n".repeat(len)));
                record_plaintext(TEAM_CONNECTION, v(rv), RecordBody::Fields(&fields))
                    .unwrap()
                    .to_string()
            };
            let plaintext = plaintext_with(filler_len(size, plaintext_with));
            cases.push(team_record_case(
                &format!("a live record of {size} bytes at rv {rv}"),
                tk,
                &plaintext,
            ));
        }
    }
    cases
}

fn team_deletion_cases(tk: &ScopeKey) -> Vec<JsonValue> {
    [1, Version::MAX]
        .into_iter()
        .map(|rv| {
            let plaintext = record_plaintext(TEAM_CONNECTION, v(rv), RecordBody::Deleted).unwrap();
            team_record_case(&format!("a deletion at rv {rv}"), tk, &plaintext)
        })
        .collect()
}

fn team_open_input(
    tk: &ScopeKey,
    origin: &str,
    team: TeamId,
    kind: &str,
    record_id: &str,
    sealed: &Sealed,
) -> Vec<(&'static str, JsonValue)> {
    vec![
        ("origin", s(origin)),
        ("scope", scope_json(Scope::Team(team))),
        ("kind", s(kind)),
        ("record_id", s(record_id)),
        ("key_hex", h(tk.expose())),
        ("fields", fields(&sealed_json(sealed))),
    ]
}

fn team_open_cases(tk: &ScopeKey) -> Vec<JsonValue> {
    let team = team_id();
    let scope = RecordScope::Team(team);
    let other_team = TeamId(account_id(ACCOUNT_M).0);
    let (kind, id) = ("library_connection", TEAM_CONNECTION);
    let connection = raw(r#"{"name":"orders","host":"db.internal"}"#);
    let mut cases = Vec::new();
    for (what, body) in [
        ("a live record", RecordBody::Fields(&connection)),
        ("a deletion", RecordBody::Deleted),
    ] {
        let plaintext = record_plaintext(id, v(7), body).unwrap();
        let sealed = seal_team(tk, what, scope, id, &plaintext);
        let mut flipped = sealed.clone();
        let middle = flipped.ct.len() / 2;
        flipped.ct[middle] ^= 0x01;
        let kv_below = Sealed {
            kv: v(KV - 1),
            ..sealed.clone()
        };
        let same_uuid = RecordScope::Personal(AccountId(team.0));
        let personal = seal_team(tk, &format!("{what} in a personal scope"), same_uuid, id, &plaintext);
        let other_key = scope_key("team_records/TK 2");
        let input = |origin: &str, team: TeamId, kind: &str, record_id: &str, sealed: &Sealed| {
            team_open_input(tk, origin, team, kind, record_id, sealed)
        };
        let refusals = [
            (
                "another origin",
                input("https://sync.example.net", team, kind, id, &sealed),
            ),
            ("another team", input(ORIGIN, other_team, kind, id, &sealed)),
            ("another kind", input(ORIGIN, team, "library_query", id, &sealed)),
            (
                "another record id",
                input(ORIGIN, team, kind, OTHER_TEAM_CONNECTION, &sealed),
            ),
            (
                "the record id in other case",
                input(ORIGIN, team, kind, &id.to_uppercase(), &sealed),
            ),
            ("another kv", input(ORIGIN, team, kind, id, &kv_below)),
            (
                "another version's key",
                team_open_input(&other_key, ORIGIN, team, kind, id, &sealed),
            ),
            (
                "sealed in the personal scope of an account with the team's UUID",
                input(ORIGIN, team, kind, id, &personal),
            ),
            ("one byte of ct changed", input(ORIGIN, team, kind, id, &flipped)),
        ];
        cases.extend(
            refusals
                .into_iter()
                .map(|(name, input)| refused(&format!("{what}, {name}"), "open_team_record", input, "keys.open")),
        );
    }
    cases
}

fn team_plaintext_cases(tk: &ScopeKey) -> Vec<JsonValue> {
    let id = TEAM_CONNECTION;
    let input = |name: &str, plaintext: &str| {
        let sealed = seal_team(tk, name, RecordScope::Team(team_id()), id, plaintext);
        let mut input = team_open_input(tk, ORIGIN, team_id(), "library_connection", id, &sealed);
        input.push(("plaintext", s(plaintext)));
        input
    };
    let mut cases: Vec<JsonValue> = [
        ("another record's id", OTHER_TEAM_CONNECTION.to_owned()),
        ("the record id in upper case", id.to_uppercase()),
    ]
    .into_iter()
    .map(|(name, inner)| {
        let plaintext = format!(r#"{{"v":1,"id":"{inner}","rv":1,"deleted":true}}"#);
        refused(name, "open_team_record", input(name, &plaintext), "keys.mismatch")
    })
    .collect();
    let name = "a member the reader does not know";
    let fields_json = r#"{"name":"orders"}"#;
    let later = format!(r#"{{"v":1,"id":"{id}","rv":7,"fields":{fields_json},"later":{{"by":"a later writer"}}}}"#);
    cases.push(case(
        name,
        "open_team_record",
        input(name, &later),
        vec![("id", s(id)), ("rv", n(7)), ("fields", raw(fields_json))],
    ));
    cases
}

pub(super) fn team_records() -> JsonValue {
    let tk = scope_key("team_records/TK 3");
    file(
        "team_records",
        "Team records sealed whole under TK in the format of ADR 0114, The sealed record, with the team scope and the record id as the server stores it: a live record on each side of every padding step it reaches and a deletion, at rv 1 and 2^31-1, and what a reader refuses. `records.json` holds the personal ones, and the plaintext rules both share. A case with `plaintext` in an `open_team_record` input shows what its body holds.",
        vec![
            ("live", arr(team_live_cases(&tk))),
            ("deletions", arr(team_deletion_cases(&tk))),
            ("open", arr(team_open_cases(&tk))),
            ("plaintext", arr(team_plaintext_cases(&tk))),
        ],
    )
}
