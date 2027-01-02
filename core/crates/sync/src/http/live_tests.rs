#![allow(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "these are the server's answers, whose key order means nothing"
)]

use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tablepro_keys::encoding::TeamId;

use super::super::tests::{ACCOUNT_TYPEID, TEAM, epoch, key, ok, server, transport};
use super::*;
use crate::api::transport::{Proof, ServiceTransport as _};

const LOG: Uuid = Uuid::from_u128(3);
const SESSION: Uuid = Uuid::from_u128(4);

fn query() -> QueryPlace {
    let Ok(ScopeName::Team(vault)) = ScopeName::parse(TEAM) else {
        panic!("a team");
    };
    QueryPlace {
        vault,
        record_id: "a/b ü".to_owned(),
    }
}

fn sealed() -> Sealed {
    Sealed {
        kv: Version::new(2).unwrap(),
        nonce: [1; 12],
        ct: vec![7; 64 + 16],
    }
}

fn sealed_value() -> Value {
    serde_json::from_str(&sealed_json(&sealed())).unwrap()
}

fn batch_value(number: u64) -> Value {
    json!({
        "number": number, "account": ACCOUNT_TYPEID, "session": SESSION, "count": 5, "after": 1, "mark": false,
        "adopts": {"change_tag": "a tag", "before": 2}, "fields": sealed_value(),
    })
}

fn refusal(status: u16, members: Value) -> (u16, String, String) {
    (status, "retry-after: 7\r\n".to_owned(), members.to_string())
}

// Each call of the next test, as the server's document has it.
fn documents() -> [(&'static str, String, Value); 6] {
    let base = format!("/v2/sync/scopes/{TEAM}/records/library_query/a%2Fb%20%C3%BC/live");
    let fields = sealed_value();
    [
        (
            "POST",
            base.clone(),
            json!({"session": SESSION, "format": 1, "suite": "tp1", "replaces": Uuid::from_u128(5)}),
        ),
        (
            "POST",
            format!("{base}/batches"),
            json!({"log": LOG, "session": SESSION, "count": 5, "after": 9, "mark": true,
                "adopts": {"change_tag": "a tag", "before": 0}, "fields": fields}),
        ),
        (
            "PUT",
            format!("{base}/snapshot"),
            json!({"log": LOG, "session": SESSION, "number": 10, "log_kv": 1, "fields": fields}),
        ),
        (
            "POST",
            format!("{base}/presence"),
            json!({"log": LOG, "session": SESSION, "fields": fields}),
        ),
        (
            "POST",
            format!("{base}/presence"),
            json!({"session": SESSION, "fields": fields}),
        ),
        ("DELETE", format!("{base}?log={LOG}"), Value::Null),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_call_says_what_the_server_s_document_asks_for_and_carries_a_proof() {
    let (epoch_id, epoch_text) = epoch();
    let (api, log) = server(move |index, _| match index {
        0 => ok(
            json!({"epoch": epoch_text, "log": LOG, "state": "new", "number": 9, "mark": 4, "had_ended": false})
                .to_string(),
        ),
        1 => ok(json!({"epoch": epoch_text, "number": 10}).to_string()),
        _ => (204, String::new(), String::new()),
    });
    let (transport, _) = transport(&api).await;
    let (query, proof, sealed) = (query(), key(), sealed());
    let (log_id, session) = (LiveLogId(LOG), LiveSessionId(SESSION));
    let batch = SentBatch {
        count: 5,
        after: 9,
        mark: true,
        adopts: Some(("a tag".to_owned(), 0)),
        sealed: sealed.clone(),
    };
    let head = SnapshotHead {
        from: Sender {
            account: wire::account(ACCOUNT_TYPEID).unwrap(),
            session,
        },
        number: 10,
        log_kv: Version::new(1).unwrap(),
    };
    let join = JoinLive {
        session,
        format: 1,
        replaces: Some(LiveSessionId(Uuid::from_u128(5))),
    };

    let joined = transport.join_live(&query, join, &proof).await.unwrap();
    let numbered = transport
        .send_live(&query, log_id, session, &batch, &proof)
        .await
        .unwrap();
    transport
        .put_live_snapshot(&query, log_id, &head, &sealed, &proof)
        .await
        .unwrap();
    transport
        .show_live(&query, Some(log_id), session, &sealed, &proof)
        .await
        .unwrap();
    transport
        .show_live(&query, None, session, &sealed, &proof)
        .await
        .unwrap();
    transport.end_live(&query, log_id, &proof).await.unwrap();

    assert_eq!(
        joined,
        Joined {
            name: LogName {
                epoch: epoch_id,
                log: log_id,
                format: 1,
            },
            state: LogState::New,
            number: 9,
            mark: 4,
            had_ended: Some(false),
        }
    );
    assert_eq!(numbered, (epoch_id, 10));
    let asked = documents();
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.len(), asked.len());
    for (sent, (method, target, body)) in sent.iter().zip(asked) {
        assert_eq!((sent.method.as_str(), &sent.target), (method, &target));
        assert_eq!(
            serde_json::from_str::<Value>(&sent.body).unwrap_or_default(),
            body,
            "{target}"
        );
        assert_eq!(sent.proof_claims()["htm"], method);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_does_not_say_whether_the_session_had_ended_is_not_taken_for_a_no() {
    let (_, epoch_text) = epoch();
    let (api, _) = server(move |index, _| {
        let state = if index == 0 { "open" } else { "a later state" };
        ok(json!({"epoch": epoch_text, "log": LOG, "state": state, "number": 9, "mark": 4}).to_string())
    });
    let (transport, _) = transport(&api).await;
    let join = JoinLive {
        session: LiveSessionId(SESSION),
        format: 1,
        replaces: None,
    };

    let joined = transport.join_live(&query(), join, &key()).await.unwrap();
    assert_eq!((joined.state, joined.had_ended), (LogState::Open, None));
    let unread = transport.join_live(&query(), join, &key()).await.unwrap_err();
    assert_eq!(unread.why, Refused::Later(None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_has_each_batch_as_it_was_sent_and_leaves_out_a_cursor_it_can_t_read() {
    let (epoch_id, epoch_text) = epoch();
    let shown = json!({"log": LOG, "account": ACCOUNT_TYPEID, "session": SESSION, "fields": sealed_value()});
    let mut later = shown.clone();
    later["fields"]["suite"] = json!("tp2");
    let has_open = json!({"account": ACCOUNT_TYPEID, "session": SESSION, "fields": sealed_value()});
    let page = json!({
        "epoch": epoch_text, "log": LOG, "number": 4, "mark": 2, "more": true,
        "snapshot": {"number": 2, "account": ACCOUNT_TYPEID, "session": SESSION, "log_kv": 1, "fields": sealed_value()},
        "batches": [batch_value(3), batch_value(4)], "presence": [shown, later, has_open],
    });
    let (api, log) = server(move |_, _| ok(page.to_string()));
    let (transport, _) = transport(&api).await;

    let read = transport
        .read_live(&query(), LiveLogId(LOG), None, &key())
        .await
        .unwrap();
    transport
        .read_live(&query(), LiveLogId(LOG), Some(412), &key())
        .await
        .unwrap();

    let from = Sender {
        account: wire::account(ACCOUNT_TYPEID).unwrap(),
        session: LiveSessionId(SESSION),
    };
    assert_eq!((read.epoch, read.number, read.mark, read.more), (epoch_id, 4, 2, true));
    let (head, body) = read.snapshot.unwrap();
    assert_eq!((head.from, head.number, head.log_kv.get()), (from, 2, 1));
    assert_eq!(body, sealed());
    assert_eq!(
        read.batches[1],
        Numbered {
            number: 4,
            head: BatchHead {
                from,
                count: 5,
                after: 1,
                mark: false,
                adopts: Some(Adoption::new("a tag", 2)),
            },
            sealed: sealed(),
        }
    );
    let logs: Vec<_> = read.shown.iter().map(|shown| shown.log).collect();
    assert_eq!(logs, [Some(LiveLogId(LOG)), None]);
    let sent = log.lock().unwrap().clone();
    assert!(
        sent[0].target.ends_with(&format!("/live?log={LOG}")),
        "{}",
        sent[0].target
    );
    assert!(
        sent[1].target.ends_with(&format!("/live?log={LOG}&after=412")),
        "{}",
        sent[1].target
    );
}

// Nothing of such a page is taken, and the next read asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_that_makes_no_sense_is_the_server_s_fault() {
    let (_, epoch_text) = epoch();
    let good = json!({
        "epoch": epoch_text, "log": LOG, "number": 4, "mark": 0, "more": false, "batches": [batch_value(4)],
        "presence": [],
    });
    let changed = |path: &str, value: Value| {
        let mut page = good.clone();
        *page.pointer_mut(path).unwrap() = value;
        page
    };
    let pages = [
        changed("/log", json!(SESSION)),
        changed("/batches/0/fields/suite", json!("tp2")),
        changed("/batches/0/fields/ct", json!("AAAA")),
        changed("/batches/0/account", json!("nobody")),
        json!({"epoch": good["epoch"], "log": LOG, "number": 4, "mark": 0, "more": true, "batches": [], "presence": []}),
    ];
    let count = pages.len();
    let (api, _) = server(move |index, _| ok(pages.get(index).unwrap_or(&good).to_string()));
    let (transport, _) = transport(&api).await;

    for index in 0..count {
        let read = transport.read_live(&query(), LiveLogId(LOG), Some(3), &key()).await;
        assert_eq!(read.unwrap_err().why, Refused::Later(None), "{index}");
    }
    let good = transport.read_live(&query(), LiveLogId(LOG), Some(3), &key()).await;
    assert_eq!(good.unwrap().batches.len(), 1);
    // Without a snapshot nobody can join from it.
    let join = transport.read_live(&query(), LiveLogId(LOG), None, &key()).await;
    assert_eq!(join.unwrap_err().why, Refused::Later(None));
}

#[test]
fn each_refusal_is_about_the_batch_the_session_the_log_or_the_person() {
    let later = Refused::Later(Some(7_000));
    let person = Refused::Over(Over::Person);
    let cases = [
        (429, json!({"code": "rate_limited"}), later),
        (409, json!({"code": "live_starting"}), later),
        (409, json!({"code": "rotation_due"}), later),
        (503, json!({"code": "writes_paused"}), later),
        (503, json!({"code": "restore_check_unavailable"}), later),
        (500, json!({"code": "internal"}), later),
        (502, json!("a proxy"), later),
        (
            409,
            json!({"code": "live_behind", "count": 5, "from": 400}),
            Refused::Behind { from: 400 },
        ),
        (
            409,
            json!({"code": "live_key_version", "count": 5, "kv": 3}),
            Refused::OtherKey(Version::new(3).unwrap()),
        ),
        (
            409,
            json!({"code": "live_adopted", "count": 5, "number": 0}),
            Refused::Adopted { number: 0 },
        ),
        (
            409,
            json!({"code": "live_mark_too_soon", "count": 5}),
            Refused::MarkTooSoon,
        ),
        (409, json!({"code": "live_count_used", "count": 5}), Refused::Batch),
        (409, json!({"code": "live_ahead", "count": 5}), Refused::Batch),
        (422, json!({"code": "validation_failed"}), Refused::Batch),
        (413, json!({"code": "request_entity_too_large"}), Refused::Batch),
        (413, json!("a proxy"), Refused::Batch),
        // A code of a later server: final only if it used the count up.
        (409, json!({"code": "live_something", "count": 5}), Refused::Batch),
        (409, json!({"code": "live_something"}), later),
        (409, json!({"code": "live_session_ended"}), Refused::Over(Over::Session)),
        (409, json!({"code": "live_full"}), Refused::Over(Over::Session)),
        (
            409,
            json!({"code": "live_format", "format": 1}),
            Refused::Over(Over::Session),
        ),
        (410, json!({"code": "live_gone"}), Refused::Over(Over::Log)),
        (404, json!({"code": "not_found"}), person),
        (403, json!({"code": "seat_required"}), person),
        (403, json!({"code": "feature_required"}), person),
        (403, json!({"code": "license_expired"}), person),
        (403, json!({"code": "vault_role_required"}), person),
        (403, json!({"code": "device_removed"}), person),
        (403, json!({"code": "device_not_approved"}), person),
        (403, json!({"code": "interactive_sign_in_required"}), person),
    ];
    let mut headers = HeaderMap::new();
    headers.insert(reqwest::header::RETRY_AFTER, "7".parse().unwrap());
    for (status, body, expected) in cases {
        let refused = refused(
            StatusCode::from_u16(status).unwrap(),
            &headers,
            body.to_string().as_bytes(),
        );
        assert_eq!(refused.why, expected, "{body}");
        assert_eq!(refused.format, body.get("format").map(|_| 1), "{body}");
    }
    let unreachable = NotTaken::from(TransportError::Network {
        detail: "no route".to_owned(),
    });
    assert_eq!(unreachable.why, Refused::Later(None));
}

// A query's own limit, such as for cursor messages, says nothing about the sign-in's other calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_429_holds_back_no_other_call_and_a_removed_device_ends_the_sign_in() {
    let (api, log) = server(|index, _| match index {
        0 => refusal(429, json!({"code": "rate_limited"})),
        1 => refusal(403, json!({"code": "device_removed"})),
        _ => refusal(404, json!({"code": "not_found"})),
    });
    let (transport, account) = transport(&api).await;
    let (query, session) = (query(), LiveSessionId(SESSION));

    for _ in 0..2 {
        transport
            .show_live(&query, None, session, &sealed(), &key())
            .await
            .unwrap_err();
    }
    assert!(transport.scopes(None, Proof::None).await.is_err());

    assert_eq!(log.lock().unwrap().len(), 3);
    assert_eq!(account.removed.lock().unwrap().len(), 1);
    assert_eq!(account.rejected.load(Ordering::SeqCst), 0);
}

#[test]
fn an_event_it_can_t_read_asks_for_the_log_and_one_of_nothing_it_knows_is_left_out() {
    let (epoch_id, epoch_text) = epoch();
    let about = |members: Value| {
        let mut event = json!({"scope": TEAM, "record_id": "a", "epoch": epoch_text, "log": LOG, "number": 4});
        event
            .as_object_mut()
            .unwrap()
            .extend(members.as_object().unwrap().clone());
        super::event(&event.to_string())
    };
    let mut unreadable = batch_value(4);
    unreadable["fields"]["suite"] = json!("tp2");
    let moved = LiveNews::Moved { number: None };

    let batch = about(json!({"batch": batch_value(4)})).unwrap();
    assert_eq!((batch.epoch, batch.log), (Some(epoch_id), Some(LiveLogId(LOG))));
    assert!(matches!(batch.news, LiveNews::Batch(Numbered { number: 4, .. })));
    assert_eq!(about(json!({"batch": unreadable})).unwrap().news, moved);
    let nameless = about(json!({"batch": batch_value(4), "log": null})).unwrap();
    assert_eq!(nameless.news, moved, "it may be another log's");
    assert_eq!(about(json!({})).unwrap().news, LiveNews::Moved { number: Some(4) });
    assert_eq!(about(json!({"ended": true})).unwrap().news, LiveNews::Ended);
    let left_out = json!({"scope": TEAM, "record_id": "a", "refused": "not_found"}).to_string();
    assert_eq!(super::event(&left_out).unwrap().news, LiveNews::Refused);
    assert!(about(json!({"presence": {"account": "nobody"}})).is_none());
    assert!(about(json!({"scope": "personal"})).is_none());
    let bare = super::event(&json!({"scope": TEAM, "record_id": "a"}).to_string()).unwrap();
    assert_eq!(
        bare,
        LiveEvent {
            query: QueryPlace {
                vault: TeamId(query().vault.0),
                record_id: "a".to_owned(),
            },
            epoch: None,
            log: None,
            news: moved,
        }
    );
}
