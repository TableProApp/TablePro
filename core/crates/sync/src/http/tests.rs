use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tablepro_keys::b64;
use tablepro_keys::encoding::KeyDeviceId;
use tablepro_keys::keys::Ed25519Seed;
use uuid::Uuid;

use super::*;
use crate::api::ids::{ChangeTag, EpochId, IdempotencyKey, KindName};
use crate::api::scopes::{LibraryState, Role};
use crate::api::transport::{AppliedStamp, Change, ChangeOp, ChangeOutcome, DeletedReason, RejectedCode};

const TOKEN: &str = "access-1";
pub(super) const ACCOUNT_TYPEID: &str = "acct_01k8d6wk00f8xsr79e7x052rkk";
const DEVICE: &str = "dev_01k8d6wpggfd68tbhz818p4ww4";
pub(super) const TEAM: &str = "team_01k8d6wk00f8xsr79e7x052aaa";

// What the stub was sent.
#[derive(Debug, Clone)]
pub(super) struct Sent {
    pub(super) method: String,
    pub(super) target: String,
    headers: Vec<(String, String)>,
    pub(super) body: String,
}

impl Sent {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(held, _)| held.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn proof_claims(&self) -> Value {
        let proof = self.header("dpop").expect("a DPoP proof");
        let payload = proof.split('.').nth(1).expect("a payload");
        serde_json::from_slice(&b64::decode(payload).expect("base64url")).expect("claims")
    }
}

type Answer = dyn Fn(usize, &Sent) -> (u16, String, String) + Send + Sync;

// Answers each request with the status, header lines and body `answer` gives for its index and what it sent.
pub(super) fn server(
    answer: impl Fn(usize, &Sent) -> (u16, String, String) + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Sent>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}/v2", listener.local_addr().expect("its address"));
    let log = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&log);
    let answer: Arc<Answer> = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("the request line");
            let mut words = line.split_whitespace();
            let (method, target) = (
                words.next().unwrap_or_default().to_owned(),
                words.next().unwrap_or_default().to_owned(),
            );
            let mut headers = Vec::new();
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).expect("a header");
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().expect("a length");
                    }
                    headers.push((name.trim().to_owned(), value.trim().to_owned()));
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("the body");
            let sent = Sent {
                method,
                target,
                headers,
                body: String::from_utf8_lossy(&body).into_owned(),
            };
            let index = {
                let mut log = kept.lock().expect("the log");
                log.push(sent.clone());
                log.len() - 1
            };
            let (status, extra, body) = answer(index, &sent);
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 {status} Stub\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("the answer");
        }
    });
    (base, log)
}

pub(super) struct Account {
    now: Mutex<SignedIn>,
    pub(super) rejected: AtomicUsize,
    pub(super) removed: Mutex<Vec<String>>,
}

impl Account {
    pub(super) fn at(api: &str) -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new(SignedIn {
                token: SecretString::from(TOKEN),
                of: SignedInAs {
                    api: api.to_owned(),
                    origin: Origin::of_url(api).expect("an origin").as_str().to_owned(),
                    sign_in: "0123456789abcdef".to_owned(),
                    account_id: Some(ACCOUNT_TYPEID.to_owned()),
                    device_id: Some(DEVICE.to_owned()),
                    session_id: Some("session-1".to_owned()),
                },
            }),
            rejected: AtomicUsize::new(0),
            removed: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl SignIn for Account {
    async fn signed_in_as(&self) -> Result<SignedInAs, TransportError> {
        Ok(self.now.lock().expect("the sign-in").of.clone())
    }

    async fn signed_in(&self) -> Result<SignedIn, TransportError> {
        Ok(self.now.lock().expect("the sign-in").clone())
    }

    async fn rejected(&self, _: &SecretString) {
        self.rejected.fetch_add(1, Ordering::SeqCst);
        self.now.lock().expect("the sign-in").token = SecretString::from("access-2");
    }

    async fn device_removed(&self, token: &SecretString) {
        self.removed
            .lock()
            .expect("the removals")
            .push(token.expose_secret().to_owned());
    }
}

pub(super) async fn transport(api: &str) -> (HttpTransport, Arc<Account>) {
    let account = Account::at(api);
    let transport = HttpTransport::open(account.clone(), reqwest::Client::new())
        .await
        .expect("a transport");
    (transport, account)
}

pub(super) fn key() -> DpopKey {
    DpopKey(std::sync::Arc::new(Ed25519Seed::generate().expect("a key")))
}

pub(super) fn ok(body: String) -> (u16, String, String) {
    (200, String::new(), body)
}

pub(super) fn epoch() -> (EpochId, String) {
    let id = EpochId(Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0001));
    (id, wire::epoch_of(id.0))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pull_keeps_each_record_s_field_text_as_the_server_sent_it() {
    let (_, epoch_text) = epoch();
    let page = format!(
        r#"{{"records":[
            {{"kind":"key.account","record_id":"A","version":1,"revision":7,"epoch":"{epoch_text}","change_tag":"t1","deleted":false,"fields":{{"av":1,"av":2}},"updated_at":"2026-11-26T00:00:00Z","taken_at":5,"updated_by":"{ACCOUNT_TYPEID}","updated_device":"{DEVICE}"}},
            {{"kind":"connection","record_id":"B","version":3,"revision":8,"epoch":"{epoch_text}","change_tag":"t2","deleted":true,"deleted_reason":"policy","updated_at":"2026-11-26T00:00:01Z","taken_at":6}}
        ],"cursor":"c2"}}"#
    );
    let (api, log) = server(move |_, _| ok(page.clone()));
    let (transport, _) = transport(&api).await;
    let dsk = key();

    let pulled = transport
        .pull(PullRequest {
            scope: ScopeName::Personal,
            cursor: Some(Cursor::Service("c1".to_owned())),
            limit: Some(100),
            proof: Proof::Dpop(dsk),
        })
        .await
        .expect("a page");

    let sent = log.lock().unwrap()[0].clone();
    let claims = sent.proof_claims();
    assert_eq!(sent.method, "GET");
    assert_eq!(sent.target, "/v2/sync/scopes/personal/changes?cursor=c1&limit=100");
    assert_eq!(sent.header("authorization"), Some("Bearer access-1"));
    assert_eq!(sent.header("tablepro-sealed-records"), Some("1"));
    assert_eq!(sent.header("tablepro-sealed-library"), Some("1"));
    assert_eq!(sent.header("tablepro-key-suites"), Some("tp1"));
    assert_eq!(claims["htm"], "GET");
    assert_eq!(claims["htu"], format!("{api}/sync/scopes/personal/changes"));
    assert_eq!(claims["ath"], b64::encode(&Sha256::digest(TOKEN.as_bytes())));
    assert_eq!(pulled.records[0].fields_json.as_deref(), Some(r#"{"av":1,"av":2}"#));
    assert_eq!(pulled.records[0].tag, ChangeTag::Service("t1".to_owned()));
    let meta = pulled.records[0].service.clone().unwrap();
    assert_eq!((meta.version, meta.revision, meta.taken_at_us), (1, 7, 5));
    assert_eq!(meta.updated_device, Some(DeviceRowId(DEVICE.to_owned())));
    assert_eq!(pulled.records[1].deleted, Some(DeletedReason::Policy));
    assert_eq!(pulled.records[1].fields, None);
    assert_eq!(pulled.cursor, Some(Cursor::Service("c2".to_owned())));
    assert!(!pulled.caught_up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_page_is_caught_up_and_a_team_read_carries_no_proof() {
    let (api, log) = server(|_, _| ok(r#"{"records":[],"cursor":"c9"}"#.to_owned()));
    let (transport, _) = transport(&api).await;
    let team = ScopeName::parse(TEAM).unwrap();

    let pulled = transport
        .pull(PullRequest {
            scope: team,
            cursor: None,
            limit: None,
            proof: Proof::None,
        })
        .await
        .expect("a page");

    assert!(pulled.caught_up);
    let sent = log.lock().unwrap()[0].clone();
    assert_eq!(sent.target, format!("/v2/sync/scopes/{TEAM}/changes"));
    assert_eq!(sent.header("dpop"), None);
    assert_eq!(sent.header("tablepro-sealed-records"), Some("1"));
    assert_eq!(sent.header("tablepro-sealed-library"), Some("1"));
    assert_eq!(sent.header("tablepro-key-suites"), Some("tp1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_push_names_its_epoch_key_and_bases_and_reads_each_outcome_in_order() {
    let (epoch_id, epoch_text) = epoch();
    let answer = format!(
        r#"{{"outcomes":[
            {{"kind":"connection","record_id":"A","status":"applied","change_tag":"t9","version":4,"revision":12}},
            {{"kind":"connection","record_id":"B","status":"conflict","stored":{{"change_tag":"t3","version":2,"revision":10,"epoch":"{epoch_text}","deleted":false}}}},
            {{"kind":"connection","record_id":"C","status":"rejected","code":"too_large"}}
        ]}}"#
    );
    let (api, log) = server(move |_, _| ok(answer.clone()));
    let (transport, _) = transport(&api).await;
    let patch: Value = serde_json::from_str(r#"{"name":"db"}"#).unwrap();
    let write = |id: &str, base: Option<&str>| Change {
        kind: KindName::parse("connection").unwrap(),
        record_id: id.to_owned(),
        base: base.map(|tag| ChangeTag::Service(tag.to_owned())),
        op: ChangeOp::Write {
            fields: patch.clone(),
            patch: patch.clone(),
        },
        keep_replaced: false,
    };
    let changes = vec![
        write("A", None),
        write("B", Some("t1")),
        Change {
            op: ChangeOp::Delete,
            ..write("C", Some("t2"))
        },
    ];

    let answered = transport
        .push(PushBatch {
            scope: ScopeName::Personal,
            epoch: Some(epoch_id),
            idempotency_key: Some(IdempotencyKey::parse("6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44").unwrap()),
            changes,
            proof: Proof::Dpop(key()),
        })
        .await
        .expect("an answer");

    let sent = log.lock().unwrap()[0].clone();
    let body: Value = serde_json::from_str(&sent.body).unwrap();
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.header("tablepro-sealed-records"), Some("1"));
    assert_eq!(sent.header("tablepro-sealed-library"), Some("1"));
    assert_eq!(sent.header("tablepro-key-suites"), Some("tp1"));
    assert_eq!(
        sent.header("idempotency-key"),
        Some("6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44")
    );
    assert_eq!(body["epoch"], epoch_text);
    assert_eq!(body["changes"][0].get("base_tag"), None);
    assert_eq!(body["changes"][1]["base_tag"], "t1");
    assert_eq!(body["changes"][1]["patch"]["name"], "db");
    assert_eq!(body["changes"][1].get("convert"), None);
    assert_eq!(body["changes"][2]["op"], "delete");
    assert_eq!(body["changes"][2].get("patch"), None);
    assert_eq!(
        answered.outcomes[0],
        ChangeOutcome::Applied {
            tag: Some(ChangeTag::Service("t9".to_owned())),
            service: Some(AppliedStamp {
                version: 4,
                revision: 12
            }),
        }
    );
    assert!(
        matches!(&answered.outcomes[1], ChangeOutcome::Conflict { stored: Some(stored) }
            if stored.tag == ChangeTag::Service("t3".to_owned()) && !stored.tombstone),
        "{:?}",
        answered.outcomes[1]
    );
    assert_eq!(
        answered.outcomes[2],
        ChangeOutcome::Rejected {
            code: RejectedCode::TooLarge
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_made_each_vault_reads_and_an_odd_entry_costs_only_its_own_vault() {
    let (team, first, second) = (
        TeamId(Uuid::from_u128(7)),
        TeamId(Uuid::from_u128(8)),
        TeamId(Uuid::from_u128(9)),
    );
    let id = |vault| ScopeName::Team(vault).wire();
    let vaults = |creator: &str| {
        format!(
            r#"{{"vaults":[{{"id":"{}","name":"Main","people":[],"has_key":true}},
                {{"id":"{}","name":"Billing"{creator}}}],"limits":{{"vaults":50}}}}"#,
            id(first),
            id(second)
        )
    };
    let answers = [
        vaults(&format!(r#","creator":"{ACCOUNT_TYPEID}""#)),
        vaults(r#","creator":null"#),
        vaults(r#","creator":"somebody""#),
        format!(
            r#"{{"vaults":[7,{{"id":"somewhere"}},{{"name":"Lost"}},{{"id":"{}","creator":"{ACCOUNT_TYPEID}"}}]}}"#,
            id(second)
        ),
        "{}".to_owned(),
    ];
    let (api, log) = server(move |index, _| ok(answers[index].clone()));
    let (transport, _) = transport(&api).await;

    let creator = VaultMaker::Account(wire::account(ACCOUNT_TYPEID).unwrap());
    let named = transport.vault_makers(team).await.unwrap();
    let gone = transport.vault_makers(team).await.unwrap();
    let odd = transport.vault_makers(team).await.unwrap();
    let broken = transport.vault_makers(team).await.unwrap();
    let empty = transport.vault_makers(team).await;

    assert_eq!(named, [(first, VaultMaker::Gone), (second, creator)]);
    assert_eq!(gone, [(first, VaultMaker::Gone), (second, VaultMaker::Gone)]);
    assert_eq!(odd, [(first, VaultMaker::Gone), (second, VaultMaker::Unread)]);
    assert_eq!(broken, [(second, creator)]);
    assert!(empty.is_err(), "{empty:?}");
    let log = log.lock().unwrap();
    assert_eq!(
        (log[0].method.as_str(), log[0].target.as_str()),
        ("GET", format!("/v2/sync/teams/{}/vaults", id(team)).as_str())
    );
    assert_eq!(log[0].header("tablepro-sealed-library"), Some("1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_call_on_a_vault_goes_where_the_server_takes_it() {
    let (team, vault) = (TeamId(Uuid::from_u128(1)), TeamId(Uuid::from_u128(2)));
    let id = |team| ScopeName::Team(team).wire();
    let one = format!(
        r#"{{"id":"{}","team":"{}","name":"Payments","role":"admin","people":[
            {{"account":"{ACCOUNT_TYPEID}","role":"viewer","has_seat":true,"has_keys":false}}],
            "creator":"{ACCOUNT_TYPEID}","has_key":false,"unused":true}}"#,
        id(vault),
        id(team)
    );
    let list = |more: &str| format!(r#"{{"vaults":[{one}],"limits":{{"vaults":20,"key_holders":500}}{more}}}"#);
    let answers = [
        list(r#","creation_open":false"#),
        list(""),
        one.clone(),
        one.clone(),
        one.clone(),
        String::new(),
        String::new(),
        String::new(),
    ];
    let (api, log) = server(move |index, _| ok(answers[index].clone()));
    let (transport, _) = transport(&api).await;
    let account = wire::account(ACCOUNT_TYPEID).unwrap();

    let closed = transport.vaults(team).await.unwrap();
    let older = transport.vaults(team).await.unwrap();
    let made = transport
        .create_vault(team, "Payments".to_owned(), IdempotencyKey::parse("k").unwrap(), key())
        .await
        .unwrap();
    transport
        .rename_vault(vault, "A \"b\"".to_owned(), key())
        .await
        .unwrap();
    transport
        .put_vault_person(vault, account, Role::Editor, key())
        .await
        .unwrap();
    for proof in [Proof::Dpop(key()), Proof::None] {
        transport.remove_vault_person(vault, account, proof).await.unwrap();
    }
    transport.delete_vault(vault, key()).await.unwrap();

    assert_eq!((closed.limit, closed.creation_open), (Some(20), Some(false)));
    assert_eq!(older.creation_open, None);
    assert_eq!(older.vaults, std::slice::from_ref(&made));
    assert_eq!(made.role, Some(Role::Admin));
    assert_eq!((made.people[0].role, made.people[0].has_seat), (Role::Member, true));
    assert_eq!((made.maker, made.unused), (VaultMaker::Account(account), true));
    let log = log.lock().unwrap();
    let person = format!("/v2/sync/vaults/{}/people/{ACCOUNT_TYPEID}", id(vault));
    let calls: Vec<(&str, &str)> = log[2..]
        .iter()
        .map(|sent| (sent.method.as_str(), sent.target.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("POST", format!("/v2/sync/teams/{}/vaults", id(team)).as_str()),
            ("PATCH", format!("/v2/sync/vaults/{}", id(vault)).as_str()),
            ("PUT", person.as_str()),
            ("DELETE", person.as_str()),
            ("DELETE", person.as_str()),
            ("DELETE", format!("/v2/sync/vaults/{}", id(vault)).as_str()),
        ]
    );
    assert_eq!(log[2].header("idempotency-key"), Some("k"));
    assert_eq!(log[3].body, r#"{"name":"A \"b\""}"#);
    assert_eq!(log[4].body, r#"{"role":"editor"}"#);
    assert!(log[5].header("dpop").is_some());
    assert!(log[6].header("dpop").is_none());
}

// 0161. A copy whose writer is gone, or named in a way this version doesn't know, still reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_item_s_versions_are_read_and_cleared_where_the_server_keeps_them() {
    let vault = TeamId(Uuid::from_u128(2));
    let answer = format!(
        r#"{{"versions":[
            {{"version":9,"updated_at":"2026-12-29T10:00:00.5Z","updated_by":"{ACCOUNT_TYPEID}",
              "updated_by_name":"Ana","updated_device":"dev_1","fields":{{"kv":1}}}},
            {{"version":4,"updated_at":"2026-12-28T10:00:00Z","updated_by":"someone","fields":{{}}}}]}}"#
    );
    let answers = [
        answer,
        String::new(),
        r#"{"versions":[{"version":-1}]}"#.to_owned(),
        String::new(),
    ];
    let (api, log) = server(move |index, _| ok(answers[index].clone()));
    let (transport, _) = transport(&api).await;

    let copies = transport
        .record_versions(vault, Kind::LibraryQuery, "a/b?é-1".to_owned())
        .await
        .unwrap();
    transport
        .clear_record_versions(vault, Kind::LibraryFolder, "F1".to_owned(), key())
        .await
        .unwrap();
    let malformed = transport
        .record_versions(vault, Kind::LibraryQuery, "Q1".to_owned())
        .await;
    transport.clear_vault_versions(vault, key()).await.unwrap();

    assert_eq!((copies[0].version, copies[0].written_at_ms), (9, 1_798_538_400_500));
    assert_eq!(copies[0].writer, wire::account(ACCOUNT_TYPEID));
    assert_eq!(copies[0].writer_name.as_deref(), Some("Ana"));
    assert_eq!(copies[0].device.as_ref().unwrap().0, "dev_1");
    assert_eq!((copies[1].writer, copies[1].device.clone()), (None, None));
    assert!(matches!(malformed.unwrap_err(), TransportError::Server { code, .. } if code == "malformed_answer"));
    let log = log.lock().unwrap();
    let records = format!("/v2/sync/scopes/{}/records", ScopeName::Team(vault).wire());
    assert_eq!(log[0].method, "GET");
    assert_eq!(
        log[0].target,
        format!("{records}/library_query/a%2Fb%3F%C3%A9-1/versions")
    );
    assert!(log[0].header("dpop").is_none());
    assert_eq!(log[1].method, "DELETE");
    assert_eq!(log[1].target, format!("{records}/library_folder/F1/versions"));
    assert!(log[1].header("dpop").is_some());
    assert_eq!(log[3].method, "DELETE");
    assert_eq!(
        log[3].target,
        format!("/v2/sync/scopes/{}/versions", ScopeName::Team(vault).wire())
    );
    assert!(log[3].header("dpop").is_some());
}

// 0152, Turning it on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_team_s_encryption_reads_starts_and_converts_as_the_server_words_it() {
    let team = TeamId(Uuid::from_u128(7));
    let path = format!("/v2/sync/scopes/{}/library", ScopeName::Team(team).wire());
    let (api, log) = server(move |index, _| match index {
        0 => ok(format!(
            r#"{{"state":"off","unsealed":2,"blockers":["rotation_due","later"],"people":[{{"account":"{ACCOUNT_TYPEID}",
                "reasons":["old_app"],"devices":[{{"device":"{DEVICE}","name":"Mac","platform":"macos","app_version":"0.88.0",
                "last_seen_at":"1970-01-01T00:00:02Z"}}]}}]}}"#
        )),
        1 => ok(r#"{"state":"sealing","sealed_from":1234}"#.to_owned()),
        2 => ok(r#"{"state":"sealing","sealed_from":1234,"unsealed":2,"blockers":[],"people":[]}"#.to_owned()),
        3 => ok(r#"{"state":"sealed"}"#.to_owned()),
        4 => (
            409,
            String::new(),
            r#"{"type":"about:blank","title":"Not ready","status":409,"code":"library_not_ready"}"#.to_owned(),
        ),
        5 => ok(r#"{"state":"sealing","sealed_from":-1}"#.to_owned()),
        _ => ok(
            r#"{"outcomes":[{"kind":"library_query","record_id":"A","status":"applied","change_tag":"t"}]}"#.to_owned(),
        ),
    });
    let (transport, _) = transport(&api).await;
    let marker: Value = serde_json::from_str(r#"{"suite": "tp1", "kv": 3, "nonce": "n", "ct": "c"}"#).unwrap();

    let off = transport.library(team, key()).await.unwrap();
    let person = off.people[0].account;
    let started = transport.seal_library(team, marker.clone(), vec![person], key()).await;
    let sealing = transport.library(team, key()).await.unwrap();
    let sealed = transport.seal_library(team, marker.clone(), Vec::new(), key()).await;
    let refused = transport.seal_library(team, marker.clone(), Vec::new(), key()).await;
    let below = transport.library(team, key()).await;
    let convert = Change {
        kind: KindName::parse("library_query").unwrap(),
        record_id: "A".to_owned(),
        base: Some(ChangeTag::Service("t0".to_owned())),
        op: ChangeOp::Convert { fields: marker.clone() },
        keep_replaced: false,
    };
    transport
        .push(PushBatch {
            scope: ScopeName::Team(team),
            epoch: Some(epoch().0),
            idempotency_key: Some(IdempotencyKey::parse("6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44").unwrap()),
            changes: vec![convert],
            proof: Proof::Dpop(key()),
        })
        .await
        .unwrap();

    let seal = |state, sealed_from| crate::api::transport::LibrarySeal { state, sealed_from };
    assert_eq!((off.seal, off.unsealed), (seal(LibraryState::Off, None), 2));
    assert_eq!(off.blockers, ["rotation_due", "later"]);
    assert_eq!(off.people[0].reasons, ["old_app"]);
    assert_eq!(off.people[0].devices[0].app_version.as_deref(), Some("0.88.0"));
    assert_eq!(off.people[0].devices[0].last_seen_ms, Some(2_000));
    assert_eq!(started, Ok(seal(LibraryState::Sealing, Some(1234))));
    assert_eq!(sealing.seal, seal(LibraryState::Sealing, Some(1234)));
    assert_eq!(sealed, Ok(seal(LibraryState::Sealed, None)));
    assert!(
        matches!(&refused, Err(TransportError::Server { status: 409, code, .. }) if code == "library_not_ready"),
        "{refused:?}"
    );
    assert!(below.is_err(), "{below:?}");

    let log = log.lock().unwrap();
    assert_eq!((log[0].method.as_str(), &log[0].target), ("GET", &path));
    assert_eq!(
        (log[1].method.as_str(), &log[1].target),
        ("POST", &format!("{path}/seal"))
    );
    for sent in log.iter() {
        assert!(sent.header("dpop").is_some());
        assert_eq!(sent.header("tablepro-sealed-library"), Some("1"));
        assert_eq!(sent.header("tablepro-key-suites"), Some("tp1"));
    }
    let start: Value = serde_json::from_str(&log[1].body).unwrap();
    assert_eq!(start["marker"], marker);
    assert_eq!(start["acknowledged"], serde_json::json!([ACCOUNT_TYPEID]));
    let push: Value = serde_json::from_str(&log[6].body).unwrap();
    assert_eq!(push["changes"][0]["convert"], true);
    assert_eq!(push["changes"][0]["op"], "patch");
    assert_eq!(push["changes"][0]["patch"], marker);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_does_not_pair_with_what_was_sent_is_refused() {
    let (epoch_id, _) = epoch();
    let (api, _) = server(|_, _| ok(r#"{"outcomes":[]}"#.to_owned()));
    let (transport, _) = transport(&api).await;

    let answered = transport
        .push(PushBatch {
            scope: ScopeName::Personal,
            epoch: Some(epoch_id),
            idempotency_key: Some(IdempotencyKey::parse("k").unwrap()),
            changes: vec![Change {
                kind: KindName::parse("connection").unwrap(),
                record_id: "A".to_owned(),
                base: None,
                op: ChangeOp::Delete,
                keep_replaced: false,
            }],
            proof: Proof::None,
        })
        .await;

    assert!(
        matches!(&answered, Err(TransportError::Server { code, .. }) if code == "malformed_answer"),
        "{answered:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_s_nonce_is_taken_once_and_carried_by_the_retried_proof() {
    let (api, log) = server(|index, _| match index {
        0 => (
            401,
            "www-authenticate: DPoP error=\"use_dpop_nonce\"\r\ndpop-nonce: n-1\r\n".to_owned(),
            r#"{"type":"about:blank","title":"Nonce","status":401,"code":"use_dpop_nonce"}"#.to_owned(),
        ),
        _ => (204, String::new(), String::new()),
    });
    let (transport, _) = transport(&api).await;

    transport.revoke_key_device(key()).await.expect("revoked");

    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].proof_claims().get("nonce"), None);
    assert_eq!(sent[1].proof_claims()["nonce"], "n-1");
    assert_eq!(sent[1].target, "/v2/sync/key-device");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_token_is_refreshed_once_and_a_second_refusal_ends_the_sign_in_s_calls() {
    let (api, log) = server(|_, _| {
        (
            401,
            "www-authenticate: Bearer error=\"invalid_token\"\r\n".to_owned(),
            r#"{"type":"about:blank","title":"Unauthorized","status":401,"code":"unauthorized"}"#.to_owned(),
        )
    });
    let (transport, account) = transport(&api).await;

    let answered = transport.scopes(None, Proof::None).await;

    let sent = log.lock().unwrap().clone();
    assert_eq!(answered, Err(TransportError::SignedOut));
    assert_eq!(account.rejected.load(Ordering::SeqCst), 1);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].header("authorization"), Some("Bearer access-2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_after_the_sign_in_changed_is_refused_and_never_sent() {
    let (api, log) = server(|_, _| ok(r#"{"records":[]}"#.to_owned()));
    let (transport, account) = transport(&api).await;
    account.now.lock().unwrap().of.session_id = Some("session-2".to_owned());

    let answered = transport
        .pull(PullRequest {
            scope: ScopeName::Personal,
            cursor: None,
            limit: None,
            proof: Proof::None,
        })
        .await;

    assert_eq!(answered, Err(TransportError::SignedOut));
    assert!(log.lock().unwrap().is_empty());
}

// An account whose server is out of reach: it knows the sign-in it holds, and every bearer fails as the network does.
struct OutOfReach(SignedInAs);

#[async_trait]
impl SignIn for OutOfReach {
    async fn signed_in_as(&self) -> Result<SignedInAs, TransportError> {
        Ok(self.0.clone())
    }

    async fn signed_in(&self) -> Result<SignedIn, TransportError> {
        Err(TransportError::Network {
            detail: "connection timed out".to_owned(),
        })
    }

    async fn rejected(&self, _: &SecretString) {}

    async fn device_removed(&self, _: &SecretString) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_transport_opens_with_the_server_out_of_reach_and_its_calls_fail_as_the_network_does() {
    let (api, log) = server(|_, _| ok(r#"{"records":[]}"#.to_owned()));
    let held = Account::at(&api).now.lock().unwrap().of.clone();

    let transport = HttpTransport::open(Arc::new(OutOfReach(held.clone())), reqwest::Client::new())
        .await
        .expect("a transport");
    let answered = transport.scopes(None, Proof::None).await;

    assert_eq!(transport.binding().device_row.0, DEVICE);
    assert!(transport.binding().holds(&held));
    assert!(matches!(answered, Err(TransportError::Network { .. })), "{answered:?}");
    assert!(log.lock().unwrap().is_empty());
}

// Takes each connection and never answers, as a paused container behind a published port does.
fn black_hole() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v2", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().flatten() {
            held.push(stream);
        }
    });
    base
}

// E2E F21: a paused server held each pass for the client's whole request timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scopes_body_of_a_server_that_never_answers_fails_as_the_network_within_the_answer_window() {
    let (transport, _) = transport(&black_hole()).await;
    let transport = transport.answering_within(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();

    let answered = transport.scopes(None, Proof::None).await;

    assert!(matches!(answered, Err(TransportError::Network { .. })), "{answered:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

// Answers each request with its status line, headers and the first bytes of a longer body, then holds the
// connection open and sends nothing more, as a link that stalls partway does.
fn stalling() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v2", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 Stub\r\ncontent-type: application/json\r\ncontent-length: 4096\r\n\r\n{{\"records\":["
            )
            .unwrap();
            stream.flush().unwrap();
            held.push(stream);
        }
    });
    base
}

fn page_request() -> PullRequest {
    PullRequest {
        scope: ScopeName::Personal,
        cursor: None,
        limit: None,
        proof: Proof::None,
    }
}

fn budget(within: std::time::Duration) -> TransferBudget {
    TransferBudget {
        page_first_byte: within,
        push_first_byte: within,
        idle_read: within,
        deadline: std::time::Duration::from_secs(600),
    }
}

// A page fails once its answer stops moving for the idle read, not when it has taken longer than the client's
// whole-call timeout, which a slow link passes on a page that is still arriving (R3 6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_runs_past_the_client_s_whole_call_timeout_and_fails_only_when_it_stalls() {
    let account = Account::at(&stalling());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(200))
        .build()
        .unwrap();
    let transport = HttpTransport::open(account, client)
        .await
        .unwrap()
        .transferring_within(budget(std::time::Duration::from_secs(1)));

    let pulled = transport.pull(page_request()).await;

    let Err(TransportError::Network { detail }) = pulled else {
        panic!("{pulled:?}");
    };
    assert!(detail.contains("the answer stopped"), "{detail}");
}

// A page whose answer never starts fails within its first-byte time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_whose_answer_never_starts_fails_as_the_network_within_its_first_byte_time() {
    let (transport, _) = transport(&black_hole()).await;
    let transport = transport.transferring_within(budget(std::time::Duration::from_millis(300)));
    let started = std::time::Instant::now();

    let pulled = transport.pull(page_request()).await;

    assert!(matches!(pulled, Err(TransportError::Network { .. })), "{pulled:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_with_no_device_row_opens_no_transport() {
    let account = Account::at("http://127.0.0.1:1/v2");
    account.now.lock().unwrap().of.device_id = None;

    let opened = HttpTransport::open(account, reqwest::Client::new()).await;

    assert!(matches!(opened, Err(TransportError::SignedOut)), "{opened:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scopes_body_reads_with_its_etag_and_an_unchanged_one_answers_304() {
    let (_, epoch_text) = epoch();
    let body = format!(
        r#"{{"epoch":"{epoch_text}","scopes":[
            {{"id":"personal","type":"personal","role":"owner","horizon":3,"epochs":[{{"id":"{epoch_text}","kept_revision":0}}],"writable":true,"policies":{{}},"quota":null,"approved":true}},
            {{"id":"{TEAM}","type":"team","team":"{TEAM}","role":"admin","horizon":9,"epochs":[],"writable":true,"policies":{{"password_sync":false}},"quota":null,"rotation_due":true,
              "members":[{{"account":"{ACCOUNT_TYPEID}","role":"owner"}},{{"account":"{ACCOUNT_TYPEID}","role":"steward"}}],
              "stopped":[{{"account":"{ACCOUNT_TYPEID}","device":"{DEVICE}","version":2}}]}},
            {{"id":"archive","type":"archive","role":"owner","horizon":0,"epochs":[],"writable":false,"policies":{{}},"quota":null}}
        ],"limits":{{"record_bytes":1048576,"body_bytes":4194304,"push_changes":500,"change_set_changes":10000,"page_records":500,"page_bytes":4194304,"json_depth":32,"team_key_holders":5000}},
        "server_version":"0.3.0","capabilities":[],"idempotency_retention":86400,"poll_interval":60}}"#
    );
    let (api, log) = server(move |index, sent| match (index, sent.header("if-none-match")) {
        (0, None) => (200, "etag: \"e1\"\r\n".to_owned(), body.clone()),
        _ => (304, "etag: \"e1\"\r\n".to_owned(), String::new()),
    });
    let (transport, _) = transport(&api).await;

    let first = transport.scopes(None, Proof::Dpop(key())).await.expect("a body");
    let second = transport
        .scopes(Some("\"e1\"".to_owned()), Proof::None)
        .await
        .expect("an idle poll");

    let ScopesAnswer::Body { body, etag, .. } = first else {
        panic!("no body");
    };
    assert_eq!(etag, "\"e1\"");
    assert_eq!(body.scopes.len(), 2, "the scope this build cannot name is left out");
    assert_eq!(body.scopes[0].role, None);
    assert_eq!(body.scopes[0].approved, Some(true));
    let team = &body.scopes[1];
    assert_eq!(team.role, Some(Role::Admin));
    assert!(team.rotation_due);
    assert_eq!(
        team.members[1].role,
        Role::Member,
        "a role this build does not know grants a member's"
    );
    assert_eq!(team.stopped[0].version.get(), 2);
    assert_eq!(team.policies.password_sync, Some(false));
    assert_eq!(body.poll_interval_secs, 60);
    assert_eq!(second, ScopesAnswer::NotModified);
    assert_eq!(log.lock().unwrap()[1].header("if-none-match"), Some("\"e1\""));
}

// 0152, States: a team with no member is one the server does not say it of, and a state from a newer server never reads as
// one that takes unsealed items.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_team_s_library_state_reads_and_one_this_build_does_not_know_reads_as_sealing() {
    use crate::api::scopes::{LibraryInfo, LibraryState};
    let (_, epoch_text) = epoch();
    let members = [
        "",
        r#""library":{"state":"off","required_after":"2027-03-01T00:00:00Z"},"#,
        r#""library":{"state":"sealing"},"#,
        r#""library":{"state":"sealed"},"#,
        r#""library":{"state":"archived"},"#,
    ];
    let scopes: Vec<String> = members
        .iter()
        .enumerate()
        .map(|(index, library)| {
            let id = crate::api::ids::typeid("team_", Uuid::from_u128(index as u128 + 1));
            format!(
                r#"{{"id":"{id}","type":"team","team":"{id}","role":"admin",{library}"horizon":9,"epochs":[],"writable":true,"policies":{{}},"quota":null,"rotation_due":false,"members":[],"stopped":[]}}"#
            )
        })
        .collect();
    let body = format!(
        r#"{{"epoch":"{epoch_text}","scopes":[{}],"limits":{{"record_bytes":1048576,"body_bytes":4194304,"push_changes":500,"change_set_changes":10000,"page_records":500,"page_bytes":4194304,"json_depth":32,"team_key_holders":5000}},
        "server_version":"0.3.0","capabilities":["sealed_library"],"idempotency_retention":86400,"poll_interval":60}}"#,
        scopes.join(",")
    );
    let (api, _) = server(move |_, _| (200, "etag: \"e1\"\r\n".to_owned(), body.clone()));
    let (transport, _) = transport(&api).await;

    let ScopesAnswer::Body { body, .. } = transport.scopes(None, Proof::Dpop(key())).await.expect("a body") else {
        panic!("no body");
    };

    assert!(body.lists("sealed_library"));
    let state = |state, required_after: Option<&str>| {
        Some(LibraryInfo {
            state,
            required_after: required_after.map(str::to_owned),
        })
    };
    let read: Vec<_> = body.scopes.into_iter().map(|scope| scope.library).collect();
    assert_eq!(
        read,
        [
            None,
            state(LibraryState::Off, Some("2027-03-01T00:00:00Z")),
            state(LibraryState::Sealing, None),
            state(LibraryState::Sealed, None),
            state(LibraryState::Sealing, None),
        ]
    );
}

// 0152, Several scopes of one team: an odd value reads as a missing one and never costs the body.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scope_s_owning_team_and_name_read_and_an_odd_one_reads_as_missing() {
    let (_, epoch_text) = epoch();
    let owner = TeamId(Uuid::from_u128(1));
    let owner_id = ScopeName::Team(owner).wire();
    let long = "a".repeat(201);
    let cases = [
        (String::new(), None, None),
        (r#""team":"{id}","#.to_owned(), None, None),
        (
            r#""team":"{id}","name":"Team Library","#.to_owned(),
            None,
            Some("Team Library"),
        ),
        (
            format!(r#""team":"{owner_id}","name":" Finance ","#),
            Some(owner),
            Some("Finance"),
        ),
        (format!(r#""team":"{owner_id}","#), Some(owner), None),
        (r#""team":7,"name":7,"#.to_owned(), None, None),
        (r#""team":null,"name":null,"#.to_owned(), None, None),
        (r#""team":{"id":"x"},"name":["x"],"#.to_owned(), None, None),
        (r#""team":"","name":"","#.to_owned(), None, None),
        (r#""team":"personal","name":"  ","#.to_owned(), None, None),
        (r#""team":"team_zzz","name":"a\nb","#.to_owned(), None, None),
        (format!(r#""name":"{long}","#), None, None),
    ];
    let scopes: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(index, (members, ..))| {
            let id = crate::api::ids::typeid("team_", Uuid::from_u128(index as u128 + 2));
            let members = members.replace("{id}", &id);
            format!(
                r#"{{"id":"{id}","type":"team",{members}"role":"admin","horizon":9,"epochs":[],"writable":true,"policies":{{}},"quota":null}}"#
            )
        })
        .collect();
    let body = format!(
        r#"{{"epoch":"{epoch_text}","scopes":[{{"id":"personal","type":"personal","team":"{owner_id}","name":"Mine","role":"owner","horizon":3,"epochs":[],"writable":true,"policies":{{}},"quota":null}},{}],"limits":{{"record_bytes":1048576,"body_bytes":4194304,"push_changes":500,"change_set_changes":10000,"page_records":500,"page_bytes":4194304,"json_depth":32,"team_key_holders":5000}},
        "server_version":"0.3.0","capabilities":[],"idempotency_retention":86400,"poll_interval":60}}"#,
        scopes.join(",")
    );
    let (api, _) = server(move |_, _| (200, "etag: \"e1\"\r\n".to_owned(), body.clone()));
    let (transport, _) = transport(&api).await;

    let ScopesAnswer::Body { body, .. } = transport.scopes(None, Proof::Dpop(key())).await.expect("a body") else {
        panic!("no body");
    };

    let read: Vec<_> = body
        .scopes
        .iter()
        .map(|scope| (scope.team, scope.name.as_deref()))
        .collect();
    let expected: Vec<_> = std::iter::once((None, None))
        .chain(cases.iter().map(|(_, team, name)| (*team, *name)))
        .collect();
    assert_eq!(read, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_up_challenge_and_the_whole_request_refusals_read_as_their_errors() {
    let (api, _) = server(|index, _| match index {
        0 => (
            401,
            "www-authenticate: Bearer error=\"insufficient_user_authentication\", acr_values=\"passkey otp\"\r\n"
                .to_owned(),
            r#"{"type":"about:blank","title":"Step up","status":401,"code":"step_up_required"}"#.to_owned(),
        ),
        1 => (
            403,
            String::new(),
            r#"{"type":"about:blank","title":"Removed","status":403,"code":"device_removed"}"#.to_owned(),
        ),
        _ => (404, String::new(), String::new()),
    });
    let (transport, account) = transport(&api).await;
    let device = DeviceRowId(DEVICE.to_owned());

    let step_up = transport.remove_device_row(device.clone(), None, key()).await;
    let removed = transport
        .report_stopped(TeamId(Uuid::from_u128(1)), Version::new(2).unwrap(), key())
        .await;
    let too_old = transport.scopes(None, Proof::None).await;
    let refused_path = transport
        .remove_device_row(DeviceRowId("../admin".to_owned()), None, key())
        .await;

    assert_eq!(
        step_up,
        Err(TransportError::StepUpRequired(crate::api::transport::StepUpChallenge {
            acr_values: vec!["passkey".to_owned(), "otp".to_owned()],
            max_age_secs: 300,
        }))
    );
    assert_eq!(removed, Err(TransportError::DeviceRemoved));
    assert_eq!(too_old, Err(TransportError::ServerTooOld));
    assert_eq!(refused_path, Err(TransportError::ValidationFailed));
    // E2E F33: only the removal ends the sign-in, under the token it answered.
    assert_eq!(*account.removed.lock().unwrap(), vec![TOKEN.to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bearer_and_the_proof_never_show_in_a_request_s_debug_text() {
    let (transport, _) = transport("http://127.0.0.1:1/v2").await;
    let dsk = key();
    let call = Call {
        method: Method::GET,
        path: "/sync/scopes".to_owned(),
        query: Vec::new(),
        headers: Vec::new(),
        body: None,
        proof: Some(&dsk),
        transfer: None,
    };

    let request = transport
        .request(&call, &SecretString::from(TOKEN))
        .unwrap()
        .build()
        .unwrap();
    let text = format!("{request:?} {:?}", request.headers());

    assert!(request.headers().contains_key("dpop"));
    assert!(!text.contains(TOKEN), "{text}");
    assert!(!text.contains("eyJ"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_past_its_cap_is_refused_with_no_status_the_scheduler_retries() {
    let large = format!("{{\"padding\":\"{}\"}}", "x".repeat(ANSWER_BYTES));
    let (api, _) = server(move |_, _| (503, String::new(), large.clone()));
    let (transport, _) = transport(&api).await;

    let answered = transport.revoke_key_device(key()).await;

    assert_eq!(
        answered,
        Err(TransportError::Server {
            status: 0,
            code: "answer_too_large".to_owned(),
            retry_after_ms: None,
        })
    );
}

// The review of a removal reads every page of the account's rows, and keeps only those that hold a key device.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rows_with_key_devices_come_from_every_page_of_the_device_list() {
    let row = |id: &str, key_device: Option<&str>| {
        let key = key_device.map_or(String::new(), |key| format!(r#""key_device":"{key}","#));
        format!(
            r#"{{"id":"{id}",{key}"machine_id":"{}","platform":"macos","name":"Mac","app_version":"1.0.0","os_version":"26.1","created_at":"2026-11-26T00:00:00Z","last_seen_at":"2026-11-26T00:00:00Z"}}"#,
            "0".repeat(64)
        )
    };
    let (first, second) = (
        format!(
            r#"{{"data":[{},{}],"next_cursor":"c2"}}"#,
            row(DEVICE, Some("48B87E89-A724-41E8-9DD1-42A0F295B1BA")),
            row("dev_01k8d6wpggfd68tbhz818p4ww5", None)
        ),
        format!(
            r#"{{"data":[{}]}}"#,
            row(
                "dev_01k8d6wpggfd68tbhz818p4ww6",
                Some("58B87E89-A724-41E8-9DD1-42A0F295B1BA")
            )
        ),
    );
    let (api, log) = server(move |index, _| ok(if index == 0 { first.clone() } else { second.clone() }));
    let (transport, _) = transport(&api).await;

    let rows = transport.rows_with_key_devices().await.expect("the rows");

    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].method, "GET");
    assert_eq!(sent[0].target, "/v2/devices?limit=200");
    assert_eq!(sent[1].target, "/v2/devices?limit=200&cursor=c2");
    assert_eq!(sent[0].header("dpop"), None);
    assert_eq!(
        rows,
        vec![
            RowKeyDevice {
                device: DeviceRowId(DEVICE.to_owned()),
                key_device: KeyDeviceId::from_wire("48B87E89-A724-41E8-9DD1-42A0F295B1BA").unwrap(),
            },
            RowKeyDevice {
                device: DeviceRowId("dev_01k8d6wpggfd68tbhz818p4ww6".to_owned()),
                key_device: KeyDeviceId::from_wire("58B87E89-A724-41E8-9DD1-42A0F295B1BA").unwrap(),
            },
        ]
    );
}

// E2E F38: a removal names the key device it read the row holding, and takes the one the server says it cleared. A
// server from before the header says nothing, and its 412 reads as the row holding another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removal_sends_the_key_device_it_expects_and_reads_the_one_the_server_cleared() {
    const HELD: &str = "48B87E89-A724-41E8-9DD1-42A0F295B1BA";
    let changed = r#"{"type":"about:blank","title":"Changed","status":412,"code":"key_device_changed"}"#;
    let (api, log) = server(move |index, _| match index {
        0 => (204, format!("key-device: {HELD}\r\n"), String::new()),
        1 => (204, "key-device: none\r\n".to_owned(), String::new()),
        2 => (204, String::new(), String::new()),
        _ => (412, String::new(), changed.to_owned()),
    });
    let (transport, _) = transport(&api).await;
    let held = KeyDeviceId::from_wire(HELD).unwrap();
    let row = || DeviceRowId(DEVICE.to_owned());

    let cleared = transport.remove_device_row(row(), Some(held), key()).await;
    let none = transport.remove_device_row(row(), None, key()).await;
    let unsaid = transport.remove_device_row(row(), None, key()).await;
    let refused = transport.remove_device_row(row(), None, key()).await;

    let sent = log.lock().unwrap().clone();
    assert_eq!(sent[0].method, "DELETE");
    assert_eq!(sent[0].target, format!("/v2/devices/{DEVICE}"));
    assert_eq!(sent[0].header("if-key-device"), Some(HELD));
    assert_eq!(sent[1].header("if-key-device"), Some("none"));
    assert!(sent[0].header("dpop").is_some());
    assert_eq!(cleared, Ok(ClearedKeyDevice::Said(Some(held))));
    assert_eq!(none, Ok(ClearedKeyDevice::Said(None)));
    assert_eq!(unsaid, Ok(ClearedKeyDevice::NotSaid));
    assert_eq!(refused, Err(TransportError::KeyDeviceChanged));
}

// The server's limit counts every `/v2` call of the sign-in, so after its 429 no call of any kind goes out until the
// `Retry-After` passes, and each answers the wait left (0051, Rate limits; E2E O9).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_429_holds_every_call_of_the_sign_in_until_its_retry_after_passes() {
    let (api, log) = server(|index, _| match index {
        0 => (
            429,
            "retry-after: 1\r\n".to_owned(),
            r#"{"type":"about:blank","title":"Rate limited","status":429,"code":"rate_limited"}"#.to_owned(),
        ),
        _ => ok(r#"{"records":[],"cursor":"c9"}"#.to_owned()),
    });
    let (transport, _) = transport(&api).await;
    let team = ScopeName::parse(TEAM).unwrap();
    let read = |scope| PullRequest {
        scope,
        cursor: None,
        limit: None,
        proof: Proof::None,
    };

    let limited = transport.pull(read(team)).await;
    let pull_held = transport.pull(read(team)).await;
    let scopes_held = transport.scopes(None, Proof::None).await;
    let sent_while_held = log.lock().unwrap().len();
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let after = transport.pull(read(team)).await;

    assert_eq!(
        limited,
        Err(TransportError::RateLimited {
            retry_after_ms: Some(1_000)
        })
    );
    for held in [pull_held.map(|_| ()), scopes_held.map(|_| ())] {
        let wait = match held {
            Err(TransportError::RateLimited { retry_after_ms }) => retry_after_ms,
            other => panic!("{other:?}"),
        };
        assert!(wait.is_some_and(|wait| (1..=1_000).contains(&wait)), "{wait:?}");
    }
    assert_eq!(sent_while_held, 1);
    assert!(after.expect("a page after the wait").caught_up);
    assert_eq!(log.lock().unwrap().len(), 2);
}
