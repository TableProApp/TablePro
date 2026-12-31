// The messages of live editing (ADR 0164, Encryption). A case's outputs are computed by `run` from its inputs, for the
// file and for the check of the committed one.

use super::fixtures::{ACCOUNT_A, ACCOUNT_M, ORIGIN, TEAM_T, draw, draw_uuid, scope_key};
use super::out::{arr, b, case, fields, file, h, n, null, obj, refused, s};
use super::verify::{In, Outputs};
use crate::KeysError;
use crate::body::{parse_sealed, sealed_json};
use crate::encoding::{Label, LiveLogId, LiveSessionId, SUITE, TeamId, Version, uuid_from_wire, uuid_to_wire};
use crate::envelope::Sealed;
use crate::json::JsonValue;
use crate::keys::ScopeKey;
use crate::live::draft::{DraftKey, DraftPlace, SealedDraft, draft_aad, open_draft, seal_draft_with};
use crate::live::{
    Adoption, BatchHead, LiveChain, LiveLog, Opened, Sender, SnapshotHead, VaultKey, VersionKey, batch_aad,
    chain_input, chain_start, chain_start_input, chain_step, live_key, open, open_presence, open_snapshot,
    presence_aad, presence_key, seal, snapshot_aad,
};
use crate::padding;

const QUERY: &str = "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44";
const OTHER_QUERY: &str = "0b9e4a27-5c1d-4f38-8e62-7a0d3c9b1e55";
const BASE: &str = "SELECT id, tổng\nFROM \"đơn hàng\"";
const MARK: &str = r#"{"v":1,"c":[],"mark":true}"#;

const CHANGE_TAG: &str = "a change tag, which the server makes up";
const ADOPTED: &str = r#"{"v":1,"c":[[7,2,"*"]],"saving":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;

type Members = Vec<(&'static str, JsonValue)>;

fn key(kv: u32) -> ScopeKey {
    scope_key(&format!("live/VK {kv}"))
}

fn session(name: &str) -> String {
    uuid_to_wire(draw_uuid(&format!("live/session {name}")))
}

// The log every case is in, unless it says otherwise.
fn place() -> Members {
    vec![
        ("origin", s(ORIGIN)),
        ("vault", s(TEAM_T)),
        ("kind", s("library_query")),
        ("record_id", s(QUERY)),
        ("log", s(&uuid_to_wire(draw_uuid("live/log")))),
        ("format", n(1)),
    ]
}

fn with(mut members: Members, name: &'static str, value: JsonValue) -> Members {
    match members.iter_mut().find(|(member, _)| *member == name) {
        Some((_, old)) => *old = value,
        None => members.push((name, value)),
    }
    members
}

fn sender_json(account: &str, session: &str) -> Members {
    vec![("account", s(account)), ("session", s(session))]
}

fn batch_head(account: &str, name: &str, count: u64, after: u64, mark: bool) -> JsonValue {
    let mut head = sender_json(account, &session(name));
    head.extend([
        ("count", n(count)),
        ("after", n(after)),
        ("mark", b(mark)),
        ("adopts", null()),
    ]);
    obj(head)
}

fn adoption(change_tag: &str, before: u64) -> JsonValue {
    obj(vec![("change_tag", s(change_tag)), ("before", n(before))])
}

fn adopting(head: JsonValue, before: u64) -> JsonValue {
    let JsonValue::Object(mut members) = head else {
        panic!("a head")
    };
    members.retain(|(name, _)| name != "adopts");
    members.push(("adopts".into(), adoption(CHANGE_TAG, before)));
    JsonValue::Object(members)
}

fn log_of(input: &mut In<'_>) -> LiveLog {
    let origin = input.origin();
    let vault = TeamId(uuid_from_wire(input.str("vault")).expect("vault"));
    let (kind, record_id) = (input.str("kind"), input.str("record_id"));
    let log = LiveLogId(uuid_from_wire(input.str("log")).expect("log"));
    match input.u32("format") {
        0 => LiveLog::none(&origin, vault, kind, record_id),
        format => LiveLog::new(&origin, vault, kind, record_id, log, format),
    }
    .expect("a log")
}

fn sender_of(input: &mut In<'_>) -> Sender {
    Sender {
        account: input.account("account"),
        session: LiveSessionId(uuid_from_wire(input.str("session")).expect("session")),
    }
}

fn batch_head_of(input: &mut In<'_>) -> BatchHead {
    let mut head = input.sub("head");
    BatchHead {
        from: sender_of(&mut head),
        count: head.u64("count"),
        after: head.u64("after"),
        mark: matches!(head.value("mark"), JsonValue::Bool(true)),
        adopts: head.has("adopts").then(|| {
            let mut adoption = head.sub("adopts");
            Adoption::new(adoption.str("change_tag"), adoption.u64("before"))
        }),
    }
}

fn snapshot_head_of(input: &mut In<'_>) -> SnapshotHead {
    let mut head = input.sub("head");
    SnapshotHead {
        from: sender_of(&mut head),
        number: head.u64("number"),
        log_kv: head.version("log_kv"),
    }
}

fn presence_head_of(input: &mut In<'_>) -> Sender {
    sender_of(&mut input.sub("head"))
}

fn key_of(input: &mut In<'_>) -> ScopeKey {
    ScopeKey::from_bytes(input.hex32("key_hex"))
}

fn sealed_of(input: &mut In<'_>) -> Result<Sealed, KeysError> {
    parse_sealed(input.value("fields").to_json().as_bytes())
}

fn sealed_outputs(aad: &[u8], plaintext: &str, sealed: &Sealed) -> Result<Outputs, KeysError> {
    Ok(vec![
        ("aad_hex", h(aad)),
        ("plaintext_len", n(plaintext.len() as u64)),
        ("padded_len", n(padding::padded_len(plaintext.len())? as u64)),
        ("ct_hex", h(&sealed.ct)),
        ("fields", fields(&sealed_json(sealed))),
    ])
}

fn text(plaintext: &[u8]) -> JsonValue {
    s(std::str::from_utf8(plaintext).expect("UTF-8"))
}

pub(super) fn run(op: &str, input: &mut In<'_>) -> Result<Outputs, KeysError> {
    if op.ends_with("live_draft") {
        return run_draft(op, input);
    }
    let log = log_of(input);
    Ok(match op {
        "live_keys" => {
            let key = key_of(input);
            vec![
                ("live_key_info_hex", h(&log.frame(Label::LiveKey).finish()?)),
                ("live_key_hex", h(&*live_key(&key, &log)?)),
                ("presence_key_info_hex", h(&log.frame(Label::PresenceKey).finish()?)),
                ("presence_key_hex", h(&*presence_key(&key, &log)?)),
            ]
        }
        "live_start" => {
            let base = input.str("base");
            vec![
                ("input_hex", h(&chain_start_input(&log, base)?)),
                ("chain_hex", h(&chain_start(&log, base)?)),
            ]
        }
        "live_batch" => {
            let (key, kv, head) = (key_of(input), input.version("kv"), batch_head_of(input));
            let (number, before) = (input.u64("number"), input.hex32("chain_before_hex"));
            let plaintext = input.str("plaintext");
            let aad = batch_aad(&log, kv, &head, &input.hex32("chain_after_hex"))?;
            let nonce = input.hex("nonce_hex").try_into().expect("nonce");
            let sealed = seal(&*live_key(&key, &log)?, kv, &aad, plaintext.as_bytes(), nonce)?;
            let mut outputs = sealed_outputs(&aad, plaintext, &sealed)?;
            outputs.push(("chain_input_hex", h(&chain_input(&before, number, &head, &sealed)?)));
            outputs.push(("chain_hex", h(&chain_step(&before, number, &head, &sealed)?)));
            outputs
        }
        "live_snapshot" => {
            let (key, kv, head) = (key_of(input), input.version("kv"), snapshot_head_of(input));
            let plaintext = input.str("plaintext");
            let aad = snapshot_aad(&log, kv, &head)?;
            let nonce = input.hex("nonce_hex").try_into().expect("nonce");
            let sealed = seal(&*live_key(&key, &log)?, kv, &aad, plaintext.as_bytes(), nonce)?;
            sealed_outputs(&aad, plaintext, &sealed)?
        }
        "live_presence" => {
            let (key, kv, from) = (key_of(input), input.version("kv"), presence_head_of(input));
            let plaintext = input.str("plaintext");
            let aad = presence_aad(&log, kv, from)?;
            let nonce = input.hex("nonce_hex").try_into().expect("nonce");
            let sealed = seal(&*presence_key(&key, &log)?, kv, &aad, plaintext.as_bytes(), nonce)?;
            sealed_outputs(&aad, plaintext, &sealed)?
        }
        "open_live_batch" => {
            let (key, head, sealed) = (key_of(input), batch_head_of(input), sealed_of(input)?);
            let aad = batch_aad(&log, sealed.kv, &head, &input.hex32("chain_after_hex"))?;
            vec![("plaintext", text(&open(&*live_key(&key, &log)?, &aad, &sealed)?))]
        }
        "open_live_snapshot" => {
            let (key, head, sealed) = (key_of(input), snapshot_head_of(input), sealed_of(input)?);
            let opened = open_snapshot(
                VersionKey::claimed(&log, sealed.kv, &key),
                &log,
                sealed.kv,
                &head,
                &sealed,
            )?;
            vec![("plaintext", text(opened.plaintext()))]
        }
        "open_live_presence" => {
            let (key, from, sealed) = (key_of(input), presence_head_of(input), sealed_of(input)?);
            let newest = input.version("newest_kv");
            let key = VersionKey::claimed(&log, sealed.kv, &key);
            vec![("plaintext", text(&open_presence(key, &log, newest, from, &sealed)?))]
        }
        "live_log" => run_log(log, input)?,
        "live_repeated" => run_repeated(log, input)?,
        other => panic!("no verifier for op {other}"),
    })
}

fn run_draft(op: &str, input: &mut In<'_>) -> Result<Outputs, KeysError> {
    let origin = input.origin();
    let place = DraftPlace {
        origin: &origin,
        account: input.account("account"),
        vault: TeamId(uuid_from_wire(input.str("vault")).expect("vault")),
        kind: input.str("kind"),
        record_id: input.str("record_id"),
    };
    let (key, format) = (DraftKey::from_bytes(&input.hex("key_hex"))?, input.u32("format"));
    let nonce = input.hex("nonce_hex").try_into().expect("nonce");
    if op == "open_live_draft" {
        let ct = input.hex("ct_hex");
        let opened = open_draft(&key, &place, format, &SealedDraft { nonce, ct })?;
        return Ok(vec![("plaintext", text(&opened))]);
    }
    let sealed = seal_draft_with(&key, &place, format, input.str("plaintext").as_bytes(), nonce)?;
    Ok(vec![
        ("aad_hex", h(&draft_aad(&place, format)?)),
        ("ct_hex", h(&sealed.ct)),
    ])
}

fn items<'a>(input: &mut In<'a>, name: &str) -> &'a [JsonValue] {
    match input.value(name) {
        JsonValue::Array(items) => items,
        other => panic!("{name} is {other:?}"),
    }
}

// Reads the batches of a log one after the other, from a snapshot or from the start.
fn run_log(log: LiveLog, input: &mut In<'_>) -> Result<Outputs, KeysError> {
    // What the vault's version records say, as the device has verified them. A version that isn't here is not known yet.
    let keys: Vec<(Version, Option<ScopeKey>)> = items(input, "keys")
        .iter()
        .map(|key| {
            let mut key = In::of(key);
            let ours = key.str("suite") == SUITE;
            (key.version("kv"), ours.then(|| key_of(&mut key)))
        })
        .collect();
    let mut chain = {
        let mut from = input.sub("from");
        let head = SnapshotHead {
            from: sender_of(&mut from),
            number: from.u64("number"),
            log_kv: from.version("log_kv"),
        };
        LiveChain::join_at(
            log.clone(),
            &head,
            head.number,
            from.hex32("chain_hex"),
            from.str("text"),
        )?
    };
    let mut results = Vec::new();
    for batch in items(input, "batches") {
        let mut batch = In::of(batch);
        let (number, head, sealed) = (batch.u64("number"), batch_head_of(&mut batch), sealed_of(&mut batch)?);
        let find = |kv: Version| match keys.iter().find(|(held, _)| *held == kv) {
            Some((_, Some(key))) => VaultKey::Held(VersionKey::claimed(&log, kv, key)),
            Some((_, None)) => VaultKey::OtherSuite,
            None => VaultKey::NotYet,
        };
        let result = match chain.open_batch(find, number, &head, &sealed)? {
            Opened::Batch(plaintext) => ("plaintext", text(&plaintext)),
            Opened::Empty(empty) => ("empty", s(empty.name())),
            Opened::NeedsKey(kv) => ("needs_key", n(u64::from(kv.get()))),
        };
        results.push(obj(vec![result, ("chain_hex", h(&chain.chain()))]));
    }
    Ok(vec![("results", arr(results))])
}

// One batch, numbered as often as `times` says from 1 on. It was written on 0 each time, so it leaves the window.
fn run_repeated(log: LiveLog, input: &mut In<'_>) -> Result<Outputs, KeysError> {
    let (key, head, sealed) = (key_of(input), batch_head_of(input), sealed_of(input)?);
    let mut chain = LiveChain::start(log.clone(), input.str("base"), sealed.kv)?;
    let (mut opened, mut last) = (0, "opens");
    for number in 1..=input.u64("times") {
        last = match chain.open_batch(
            |kv| VaultKey::Held(VersionKey::claimed(&log, kv, &key)),
            number,
            &head,
            &sealed,
        )? {
            Opened::Batch(_) => "opens",
            Opened::Empty(empty) => empty.name(),
            Opened::NeedsKey(_) => "needs_key",
        };
        opened += u64::from(last == "opens");
    }
    Ok(vec![
        ("opened", n(opened)),
        ("last", s(last)),
        ("chain_hex", h(&chain.chain())),
    ])
}

fn computed(name: &str, op: &str, input: Members) -> JsonValue {
    let value = obj(input.clone());
    let outputs = run(op, &mut In::of(&value)).unwrap_or_else(|error| panic!("{name}: {error:?}"));
    case(name, op, input, outputs)
}

fn output(case: &JsonValue, name: &str) -> JsonValue {
    let JsonValue::Object(members) = case else {
        panic!("a case")
    };
    let (_, output) = members.iter().find(|(member, _)| member == "output").expect("output");
    let JsonValue::Object(members) = output else {
        panic!("an output")
    };
    let (_, value) = members
        .iter()
        .find(|(member, _)| member == name)
        .expect("an output of that name");
    value.clone()
}

fn no_log() -> Members {
    let none = with(place(), "log", s("00000000-0000-0000-0000-000000000000"));
    with(none, "format", n(0))
}

fn other_places() -> Vec<(&'static str, Members)> {
    vec![
        ("another origin", with(place(), "origin", s("https://sync.example.net"))),
        ("another vault", with(place(), "vault", s(ACCOUNT_M))),
        ("another kind", with(place(), "kind", s("library_folder"))),
        ("another record", with(place(), "record_id", s(OTHER_QUERY))),
        (
            "the record id in other case",
            with(place(), "record_id", s(&QUERY.to_uppercase())),
        ),
        (
            "another log",
            with(place(), "log", s(&uuid_to_wire(draw_uuid("live/another log")))),
        ),
        ("another format", with(place(), "format", n(2))),
    ]
}

fn start_hex() -> JsonValue {
    let log = obj(place());
    h(&chain_start(&log_of(&mut In::of(&log)), BASE).expect("chain(0)"))
}

fn seal_input(name: &str, place: Members, kv: u32, head: JsonValue, plaintext: &str) -> Members {
    let mut input = place;
    input.extend([
        ("key_hex", h(key(kv).expose())),
        ("kv", n(u64::from(kv))),
        ("head", head),
        ("plaintext", s(plaintext)),
        ("nonce_hex", h(&draw::<12>(&format!("live/{name}/nonce")))),
    ]);
    input
}

fn insert_of(size: usize) -> String {
    let empty = r#"{"v":1,"c":[[0,0,""]]}"#.len();
    format!(r#"{{"v":1,"c":[[0,0,"{}"]]}}"#, "x".repeat(size - empty))
}

fn first_batch(name: &str, plaintext: &str, mark: bool) -> JsonValue {
    let mut input = seal_input(name, place(), 3, batch_head(ACCOUNT_A, "A", 1, 0, mark), plaintext);
    input.extend([
        ("chain_after_hex", start_hex()),
        ("number", n(1)),
        ("chain_before_hex", start_hex()),
    ]);
    computed(name, "live_batch", input)
}

fn batch_cases() -> Vec<JsonValue> {
    let edit = r#"{"v":1,"c":[[7,2,"*"],[0,0,"ế 😀\n"]],"sel":[[13,13]]}"#;
    let mut cases = vec![
        first_batch("an edit with a caret", edit, false),
        first_batch("a mark", MARK, true),
    ];
    for size in [63, 64, 127, 128, 4095, 4096, 8191, 8192] {
        cases.push(first_batch(
            &format!("a batch of {size} bytes"),
            &insert_of(size),
            false,
        ));
    }
    let adopts = "a query saved outside, sent again after batch 6 did not count";
    let head = adopting(batch_head(ACCOUNT_A, "A", 9, 7, false), 6);
    let mut input = seal_input(adopts, place(), 3, head, ADOPTED);
    input.extend([
        ("chain_after_hex", h(&draw::<32>("live/chain 7"))),
        ("number", n(8)),
        ("chain_before_hex", h(&draw::<32>("live/chain 7"))),
    ]);
    cases.push(computed(adopts, "live_batch", input));
    let late = "written three batches ago";
    let mut input = seal_input(
        late,
        place(),
        3,
        batch_head(ACCOUNT_M, "M", (1 << 53) - 1, 4, false),
        edit,
    );
    input.extend([
        ("chain_after_hex", h(&draw::<32>("live/chain 4"))),
        ("number", n(8)),
        ("chain_before_hex", h(&draw::<32>("live/chain 7"))),
    ]);
    cases.push(computed(late, "live_batch", input));
    cases
}

fn snapshot_head(name: &str, number: u64, log_kv: u32) -> JsonValue {
    let mut head = sender_json(ACCOUNT_A, &session(name));
    head.extend([("number", n(number)), ("log_kv", n(u64::from(log_kv)))]);
    obj(head)
}

fn snapshot_text(number: u64, chain: &str) -> String {
    let text = BASE.replace('\n', "\\n").replace('"', "\\\"");
    format!(r#"{{"v":1,"n":{number},"chain":"{chain}","text":"{text}","saving":[]}}"#)
}

fn snapshot_cases() -> Vec<JsonValue> {
    let first = "the snapshot at 0, which whoever makes the log sends";
    let start = obj(place());
    let start = chain_start(&log_of(&mut In::of(&start)), BASE).expect("chain(0)");
    let later = "a snapshot at a mark, under a newer key than the log had";
    vec![
        computed(
            first,
            "live_snapshot",
            seal_input(
                first,
                place(),
                3,
                snapshot_head("A", 0, 3),
                &snapshot_text(0, &crate::b64::encode(&start)),
            ),
        ),
        computed(
            later,
            "live_snapshot",
            seal_input(
                later,
                place(),
                4,
                snapshot_head("A", 400, 3),
                &snapshot_text(400, &crate::b64::encode(&draw::<32>("live/chain 400"))),
            ),
        ),
    ]
}

fn cursor_text() -> String {
    let hash = |name: &str| crate::b64::encode(&draw::<32>(name));
    format!(
        r#"{{"v":1,"count":31,"n":412,"chain":"{}","text":"{}","sel":[[4,9]]}}"#,
        hash("live/chain 412"),
        hash("live/text 412")
    )
}

fn presence_cases() -> Vec<JsonValue> {
    let head = || obj(sender_json(ACCOUNT_A, &session("A")));
    let (cursor, open) = (
        "a cursor message",
        "a message with no log, for someone who has the query open",
    );
    vec![
        computed(
            cursor,
            "live_presence",
            seal_input(cursor, place(), 3, head(), &cursor_text()),
        ),
        computed(
            open,
            "live_presence",
            seal_input(open, no_log(), 3, head(), r#"{"v":1,"count":1}"#),
        ),
    ]
}

// What a reader is given for a message: the same, but for `change`.
fn open_input(place: Members, kv: u32, head: JsonValue, fields: JsonValue, extra: Members) -> Members {
    let mut input = place;
    input.extend([("key_hex", h(key(kv).expose())), ("head", head), ("fields", fields)]);
    input.extend(extra);
    input
}

fn changed(fields: &JsonValue, change: impl FnOnce(&mut Sealed)) -> JsonValue {
    let mut sealed = parse_sealed(fields.to_json().as_bytes()).expect("fields");
    change(&mut sealed);
    raw_fields(&sealed)
}

fn raw_fields(sealed: &Sealed) -> JsonValue {
    fields(&sealed_json(sealed))
}

#[expect(clippy::too_many_lines, reason = "one case per field that is changed")]
fn open_cases() -> Vec<JsonValue> {
    let mut cases = Vec::new();
    let other_session = session("another");
    let batch = output(&first_batch("an edit to open", &insert_of(40), false), "fields");
    let snapshot = output(&snapshot_cases()[1], "fields");
    let cursor = output(&presence_cases()[0], "fields");
    let cursor_head = |account: &str, session: &str| obj(sender_json(account, session));
    let batch_with = |head: Members| {
        let mut all = vec![
            ("account", s(ACCOUNT_A)),
            ("session", s(&session("A"))),
            ("count", n(1)),
            ("after", n(0)),
            ("mark", b(false)),
            ("adopts", null()),
        ];
        for (name, value) in head {
            all = with(all, name, value);
        }
        obj(all)
    };
    let snapshot_with = |head: Members| {
        let mut all = vec![
            ("account", s(ACCOUNT_A)),
            ("session", s(&session("A"))),
            ("number", n(400)),
            ("log_kv", n(3)),
        ];
        for (name, value) in head {
            all = with(all, name, value);
        }
        obj(all)
    };
    let seen = || vec![("chain_after_hex", start_hex())];
    let newest = |kv: u64| vec![("newest_kv", n(kv))];

    cases.push(computed(
        "a batch as it was sealed",
        "open_live_batch",
        open_input(place(), 3, batch_with(vec![]), batch.clone(), seen()),
    ));
    cases.push(computed(
        "a snapshot as it was sealed",
        "open_live_snapshot",
        open_input(place(), 4, snapshot_with(vec![]), snapshot.clone(), vec![]),
    ));
    cases.push(computed(
        "a cursor message as it was sealed",
        "open_live_presence",
        open_input(
            place(),
            3,
            cursor_head(ACCOUNT_A, &session("A")),
            cursor.clone(),
            newest(3),
        ),
    ));

    let mut wrong: Vec<(String, &str, Members, &str)> = Vec::new();
    for (what, place) in other_places() {
        wrong.push((
            format!("a batch in {what}"),
            "open_live_batch",
            open_input(place.clone(), 3, batch_with(vec![]), batch.clone(), seen()),
            "keys.open",
        ));
        wrong.push((
            format!("a snapshot in {what}"),
            "open_live_snapshot",
            open_input(place.clone(), 4, snapshot_with(vec![]), snapshot.clone(), vec![]),
            "keys.open",
        ));
        wrong.push((
            format!("a cursor message in {what}"),
            "open_live_presence",
            open_input(
                place,
                3,
                cursor_head(ACCOUNT_A, &session("A")),
                cursor.clone(),
                newest(3),
            ),
            "keys.open",
        ));
    }
    for (what, head) in [
        ("another account", vec![("account", s(ACCOUNT_M))]),
        ("another session", vec![("session", s(&other_session))]),
        ("another count", vec![("count", n(2))]),
        ("another after", vec![("after", n(1))]),
        ("a mark beside it", vec![("mark", b(true))]),
        ("an adoption beside it", vec![("adopts", adoption(CHANGE_TAG, 0))]),
    ] {
        wrong.push((
            format!("a batch with {what}"),
            "open_live_batch",
            open_input(place(), 3, batch_with(head), batch.clone(), seen()),
            "keys.open",
        ));
    }
    for (what, head, code) in [
        ("another account", vec![("account", s(ACCOUNT_M))], "keys.open"),
        ("another session", vec![("session", s(&other_session))], "keys.open"),
        ("another number", vec![("number", n(401))], "keys.open"),
        ("another log_kv", vec![("log_kv", n(4))], "keys.open"),
        ("a log_kv above its own kv", vec![("log_kv", n(5))], "keys.stale"),
    ] {
        wrong.push((
            format!("a snapshot with {what}"),
            "open_live_snapshot",
            open_input(place(), 4, snapshot_with(head), snapshot.clone(), vec![]),
            code,
        ));
    }
    for (what, head) in [
        ("another account", cursor_head(ACCOUNT_M, &session("A"))),
        ("another session", cursor_head(ACCOUNT_A, &other_session)),
    ] {
        wrong.push((
            format!("a cursor message with {what}"),
            "open_live_presence",
            open_input(place(), 3, head, cursor.clone(), newest(3)),
            "keys.open",
        ));
    }
    wrong.push((
        "a cursor message under a key older than the newest".into(),
        "open_live_presence",
        open_input(
            place(),
            3,
            cursor_head(ACCOUNT_A, &session("A")),
            cursor.clone(),
            newest(4),
        ),
        "keys.stale",
    ));
    wrong.push((
        "a batch written on another history".into(),
        "open_live_batch",
        open_input(
            place(),
            3,
            batch_with(vec![]),
            batch.clone(),
            vec![("chain_after_hex", h(&draw::<32>("live/another history")))],
        ),
        "keys.open",
    ));
    let kv = |fields: &JsonValue, kv: u32| changed(fields, |sealed| sealed.kv = Version::new(kv).expect("version"));
    let bit = |fields: &JsonValue| changed(fields, |sealed| sealed.ct[7] ^= 1);
    for (what, fields) in [("another kv", kv(&batch, 4)), ("one bit of ct changed", bit(&batch))] {
        wrong.push((
            format!("a batch with {what}"),
            "open_live_batch",
            open_input(place(), 3, batch_with(vec![]), fields, seen()),
            "keys.open",
        ));
    }
    for (what, fields) in [
        ("another kv", kv(&snapshot, 5)),
        ("one bit of ct changed", bit(&snapshot)),
    ] {
        wrong.push((
            format!("a snapshot with {what}"),
            "open_live_snapshot",
            open_input(place(), 4, snapshot_with(vec![]), fields, vec![]),
            "keys.open",
        ));
    }
    for (what, fields) in [("another kv", kv(&cursor, 4)), ("one bit of ct changed", bit(&cursor))] {
        wrong.push((
            format!("a cursor message with {what}"),
            "open_live_presence",
            open_input(place(), 3, cursor_head(ACCOUNT_A, &session("A")), fields, newest(3)),
            "keys.open",
        ));
    }
    let suite = fields(&batch.to_json().replacen("tp1", "tp2", 1));
    wrong.push((
        "a batch of another suite".into(),
        "open_live_batch",
        open_input(place(), 3, batch_with(vec![]), suite, seen()),
        "keys.suite",
    ));
    cases.extend(
        wrong
            .into_iter()
            .map(|(name, op, input, code)| refused(&name, op, input, code)),
    );
    cases
}

struct Script {
    chain: LiveChain,
    batches: Vec<JsonValue>,
}

impl Script {
    // Seals a batch on the log as it is now, for `number` or later.
    fn seal(&self, name: &str, account: &str, count: u64, after: u64, mark: bool, kv: u32) -> (JsonValue, JsonValue) {
        let plaintext = if mark { MARK.to_owned() } else { insert_of(40) };
        self.seal_as(name, batch_head(account, account, count, after, mark), &plaintext, kv)
    }

    fn seal_as(&self, name: &str, head: JsonValue, plaintext: &str, kv: u32) -> (JsonValue, JsonValue) {
        let holder = obj(vec![("head", head.clone())]);
        let sealed = self
            .chain
            .seal_batch_with(
                VersionKey::claimed(self.chain.log(), Version::new(kv).expect("version"), &key(kv)),
                &batch_head_of(&mut In::of(&holder)),
                plaintext.as_bytes(),
                draw(&format!("live/log/{name}/nonce")),
            )
            .expect("sealed");
        (head, raw_fields(&sealed))
    }

    fn number(&mut self, what: &str, (head, fields): &(JsonValue, JsonValue)) {
        let number = self.chain.position() + 1;
        let batch = obj(vec![
            ("what", s(what)),
            ("number", n(number)),
            ("head", head.clone()),
            ("fields", fields.clone()),
        ]);
        let mut input = In::of(&batch);
        let (head, sealed) = (batch_head_of(&mut input), sealed_of(&mut input).expect("fields"));
        let (log, keys) = (self.chain.log().clone(), (3..=4).map(key).collect::<Vec<ScopeKey>>());
        let find = |kv: Version| {
            keys.get(kv.get() as usize - 3).map_or(VaultKey::OtherSuite, |key| {
                VaultKey::Held(VersionKey::claimed(&log, kv, key))
            })
        };
        self.chain
            .open_batch(find, number, &head, &sealed)
            .expect("the next number");
        self.batches.push(batch);
    }
}

// An adoption that brings in something else, and the one that is sent after it.
fn adoption_case(name: &str, what: &str, plaintext: &str, mark: bool) -> JsonValue {
    let log = obj(place());
    let three = Version::new(3).expect("version");
    let mut script = Script {
        chain: LiveChain::start(log_of(&mut In::of(&log)), BASE, three).expect("chain(0)"),
        batches: Vec::new(),
    };
    let start = from_json(&script.chain, 3);
    let head = adopting(batch_head(ACCOUNT_M, ACCOUNT_M, 1, 0, mark), 0);
    let first = script.seal_as(&format!("{name}/first"), head, plaintext, 3);
    script.number(what, &first);
    let head = adopting(batch_head(ACCOUNT_A, ACCOUNT_A, 1, 1, false), 1);
    let retry = script.seal_as(&format!("{name}/retry"), head, ADOPTED, 3);
    script.number("the saved text, which names the one before", &retry);
    let mut input = place();
    let key = vec![("kv", n(3)), ("suite", s(SUITE)), ("key_hex", h(key(3).expose()))];
    input.extend([
        ("keys", arr(vec![obj(key)])),
        ("from", start),
        ("batches", arr(script.batches)),
    ]);
    computed(name, "live_log", input)
}

// A mark only inside the seal moves no window, and one only beside it does. The merge counts both as empty.
fn two_marks_case() -> JsonValue {
    let log = obj(place());
    let three = Version::new(3).expect("version");
    let mut script = Script {
        chain: LiveChain::start(log_of(&mut In::of(&log)), BASE, three).expect("chain(0)"),
        batches: Vec::new(),
    };
    let start = from_json(&script.chain, 3);
    let late = script.seal("two marks/late", ACCOUNT_M, 1, 0, false, 3);
    let later = script.seal("two marks/later", ACCOUNT_M, 2, 0, false, 3);
    let inside = script.seal_as(
        "two marks/inside",
        batch_head(ACCOUNT_A, ACCOUNT_A, 1, 0, false),
        MARK,
        3,
    );
    script.number("a mark inside, and none beside it", &inside);
    script.number("written before it", &late);
    let beside = batch_head(ACCOUNT_A, ACCOUNT_A, 2, 2, true);
    let beside = script.seal_as("two marks/beside", beside, &insert_of(40), 3);
    script.number("a mark beside it, and an edit inside", &beside);
    script.number("written before both", &later);
    let mut input = place();
    let key = vec![("kv", n(3)), ("suite", s(SUITE)), ("key_hex", h(key(3).expose()))];
    input.extend([
        ("keys", arr(vec![obj(key)])),
        ("from", start),
        ("batches", arr(script.batches)),
    ]);
    computed("a mark that is one only inside or only beside", "live_log", input)
}

fn repeated_cases() -> Vec<JsonValue> {
    let batch = first_batch("one batch, numbered again and again", &insert_of(40), false);
    [
        ("a batch 500 behind still opens", 501),
        ("a batch 501 behind is empty", 502),
    ]
    .into_iter()
    .map(|(name, times)| {
        let mut input = place();
        input.extend([
            ("base", s(BASE)),
            ("key_hex", h(key(3).expose())),
            ("head", batch_head(ACCOUNT_A, "A", 1, 0, false)),
            ("fields", output(&batch, "fields")),
            ("times", n(times)),
        ]);
        computed(name, "live_repeated", input)
    })
    .collect()
}

fn from_json(chain: &LiveChain, log_kv: u32) -> JsonValue {
    let mut from = sender_json(ACCOUNT_A, &session(ACCOUNT_A));
    from.extend([
        ("number", n(chain.position())),
        ("log_kv", n(u64::from(log_kv))),
        ("chain_hex", h(&chain.chain())),
        ("text", s(BASE)),
    ]);
    obj(from)
}

#[expect(clippy::too_many_lines, reason = "one log, read in several ways")]
fn log_cases() -> Vec<JsonValue> {
    let log = obj(place());
    let log = log_of(&mut In::of(&log));
    let three = Version::new(3).expect("version");
    let mut script = Script {
        chain: LiveChain::start(log, BASE, three).expect("chain(0)"),
        batches: Vec::new(),
    };
    let start = from_json(&script.chain, 3);
    let first = script.seal("first", ACCOUNT_A, 1, 0, false, 3);
    let late = script.seal("late", ACCOUNT_M, 1, 0, false, 3);
    let held_back = script.seal("held back", ACCOUNT_M, 2, 0, false, 4);
    script.number("an edit", &first);
    script.number("another person's, written before they saw it", &late);
    script.number("the first one again: it opens, and the merge leaves it out", &first);
    let (head, body) = &late;
    script.number(
        "the second one under another name",
        &(batch_head(ACCOUNT_A, ACCOUNT_A, 1, 0, false), body.clone()),
    );
    script.number(
        "the second one with a bit changed",
        &(head.clone(), changed(body, |sealed| sealed.ct[0] ^= 1)),
    );
    let old_key = script.seal("old key", ACCOUNT_M, 3, 5, false, 3);
    let mark = script.seal("mark", ACCOUNT_A, 2, 5, true, 4);
    script.number("a mark, the first batch under the new key", &mark);
    let (at_mark, batches_before) = (from_json(&script.chain, 4), script.batches.len());
    script.number("written before the mark, under the new key", &held_back);
    script.number("written before the mark, under the old key", &old_key);
    let next = script.seal("next", ACCOUNT_M, 4, 6, false, 4);
    let kv_down = changed(&next.1, |sealed| sealed.kv = three);
    script.number(
        "under the old key after the new one was used",
        &(next.0.clone(), kv_down),
    );
    script.number("an edit after the mark", &next);
    let other_suite = script.seal("other suite", ACCOUNT_A, 3, 10, false, 5);
    script.number("under version 5, which is of another suite than the log", &other_suite);
    let before_noise = script.seal("before the noise", ACCOUNT_M, 5, 11, false, 4);
    let (head, body) = script.seal("noise", ACCOUNT_A, 4, 11, true, 4);
    let noise = changed(&body, |sealed| sealed.ct[0] ^= 1);
    script.number(
        "a mark that does not open, which moves the window all the same",
        &(head, noise),
    );
    script.number("written before that mark", &before_noise);
    let last = script.seal("last", ACCOUNT_M, 6, 12, false, 4);
    script.number("an edit after that mark", &last);

    let key_json = |kv: u32| {
        obj(vec![
            ("kv", n(u64::from(kv))),
            ("suite", s(SUITE)),
            ("key_hex", h(key(kv).expose())),
        ])
    };
    let five = || obj(vec![("kv", n(5)), ("suite", s("tp2"))]);
    let input = |keys: Vec<JsonValue>, from: &JsonValue, batches: &[JsonValue]| {
        let mut input = place();
        input.extend([
            ("keys", arr(keys)),
            ("from", from.clone()),
            ("batches", arr(batches.to_vec())),
        ]);
        input
    };
    let both = || vec![key_json(3), key_json(4), five()];
    let mut told_otherwise = script.batches.clone();
    told_otherwise.remove(4);
    for (index, batch) in told_otherwise.iter_mut().enumerate() {
        if let JsonValue::Object(members) = batch
            && let Some((_, number)) = members.iter_mut().find(|(name, _)| name == "number")
        {
            *number = n(index as u64 + 1);
        }
    }
    vec![
        computed(
            "a log from its start",
            "live_log",
            input(both(), &start, &script.batches),
        ),
        computed(
            "the same log for someone who joins at the mark, with the same chains",
            "live_log",
            input(vec![key_json(4), five()], &at_mark, &script.batches[batches_before..]),
        ),
        computed(
            "the same log without its fifth batch: what was written after it does not open",
            "live_log",
            input(both(), &start, &told_otherwise),
        ),
        computed(
            "a device that has not got the new key waits at the mark",
            "live_log",
            input(vec![key_json(3)], &start, &script.batches[..batches_before]),
        ),
        adoption_case(
            "an adoption without the hash of a saved text counts, and the text can still be brought in",
            "an edit that says it adopts",
            &insert_of(40),
            false,
        ),
        adoption_case(
            "an adoption that is a mark counts, and the text can still be brought in",
            "a mark that says it adopts",
            MARK,
            true,
        ),
        refused(
            "a snapshot at 0 with another text than its chain",
            "live_log",
            {
                let mut from = sender_json(ACCOUNT_A, &session(ACCOUNT_A));
                from.extend([
                    ("number", n(0)),
                    ("log_kv", n(3)),
                    ("chain_hex", start_hex()),
                    ("text", s("SELECT 1")),
                ]);
                input(both(), &obj(from), &[])
            },
            "keys.forked",
        ),
        refused(
            "a gap in the numbers",
            "live_log",
            input(both(), &start, &script.batches[1..2]),
            "keys.session",
        ),
        two_marks_case(),
    ]
}

fn draft_place() -> Members {
    vec![
        ("origin", s(ORIGIN)),
        ("account", s(ACCOUNT_A)),
        ("vault", s(TEAM_T)),
        ("kind", s("library_query")),
        ("record_id", s(QUERY)),
        ("format", n(1)),
        ("key_hex", h(&draw::<32>("live/draft key"))),
        ("nonce_hex", h(&draw::<12>("live/draft nonce"))),
    ]
}

fn draft_cases() -> Vec<JsonValue> {
    let plaintext = "what a device keeps of its session";
    let sealed = computed("a draft", "live_draft", with(draft_place(), "plaintext", s(plaintext)));
    let JsonValue::String(ct) = output(&sealed, "ct_hex") else {
        panic!("a ciphertext")
    };
    let mut flipped = hex::decode(&ct).expect("hex");
    flipped[0] ^= 1;
    let opening = |place: Members| with(place, "ct_hex", s(&ct));
    let mut cases = vec![
        sealed,
        computed("the draft as it was sealed", "open_live_draft", opening(draft_place())),
    ];
    for (what, name, value) in [
        ("of another server", "origin", s("https://sync.example.net")),
        ("of another account", "account", s(ACCOUNT_M)),
        (
            "of another vault",
            "vault",
            s(&uuid_to_wire(draw_uuid("live/another vault"))),
        ),
        ("of another kind", "kind", s("library_folder")),
        ("of another query", "record_id", s(OTHER_QUERY)),
        ("said to be of another format", "format", n(2)),
        ("under another key", "key_hex", h(&draw::<32>("live/another draft key"))),
        (
            "with another nonce",
            "nonce_hex",
            h(&draw::<12>("live/another draft nonce")),
        ),
        ("with a bit changed", "ct_hex", h(&flipped)),
    ] {
        cases.push(refused(
            &format!("a draft {what}"),
            "open_live_draft",
            with(opening(draft_place()), name, value),
            "keys.open",
        ));
    }
    cases
}

pub(super) fn live() -> JsonValue {
    let with_key = |place: Members| with(place, "key_hex", h(key(3).expose()));
    let with_base = |base: &str| with(place(), "base", s(base));
    file(
        "live",
        "The messages of live editing (ADR 0164, Encryption): the two keys of a log, chain(0) and each step, batches, snapshots and cursor messages with what is authenticated, each field changed alone, whole logs with the verdict on every batch, and what a device keeps of its session.",
        vec![
            (
                "keys",
                arr(vec![
                    computed("the keys of a log", "live_keys", with_key(place())),
                    computed("the presence key with no log", "live_keys", with_key(no_log())),
                ]),
            ),
            (
                "starts",
                arr(vec![
                    computed("chain(0) over a text", "live_start", with_base(BASE)),
                    computed("chain(0) over an empty text", "live_start", with_base("")),
                ]),
            ),
            ("batches", arr(batch_cases())),
            ("snapshots", arr(snapshot_cases())),
            ("presence", arr(presence_cases())),
            ("open", arr(open_cases())),
            ("logs", arr(log_cases())),
            ("window", arr(repeated_cases())),
            ("drafts", arr(draft_cases())),
        ],
    )
}
