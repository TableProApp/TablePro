use std::sync::Arc;

use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_keys::keys::Ed25519Seed;
use tablepro_sync::api::ids::{ChangeTag, Cursor, DeviceRowId, IdempotencyKey, KindName, ScopeName};
use tablepro_sync::api::scopes::{LibraryState, Role, ScopesAnswer};
use tablepro_sync::api::transport::{
    Change, ChangeOp, ChangeOutcome, DeletedReason, DpopKey, Proof, PullRequest, PulledPage, PushBatch, RejectedCode,
    ServiceTransport, Transport, TransportError,
};
use uuid::Uuid;

use super::{FakeClient, FakeServer, Policies, ScopeOwner};

const ACCOUNT: &str = "019A6B2E-8F3C-7D41-B2A5-6C0E9F14D7B8";
const CONNECTION: &str = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44";

struct Device {
    client: FakeClient,
    key: DpopKey,
}

impl Device {
    fn proof(&self) -> Proof {
        Proof::Dpop(self.key.clone())
    }

    async fn push(&self, scope: ScopeName, changes: Vec<Change>) -> Result<Vec<ChangeOutcome>, TransportError> {
        let batch = self.batch(scope, changes);
        self.client.push(batch).await.map(|answer| answer.outcomes)
    }

    fn batch(&self, scope: ScopeName, changes: Vec<Change>) -> PushBatch {
        PushBatch {
            scope,
            epoch: Some(self.client.server().epoch()),
            idempotency_key: Some(IdempotencyKey(Uuid::new_v4().to_string())),
            changes,
            proof: self.proof(),
        }
    }

    async fn pull(&self, scope: ScopeName, cursor: Option<Cursor>) -> Result<PulledPage, TransportError> {
        let request = PullRequest {
            scope,
            cursor,
            limit: None,
            proof: self.proof(),
        };
        self.client.pull(request).await
    }

    async fn pull_all(&self, scope: ScopeName) -> (Vec<String>, Cursor) {
        let mut ids = Vec::new();
        let mut cursor = None;
        loop {
            let page = self.pull(scope, cursor.clone()).await.unwrap();
            ids.extend(page.records.iter().map(|record| record.record_id.clone()));
            cursor = page.cursor;
            if page.caught_up {
                return (ids, cursor.unwrap());
            }
        }
    }
}

fn account() -> AccountId {
    AccountId::from_wire(ACCOUNT).unwrap()
}

fn device(server: &Arc<FakeServer>, row: &str, approved: bool) -> Device {
    let seed = Ed25519Seed::generate().unwrap();
    let row = DeviceRowId(row.to_owned());
    if approved {
        server.approve(&row, seed.public().unwrap().0);
    }
    Device {
        client: server.client(account(), row),
        key: DpopKey(Arc::new(seed)),
    }
}

fn write(kind: &str, id: &str, base: Option<ChangeTag>, fields: Value) -> Change {
    Change {
        kind: KindName::parse(kind).unwrap(),
        record_id: id.to_owned(),
        base,
        op: ChangeOp::Write {
            patch: fields.clone(),
            fields,
        },
        keep_replaced: false,
    }
}

fn delete(kind: &str, id: &str, base: Option<ChangeTag>) -> Change {
    Change {
        kind: KindName::parse(kind).unwrap(),
        record_id: id.to_owned(),
        base,
        op: ChangeOp::Delete,
        keep_replaced: false,
    }
}

fn tag_of(outcome: &ChangeOutcome) -> ChangeTag {
    match outcome {
        ChangeOutcome::Applied { tag: Some(tag), .. } => tag.clone(),
        other => panic!("not applied: {other:?}"),
    }
}

fn rejected(outcome: &ChangeOutcome) -> RejectedCode {
    match outcome {
        ChangeOutcome::Rejected { code } => code.clone(),
        other => panic!("not rejected: {other:?}"),
    }
}

// A team the account owns, whose records stay plaintext (0114), for the rules every scope shares.
fn team() -> TeamId {
    TeamId(Uuid::from_u128(0x7EA4))
}

fn keys() -> crate::TestPersonalKeys {
    let origin = tablepro_keys::encoding::Origin::parse("https://sync.example.com").unwrap();
    crate::TestPersonalKeys::new(origin, account())
}

// A personal `tag` sealed under the account's personal key at version 1, which the server holds current.
fn sealed_tag(server: &FakeServer) -> Change {
    server.set_personal_version(account(), 1);
    let body = keys().seal_one(
        "tag",
        CONNECTION,
        Version::FIRST,
        Version::FIRST,
        tablepro_sync::api::key_flows::RecordBody::Fields(json!({"name": "a"})),
    );
    write("tag", &keys().wire_id("tag", CONNECTION), None, body)
}

fn member(av: u32) -> String {
    format!("{ACCOUNT}/{av}")
}

// A device's DSK as a key object body carries it.
fn dsk_of(device: &Device) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(device.key.0.public().unwrap().0)
}

// The personal and history key versions up to `upto`, each its own change set.
async fn key_versions(device: &Device, upto: u32) {
    for version in 1..=upto {
        for purpose in ["personal", "history"] {
            let id = format!("{ACCOUNT}/{purpose}/{version}");
            let outcomes = device
                .push(
                    ScopeName::Personal,
                    vec![write("key.version", &id, None, json!({"suite": "tp1"}))],
                )
                .await
                .unwrap();
            tag_of(&outcomes[0]);
        }
    }
}

#[tokio::test]
async fn a_write_applies_only_on_the_stored_tag_and_a_create_over_a_record_conflicts() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);

    let created = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, None, json!({"name": "a"}))],
        )
        .await;
    let tag = tag_of(&created.unwrap()[0]);
    let again = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, None, json!({"name": "b"}))],
        )
        .await;
    let edited = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, Some(tag.clone()), json!({"name": "c"}))],
        )
        .await;
    let stale = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, Some(tag), json!({"name": "d"}))],
        )
        .await;

    assert!(matches!(&again.unwrap()[0], ChangeOutcome::Conflict { stored: Some(stored) } if !stored.tombstone));
    assert!(matches!(&edited.unwrap()[0], ChangeOutcome::Applied { service: Some(stamp), .. } if stamp.version == 2));
    assert!(
        matches!(&stale.unwrap()[0], ChangeOutcome::Conflict { stored: Some(stored) }
        if stored.service.is_some_and(|stamp| stamp.version == 2) && stored.fields.is_none())
    );
    let stored = server
        .stored(ScopeOwner::Team(team()), "connection", CONNECTION)
        .unwrap();
    assert_eq!(stored.fields, Some(json!({"name": "c"})));
}

#[tokio::test]
async fn a_delete_tombstones_and_a_patch_on_the_tombstone_s_tag_revives_it() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let created = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, None, json!({"name": "a"}))],
        )
        .await;

    let deleted = mac
        .push(
            ScopeName::Team(team()),
            vec![delete("connection", CONNECTION, Some(tag_of(&created.unwrap()[0])))],
        )
        .await;
    let tombstone_tag = tag_of(&deleted.unwrap()[0]);
    let deleted_again = mac
        .push(ScopeName::Team(team()), vec![delete("connection", CONNECTION, None)])
        .await;
    let absent = mac
        .push(ScopeName::Team(team()), vec![delete("group", CONNECTION, None)])
        .await;
    let revived = mac
        .push(
            ScopeName::Team(team()),
            vec![write(
                "connection",
                CONNECTION,
                Some(tombstone_tag),
                json!({"name": "b"}),
            )],
        )
        .await;

    assert!(matches!(
        &deleted_again.unwrap()[0],
        ChangeOutcome::Applied { tag: Some(_), .. }
    ));
    assert!(matches!(
        &absent.unwrap()[0],
        ChangeOutcome::Applied {
            tag: None,
            service: None
        }
    ));
    tag_of(&revived.unwrap()[0]);
    let stored = server
        .stored(ScopeOwner::Team(team()), "connection", CONNECTION)
        .unwrap();
    assert_eq!((stored.deleted, stored.fields), (None, Some(json!({"name": "b"}))));
}

#[tokio::test]
async fn a_tag_from_before_a_restore_never_matches_even_at_the_same_version() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let backup = server.backup();
    let lost = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, None, json!({"name": "lost"}))],
        )
        .await;
    let lost_tag = tag_of(&lost.unwrap()[0]);

    server.restore(&backup);
    let other = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, None, json!({"name": "new"}))],
        )
        .await;
    let other_tag = tag_of(&other.unwrap()[0]);
    let stale = mac
        .push(
            ScopeName::Team(team()),
            vec![write("connection", CONNECTION, Some(lost_tag.clone()), json!({"x": 1}))],
        )
        .await;

    assert_ne!(lost_tag, other_tag);
    assert_eq!(
        server
            .stored(ScopeOwner::Team(team()), "connection", CONNECTION)
            .unwrap()
            .version,
        1
    );
    assert!(matches!(&stale.unwrap()[0], ChangeOutcome::Conflict { .. }));
}

#[tokio::test]
async fn a_push_in_another_epoch_is_refused_whole_and_an_old_cursor_expires() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    mac.push(
        ScopeName::Team(team()),
        vec![write("tag", CONNECTION, None, json!({"name": "a"}))],
    )
    .await
    .unwrap();
    let (_, cursor) = mac.pull_all(ScopeName::Team(team())).await;
    let old = mac.batch(
        ScopeName::Team(team()),
        vec![write("group", CONNECTION, None, json!({}))],
    );

    server.new_epoch();

    assert_eq!(mac.client.push(old).await.unwrap_err(), TransportError::EpochChanged);
    assert_eq!(
        mac.pull(ScopeName::Team(team()), Some(cursor)).await.unwrap_err(),
        TransportError::CursorExpired
    );
    let garbled = Cursor::Service("not-a-cursor".to_owned());
    assert_eq!(
        mac.pull(ScopeName::Team(team()), Some(garbled)).await.unwrap_err(),
        TransportError::CursorExpired
    );
}

#[tokio::test]
async fn a_restore_lists_the_new_epoch_with_each_scope_s_kept_revision() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    mac.push(
        ScopeName::Team(team()),
        vec![write("tag", CONNECTION, None, json!({"name": "a"}))],
    )
    .await
    .unwrap();
    let kept = server.horizon(ScopeOwner::Team(team()));
    let backup = server.backup();
    let first = server.epoch();
    mac.push(
        ScopeName::Team(team()),
        vec![write("group", CONNECTION, None, json!({"name": "b"}))],
    )
    .await
    .unwrap();
    let lost_epoch = server.new_epoch();

    let restored = server.restore(&backup);

    let lineage = server.lineage();
    let ids: Vec<_> = lineage.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [first, restored]);
    assert!(!ids.contains(&lost_epoch));
    assert_eq!(lineage[1].1.get(&ScopeOwner::Team(team())), Some(&kept));
    assert!(server.horizon(ScopeOwner::Team(team())) < (1 << 40));
    let next = mac
        .push(
            ScopeName::Team(team()),
            vec![write("group", CONNECTION, None, json!({}))],
        )
        .await
        .unwrap();
    assert!(matches!(&next[0], ChangeOutcome::Applied { service: Some(stamp), .. } if stamp.revision > 1 << 40));
}

#[tokio::test]
async fn a_key_kind_is_created_once_and_the_same_object_again_writes_nothing() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let object = json!({"suite": "tp1", "x": "1"});
    let first = mac
        .push(
            ScopeName::Personal,
            vec![write("key.account", &member(1), None, object.clone())],
        )
        .await;
    let revision = server.horizon(ScopeOwner::Personal(account()));

    let retry = mac
        .push(
            ScopeName::Personal,
            vec![write("key.account", &member(1), None, object)],
        )
        .await;
    let other = mac
        .push(
            ScopeName::Personal,
            vec![write("key.account", &member(1), None, json!({"suite": "tp1"}))],
        )
        .await;
    let patch = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "key.account",
                &member(1),
                Some(tag_of(&first.unwrap()[0])),
                json!({}),
            )],
        )
        .await;
    let removed = mac
        .push(ScopeName::Personal, vec![delete("key.account", &member(1), None)])
        .await;

    tag_of(&retry.unwrap()[0]);
    assert_eq!(server.horizon(ScopeOwner::Personal(account())), revision);
    assert_eq!(rejected(&other.unwrap()[0]), RejectedCode::CreateOnly);
    assert_eq!(rejected(&patch.unwrap()[0]), RejectedCode::CreateOnly);
    assert_eq!(rejected(&removed.unwrap()[0]), RejectedCode::CreateOnly);
}

#[tokio::test]
async fn a_change_set_applies_whole_or_answers_change_set_for_the_rest() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let stranger = "019A6B30-1D27-7E9A-8C44-2F5B7A1E0C63/1";
    let set = vec![
        write("key.account", &member(1), None, json!({"suite": "tp1"})),
        write("key.recovery", &member(1), None, json!({"suite": "tp1"})),
        write("key.account", stranger, None, json!({"suite": "tp1"})),
    ];

    let outcomes = mac.push(ScopeName::Personal, set).await.unwrap();

    assert_eq!(rejected(&outcomes[0]), RejectedCode::ChangeSet);
    assert_eq!(rejected(&outcomes[1]), RejectedCode::ChangeSet);
    assert_eq!(rejected(&outcomes[2]), RejectedCode::WriterBound);
    assert_eq!(server.horizon(ScopeOwner::Personal(account())), 0);
}

#[tokio::test]
async fn a_replay_answers_what_applied_and_another_body_under_the_key_is_refused() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let batch = mac.batch(
        ScopeName::Team(team()),
        vec![write("tag", CONNECTION, None, json!({"name": "a"}))],
    );

    let first = mac.client.push(batch.clone()).await.unwrap();
    let replay = mac.client.push(batch.clone()).await.unwrap();
    let mut other = batch;
    other.changes = vec![write("group", CONNECTION, None, json!({}))];

    assert_eq!(first, replay);
    assert_eq!(
        server
            .stored(ScopeOwner::Team(team()), "tag", CONNECTION)
            .unwrap()
            .version,
        1
    );
    assert_eq!(
        mac.client.push(other).await.unwrap_err(),
        TransportError::IdempotencyMismatch
    );
}

#[tokio::test]
async fn a_push_that_names_a_record_twice_or_holds_too_many_changes_is_malformed() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let twice = vec![
        write("tag", CONNECTION, None, json!({})),
        write("tag", CONNECTION, None, json!({})),
    ];
    let many: Vec<Change> = (0..501)
        .map(|_| write("tag", &Uuid::new_v4().to_string().to_uppercase(), None, json!({})))
        .collect();

    assert_eq!(
        mac.push(ScopeName::Personal, twice).await.unwrap_err(),
        TransportError::ValidationFailed
    );
    assert_eq!(
        mac.push(ScopeName::Personal, many).await.unwrap_err(),
        TransportError::ValidationFailed
    );
    let mut unkeyed = mac.batch(ScopeName::Personal, vec![write("tag", CONNECTION, None, json!({}))]);
    unkeyed.idempotency_key = None;
    assert_eq!(
        mac.client.push(unkeyed).await.unwrap_err(),
        TransportError::ValidationFailed
    );
}

#[tokio::test]
async fn a_snapshot_then_the_changes_after_its_mark_then_an_empty_page_caught_up() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let ids: Vec<String> = (0..3).map(|_| Uuid::new_v4().to_string().to_uppercase()).collect();
    for id in &ids {
        mac.push(ScopeName::Team(team()), vec![write("tag", id, None, json!({}))])
            .await
            .unwrap();
    }

    let first = mac.pull(ScopeName::Team(team()), None).await.unwrap();
    let late = Uuid::new_v4().to_string().to_uppercase();
    mac.push(ScopeName::Team(team()), vec![write("tag", &late, None, json!({}))])
        .await
        .unwrap();
    let (rest, _) = mac.pull_all(ScopeName::Team(team())).await;
    let mut cursor = first.cursor.clone();
    let mut tail = Vec::new();
    loop {
        let page = mac.pull(ScopeName::Team(team()), cursor).await.unwrap();
        tail.extend(page.records.iter().map(|record| record.record_id.clone()));
        cursor = page.cursor;
        if page.caught_up {
            assert!(page.records.is_empty());
            break;
        }
    }

    assert!(!first.caught_up);
    assert_eq!(first.records.len(), 3);
    assert_eq!(tail, [late]);
    assert_eq!(rest.len(), 4);
}

#[tokio::test]
async fn a_scope_never_written_answers_an_empty_page_with_no_cursor() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);

    let page = mac.pull(ScopeName::Personal, None).await.unwrap();

    assert!(page.records.is_empty() && page.caught_up && page.cursor.is_none());
}

#[tokio::test]
async fn a_page_never_ends_inside_a_change_set() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    mac.push(ScopeName::Personal, vec![sealed_tag(&server)]).await.unwrap();
    let (_, cursor) = mac.pull_all(ScopeName::Personal).await;
    let set: Vec<Change> = (1..=3)
        .map(|av| write("key.recovery", &member(av), None, json!({"suite": "tp1"})))
        .collect();
    mac.push(ScopeName::Personal, set).await.unwrap();

    let request = PullRequest {
        scope: ScopeName::Personal,
        cursor: Some(cursor),
        limit: Some(1),
        proof: mac.proof(),
    };
    let page = mac.client.pull(request).await.unwrap();

    assert_eq!(page.records.len(), 3);
}

#[tokio::test]
async fn the_history_scope_pages_newest_first_with_a_cursor_for_the_changes() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    key_versions(&mac, 1).await;
    let ids: Vec<String> = (0..3).map(|_| Uuid::new_v4().to_string().to_uppercase()).collect();
    for id in &ids {
        mac.push(
            ScopeName::History,
            vec![write("history_entry", id, None, json!({"kv": 1}))],
        )
        .await
        .unwrap();
    }
    let request = |cursor| PullRequest {
        scope: ScopeName::History,
        cursor,
        limit: Some(2),
        proof: mac.proof(),
    };

    let newest = mac.client.pull(request(None)).await.unwrap();
    let older = mac.client.pull(request(newest.cursor.clone())).await.unwrap();
    let changes = mac.client.pull(request(newest.changes_cursor.clone())).await.unwrap();

    let order: Vec<_> = newest
        .records
        .iter()
        .chain(&older.records)
        .map(|record| record.record_id.clone())
        .collect();
    assert_eq!(order, [ids[2].clone(), ids[1].clone(), ids[0].clone()]);
    assert!(changes.caught_up && changes.records.is_empty());
}

#[tokio::test]
async fn a_history_entry_is_created_once() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    key_versions(&mac, 1).await;
    let id = Uuid::new_v4().to_string().to_uppercase();
    let created = mac
        .push(
            ScopeName::History,
            vec![write("history_entry", &id, None, json!({"kv": 1}))],
        )
        .await;

    let patched = mac
        .push(
            ScopeName::History,
            vec![write(
                "history_entry",
                &id,
                Some(tag_of(&created.unwrap()[0])),
                json!({"kv": 1}),
            )],
        )
        .await;

    assert_eq!(rejected(&patched.unwrap()[0]), RejectedCode::CreateOnly);
}

#[tokio::test]
async fn before_approval_a_device_reads_and_writes_only_the_key_kinds_of_the_personal_scope() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    mac.push(ScopeName::Personal, vec![write("tag", CONNECTION, None, json!({}))])
        .await
        .unwrap();
    mac.push(
        ScopeName::Personal,
        vec![write("key.account", &member(1), None, json!({"suite": "tp1"}))],
    )
    .await
    .unwrap();
    let new = device(&server, "dev_new", false);

    let (seen, cursor) = new.pull_all(ScopeName::Personal).await;
    let data = new
        .push(ScopeName::Personal, vec![write("group", CONNECTION, None, json!({}))])
        .await;
    let history = new.pull(ScopeName::History, None).await;
    server.approve(&new.client.device_row, new.key.0.public().unwrap().0);

    assert_eq!(seen, [member(1)]);
    assert_eq!(data.unwrap_err(), TransportError::DeviceNotApproved);
    assert_eq!(history.unwrap_err(), TransportError::DeviceNotApproved);
    assert_eq!(
        new.pull(ScopeName::Personal, Some(cursor)).await.unwrap_err(),
        TransportError::CursorExpired
    );
}

#[tokio::test]
async fn a_reserved_kind_outside_its_scopes_and_a_value_the_rules_refuse_are_rejected() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);

    server.add_team(team(), &[(account(), Role::Owner)]);
    let mut outcomes = mac
        .push(
            ScopeName::Personal,
            vec![write("library_folder", CONNECTION, None, json!({}))],
        )
        .await
        .unwrap();
    // Personal records are sealed, so the value rules show on a team's plaintext.
    outcomes.extend(
        mac.push(
            ScopeName::Team(team()),
            vec![write("tag", CONNECTION, None, json!({"password": "x"}))],
        )
        .await
        .unwrap(),
    );
    let history = mac
        .push(ScopeName::History, vec![write("tag", CONNECTION, None, json!({}))])
        .await
        .unwrap();

    assert_eq!(rejected(&outcomes[0]), RejectedCode::KindNotInScope);
    assert_eq!(rejected(&outcomes[1]), RejectedCode::SecretKey);
    assert_eq!(rejected(&history[0]), RejectedCode::KindNotInScope);
}

#[tokio::test]
async fn a_null_in_a_patch_removes_its_member_and_a_null_the_record_would_keep_is_refused() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let created = mac
        .push(
            ScopeName::Team(team()),
            vec![write(
                "saved_query",
                CONNECTION,
                None,
                json!({"name": "q", "keyword": "rev"}),
            )],
        )
        .await
        .unwrap();
    let tag = tag_of(&created[0]);
    let mut released = write("saved_query", CONNECTION, Some(tag.clone()), json!({"name": "q"}));
    released.op = ChangeOp::Write {
        fields: json!({"name": "q"}),
        patch: json!({"keyword": null}),
    };
    let mut kept_null = write("saved_query", CONNECTION, None, json!({}));
    kept_null.record_id = "E6C12C96-3CBD-4A0E-9F41-E36B47F35D84".to_owned();
    kept_null.op = ChangeOp::Write {
        fields: json!({"tags": [null]}),
        patch: json!({"tags": [null]}),
    };

    let outcomes = mac
        .push(ScopeName::Team(team()), vec![released, kept_null])
        .await
        .unwrap();

    assert!(
        matches!(&outcomes[0], ChangeOutcome::Applied { .. }),
        "{:?}",
        outcomes[0]
    );
    assert_eq!(rejected(&outcomes[1]), RejectedCode::BadValue);
    let stored = server
        .stored(ScopeOwner::Team(team()), "saved_query", CONNECTION)
        .unwrap();
    assert_eq!(stored.fields, Some(json!({"name": "q"})));
}

#[tokio::test]
async fn a_switch_turned_off_tombstones_with_policy_and_refuses_the_kind() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    key_versions(&mac, 1).await;
    let id = format!("connection/{CONNECTION}/password");
    let sealed = json!({"suite": "tp1", "kv": 1, "nonce": "n", "ct": "c"});
    mac.push(
        ScopeName::Personal,
        vec![write("secret_envelope", &id, None, sealed.clone())],
    )
    .await
    .unwrap();

    server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });
    let refused = mac
        .push(ScopeName::Personal, vec![write("secret_envelope", &id, None, sealed)])
        .await
        .unwrap();
    let page = mac.pull(ScopeName::Personal, None).await.unwrap();
    let envelope = page.records.iter().find(|record| record.record_id == id).unwrap();

    assert_eq!(rejected(&refused[0]), RejectedCode::Policy);
    assert_eq!(envelope.deleted, Some(DeletedReason::Policy));
    assert_eq!(envelope.fields, None);
}

#[tokio::test]
async fn a_team_member_writes_only_its_key_member_and_reads_without_a_proof() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Member)]);
    let mac = device(&server, "dev_mac", true);

    let library = mac
        .push(
            ScopeName::Team(team),
            vec![write("library_folder", CONNECTION, None, json!({}))],
        )
        .await;
    let own = mac
        .push(
            ScopeName::Team(team),
            vec![write("key.member", &member(1), None, json!({"suite": "tp1"}))],
        )
        .await;
    let request = PullRequest {
        scope: ScopeName::Team(team),
        cursor: None,
        limit: None,
        proof: Proof::None,
    };
    let read = mac.client.pull(request).await.unwrap();

    assert_eq!(rejected(&library.unwrap()[0]), RejectedCode::Role);
    tag_of(&own.unwrap()[0]);
    assert_eq!(read.records.len(), 1);
}

#[tokio::test]
async fn the_scopes_body_answers_not_modified_until_a_role_changes() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Editor)]);
    let mac = device(&server, "dev_mac", true);
    let ScopesAnswer::Body { body, etag, .. } = mac.client.scopes(None, mac.proof()).await.unwrap() else {
        panic!("no body");
    };

    let idle = mac.client.scopes(Some(etag.clone()), mac.proof()).await.unwrap();
    server.set_role(team, account(), Some(Role::Admin));
    let changed = mac.client.scopes(Some(etag), mac.proof()).await.unwrap();

    assert_eq!(body.scopes.len(), 3);
    assert_eq!(body.scopes[0].approved, Some(true));
    assert_eq!(idle, ScopesAnswer::NotModified);
    assert!(matches!(changed, ScopesAnswer::Body { body, .. } if body.scopes[2].role == Some(Role::Admin)));
}

#[tokio::test]
async fn a_stop_report_shows_to_admins_until_withdrawn_or_a_new_epoch() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Admin)]);
    let mac = device(&server, "dev_mac", true);
    let version = Version::new(4).unwrap();

    mac.client.report_stopped(team, version, mac.key.clone()).await.unwrap();
    let listed = server.stop_reports(team);
    mac.client.withdraw_stopped(team, mac.key.clone()).await.unwrap();
    let withdrawn = server.stop_reports(team);
    mac.client.report_stopped(team, version, mac.key.clone()).await.unwrap();
    server.new_epoch();

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].version, version);
    assert!(withdrawn.is_empty());
    assert!(server.stop_reports(team).is_empty());
}

#[tokio::test]
async fn removing_a_row_needs_a_step_up_and_the_removed_device_is_told_on_every_call() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let lost = device(&server, "dev_lost", true);

    let without = mac
        .client
        .remove_device_row(lost.client.device_row.clone(), None, mac.key.clone())
        .await;
    server.set_step_up(&mac.client.device_row, true);
    mac.client
        .remove_device_row(lost.client.device_row.clone(), None, mac.key.clone())
        .await
        .unwrap();

    assert!(matches!(without, Err(TransportError::StepUpRequired(challenge)) if challenge.max_age_secs == 300));
    assert_eq!(
        lost.pull(ScopeName::Personal, None).await.unwrap_err(),
        TransportError::DeviceRemoved
    );
}

#[tokio::test]
async fn sign_out_s_revoke_clears_the_row_only_under_its_own_key() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let other = DpopKey(Arc::new(Ed25519Seed::generate().unwrap()));

    mac.client.revoke_key_device(other).await.unwrap();
    let kept = server.is_approved(&mac.client.device_row);
    mac.client.revoke_key_device(mac.key.clone()).await.unwrap();

    assert!(kept);
    assert!(!server.is_approved(&mac.client.device_row));
}

#[tokio::test]
async fn past_grace_only_key_objects_are_taken() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    server.set_lapsed(true);

    let data = mac
        .push(ScopeName::Personal, vec![write("tag", CONNECTION, None, json!({}))])
        .await;
    let keys = mac
        .push(
            ScopeName::Personal,
            vec![write("key.account", &member(1), None, json!({"suite": "tp1"}))],
        )
        .await;

    assert_eq!(data.unwrap_err(), TransportError::LicenseExpired);
    tag_of(&keys.unwrap()[0]);
}

#[tokio::test]
async fn an_envelope_is_taken_only_under_the_current_key_version() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    key_versions(&mac, 2).await;
    let id = format!("connection/{CONNECTION}/password");
    let sealed = |kv: u32| json!({"suite": "tp1", "kv": kv, "nonce": "n", "ct": "c"});

    let stale = mac
        .push(
            ScopeName::Personal,
            vec![write("secret_envelope", &id, None, sealed(1))],
        )
        .await
        .unwrap();
    let unknown = mac
        .push(
            ScopeName::Personal,
            vec![write("secret_envelope", &id, None, sealed(3))],
        )
        .await
        .unwrap();
    let current = mac
        .push(
            ScopeName::Personal,
            vec![write("secret_envelope", &id, None, sealed(2))],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&stale[0]), RejectedCode::KeyVersionStale);
    assert_eq!(rejected(&unknown[0]), RejectedCode::KeyVersionUnknown);
    tag_of(&current[0]);
}

#[tokio::test]
async fn a_team_envelope_is_refused_while_the_team_is_due_a_rotation() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let version = format!("{}/team/1", tablepro_keys::encoding::uuid_to_wire(team.0));
    let signed = mac
        .push(
            ScopeName::Team(team),
            vec![write(
                "key.version",
                &version,
                None,
                json!({"suite": "tp1", "signer": ACCOUNT}),
            )],
        )
        .await
        .unwrap();
    tag_of(&signed[0]);
    server.set_rotation_due(team, true);
    let id = format!("library_connection/{}/password", CONNECTION.to_lowercase());

    let held = mac
        .push(
            ScopeName::Team(team),
            vec![write("secret_envelope", &id, None, json!({"suite": "tp1", "kv": 1}))],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&held[0]), RejectedCode::RotationDue);
}

#[tokio::test]
async fn a_team_s_new_version_meets_the_rotation_due() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    server.set_rotation_due(team, true);
    let version = format!("{}/team/1", tablepro_keys::encoding::uuid_to_wire(team.0));
    let signed = json!({"suite": "tp1", "signer": ACCOUNT});
    let envelope = format!("library_connection/{}/password", CONNECTION.to_lowercase());

    let rotated = mac
        .push(
            ScopeName::Team(team),
            vec![write("key.version", &version, None, signed)],
        )
        .await
        .unwrap();
    let sealed = mac
        .push(
            ScopeName::Team(team),
            vec![write(
                "secret_envelope",
                &envelope,
                None,
                json!({"suite": "tp1", "kv": 1}),
            )],
        )
        .await
        .unwrap();

    tag_of(&rotated[0]);
    assert!(matches!(sealed[0], ChangeOutcome::Applied { .. }), "{sealed:?}");
}

#[tokio::test]
async fn a_team_library_id_that_matches_another_once_lower_cased_is_refused() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Editor)]);
    let mac = device(&server, "dev_mac", true);
    let lower = CONNECTION.to_lowercase();
    mac.push(
        ScopeName::Team(team),
        vec![write("library_folder", &lower, None, json!({"name": "a"}))],
    )
    .await
    .unwrap();

    let upper = mac
        .push(
            ScopeName::Team(team),
            vec![write("library_folder", CONNECTION, None, json!({"name": "b"}))],
        )
        .await;

    assert_eq!(rejected(&upper.unwrap()[0]), RejectedCode::IdCaseCollision);
}

#[tokio::test]
async fn a_replay_checks_the_role_again_and_answers_expire_after_a_day() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Editor)]);
    let mac = device(&server, "dev_mac", true);
    let batch = mac.batch(
        ScopeName::Team(team),
        vec![write("library_folder", CONNECTION, None, json!({"name": "a"}))],
    );
    mac.client.push(batch.clone()).await.unwrap();

    server.set_role(team, account(), Some(Role::Member));
    let demoted = mac.client.push(batch.clone()).await.unwrap();
    server.set_role(team, account(), Some(Role::Editor));
    server.advance_clock(86_400 * 1_000_000);
    let expired = mac.client.push(batch).await.unwrap();

    assert_eq!(rejected(&demoted.outcomes[0]), RejectedCode::Role);
    assert!(matches!(&expired.outcomes[0], ChangeOutcome::Conflict { .. }));
}

#[tokio::test]
async fn a_body_over_four_mebibytes_is_refused_whole() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let big = "x".repeat(900 * 1024);
    let changes: Vec<Change> = (0..5)
        .map(|_| {
            write(
                "tag",
                &Uuid::new_v4().to_string().to_uppercase(),
                None,
                json!({"name": big}),
            )
        })
        .collect();

    let refused = mac.push(ScopeName::Personal, changes).await;

    assert!(matches!(refused, Err(TransportError::Server { status: 413, .. })));
    assert_eq!(server.horizon(ScopeOwner::Personal(account())), 0);
}

#[tokio::test]
async fn before_approval_a_lone_device_certificate_is_refused() {
    let server = FakeServer::new();
    let new = device(&server, "dev_new", false);
    let certificate = format!("{ACCOUNT}/DB09A1EA-A519-42FF-94F3-CEEE6232F1C2/1");

    let lone = new
        .push(
            ScopeName::Personal,
            vec![write("key.device", &certificate, None, json!({"suite": "tp1"}))],
        )
        .await;
    let request = new
        .push(
            ScopeName::Personal,
            vec![write(
                "key.request",
                "5E2C8B14-7A3D-4F61-9B08-C4D2E6F1A357",
                None,
                json!({"suite": "tp1", "dsk": dsk_of(&new)}),
            )],
        )
        .await;

    assert_eq!(lone.unwrap_err(), TransportError::DeviceNotApproved);
    tag_of(&request.unwrap()[0]);
}

#[tokio::test]
async fn a_row_of_another_account_cannot_be_removed_and_a_removed_row_cannot_revoke() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let stranger = server.client(AccountId(Uuid::from_u128(5)), DeviceRowId("dev_other".to_owned()));
    let lost = device(&server, "dev_lost", true);
    server.set_step_up(&mac.client.device_row, true);

    let other = mac
        .client
        .remove_device_row(stranger.device_row.clone(), None, mac.key.clone())
        .await;
    mac.client
        .remove_device_row(lost.client.device_row.clone(), None, mac.key.clone())
        .await
        .unwrap();

    assert_eq!(other.unwrap_err(), TransportError::NotFound);
    assert_eq!(
        lost.client.revoke_key_device(lost.key.clone()).await.unwrap_err(),
        TransportError::DeviceRemoved
    );
}

#[tokio::test]
async fn a_pulled_record_names_the_account_that_wrote_it() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    mac.push(
        ScopeName::Team(team()),
        vec![write("tag", CONNECTION, None, json!({"name": "a"}))],
    )
    .await
    .unwrap();

    let page = mac.pull(ScopeName::Team(team()), None).await.unwrap();
    let meta = page.records[0].service.clone().unwrap();

    assert_eq!(meta.updated_by.as_deref(), Some(ACCOUNT));
    assert_eq!(page.records[0].fields_json.as_deref(), Some(r#"{"name":"a"}"#));
}

#[tokio::test]
async fn before_approval_a_genesis_carries_no_plaintext_and_a_nonce_step_is_refused() {
    let server = FakeServer::new();
    let new = device(&server, "dev_new", false);
    let request = "5E2C8B14-7A3D-4F61-9B08-C4D2E6F1A357";

    let mixed = new
        .push(
            ScopeName::Personal,
            vec![
                write("key.account", &member(1), None, json!({"suite": "tp1"})),
                write("tag", CONNECTION, None, json!({})),
            ],
        )
        .await;
    let nonce = new
        .push(
            ScopeName::Personal,
            vec![write(
                "key.sas",
                &format!("{request}/nonce"),
                None,
                json!({"suite": "tp1"}),
            )],
        )
        .await;
    new.push(
        ScopeName::Personal,
        vec![write(
            "key.request",
            request,
            None,
            json!({"suite": "tp1", "dsk": dsk_of(&new)}),
        )],
    )
    .await
    .unwrap();
    let approver = device(&server, "dev_mac", true);
    approver
        .push(
            ScopeName::Personal,
            vec![write(
                "key.sas",
                &format!("{request}/nonce"),
                None,
                json!({"suite": "tp1", "dsk": dsk_of(&approver)}),
            )],
        )
        .await
        .unwrap();
    let reveal = new
        .push(
            ScopeName::Personal,
            vec![write(
                "key.sas",
                &format!("{request}/reveal"),
                None,
                json!({"suite": "tp1"}),
            )],
        )
        .await;

    assert_eq!(mixed.unwrap_err(), TransportError::DeviceNotApproved);
    assert_eq!(nonce.unwrap_err(), TransportError::DeviceNotApproved);
    tag_of(&reveal.unwrap()[0]);
}

#[tokio::test]
async fn an_envelope_patch_that_keeps_an_old_version_is_refused() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    key_versions(&mac, 1).await;
    let id = format!("connection/{CONNECTION}/password");
    let created = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "secret_envelope",
                &id,
                None,
                json!({"suite": "tp1", "kv": 1, "ct": "a"}),
            )],
        )
        .await
        .unwrap();
    key_versions_from(&mac, 2).await;

    let kept = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "secret_envelope",
                &id,
                Some(tag_of(&created[0])),
                json!({"ct": "b"}),
            )],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&kept[0]), RejectedCode::KeyVersionStale);
}

async fn key_versions_from(device: &Device, version: u32) {
    for purpose in ["personal", "history"] {
        let id = format!("{ACCOUNT}/{purpose}/{version}");
        let outcomes = device
            .push(
                ScopeName::Personal,
                vec![write("key.version", &id, None, json!({"suite": "tp1"}))],
            )
            .await
            .unwrap();
        tag_of(&outcomes[0]);
    }
}

#[tokio::test]
async fn an_admin_s_roster_carries_the_stop_reports_into_its_team_keys() {
    use tablepro_sync::api::key_flows::{CaughtUp, Roster, TeamFlows};

    use crate::key_flows::FakeKeyFlows;

    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    let editor = AccountId(Uuid::from_u128(5));
    server.add_team(team, &[(account(), Role::Admin), (editor, Role::Editor)]);
    let admin = device(&server, "dev_admin", true);
    let stopped_seed = Ed25519Seed::generate().unwrap();
    let stopped_row = DeviceRowId("dev_stopped".to_owned());
    server.approve(&stopped_row, stopped_seed.public().unwrap().0);
    let stopped = server.client(editor, stopped_row.clone());
    let version = Version::new(6).unwrap();
    stopped
        .report_stopped(team, version, DpopKey(Arc::new(stopped_seed)))
        .await
        .unwrap();

    let ScopesAnswer::Body { body, .. } = admin.client.scopes(None, admin.proof()).await.unwrap() else {
        panic!("no body");
    };
    let info = body
        .scopes
        .iter()
        .find(|scope| scope.scope == ScopeName::Team(team))
        .unwrap();
    let page = admin.pull(ScopeName::Team(team), None).await.unwrap();
    let roster = Roster::of(info, CaughtUp::from_page(ScopeName::Team(team), &page));
    let flows = FakeKeyFlows::new(
        tablepro_keys::encoding::Origin::parse("https://api.tablepro.app").unwrap(),
        account(),
    );
    flows.add_team(team, Role::Admin, &[]);
    flows.roster_read(team, roster.clone()).await.unwrap();
    let keys = flows.team_keys(team).await.unwrap();

    assert_eq!(roster.stopped.len(), 1);
    assert_eq!(keys.stopped[0].device, stopped_row);
    assert_eq!(keys.stopped[0].version, version);
    assert_eq!(keys.stopped[0].account, editor);
}

#[tokio::test]
async fn an_editor_s_roster_carries_no_stop_reports() {
    use tablepro_sync::api::key_flows::{CaughtUp, Roster};

    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Editor)]);
    let editor = device(&server, "dev_editor", true);
    editor
        .client
        .report_stopped(team, Version::new(2).unwrap(), editor.key.clone())
        .await
        .unwrap();

    let ScopesAnswer::Body { body, .. } = editor.client.scopes(None, editor.proof()).await.unwrap() else {
        panic!("no body");
    };
    let info = body
        .scopes
        .iter()
        .find(|scope| scope.scope == ScopeName::Team(team))
        .unwrap();

    let page = editor.pull(ScopeName::Team(team), None).await.unwrap();
    let roster = Roster::of(info, CaughtUp::from_page(ScopeName::Team(team), &page));

    assert!(roster.caught_up());
    assert!(roster.stopped.is_empty());
    assert_eq!(server.stop_reports(team).len(), 1);
}

#[tokio::test]
async fn a_roster_is_decided_only_with_a_caught_up_pull_of_its_own_team() {
    use tablepro_sync::api::key_flows::{CaughtUp, Roster};

    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    let other = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Editor)]);
    server.add_team(other, &[(account(), Role::Editor)]);
    let mac = device(&server, "dev_mac", true);
    mac.push(
        ScopeName::Team(team),
        vec![write("library_folder", CONNECTION, None, json!({"name": "a"}))],
    )
    .await
    .unwrap();
    let ScopesAnswer::Body { body, .. } = mac.client.scopes(None, mac.proof()).await.unwrap() else {
        panic!("no body");
    };
    let info = body
        .scopes
        .iter()
        .find(|scope| scope.scope == ScopeName::Team(team))
        .unwrap();

    let first = mac.pull(ScopeName::Team(team), None).await.unwrap();
    let elsewhere = mac.pull(ScopeName::Team(other), None).await.unwrap();

    assert!(CaughtUp::from_page(ScopeName::Team(team), &first).is_none());
    assert!(!Roster::of(info, None).caught_up());
    assert!(!Roster::of(info, CaughtUp::from_page(ScopeName::Team(other), &elsewhere)).caught_up());
}

#[tokio::test]
async fn a_cancel_before_approval_needs_the_recovery_key_s_signature() {
    let server = FakeServer::new();
    let new = device(&server, "dev_new", false);
    let id = format!("{ACCOUNT}/8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F78");

    let unsigned = new
        .push(
            ScopeName::Personal,
            vec![write("key.cancel", &id, None, json!({"suite": "tp1"}))],
        )
        .await;
    let signed = new
        .push(
            ScopeName::Personal,
            vec![write("key.cancel", &id, None, json!({"suite": "tp1", "sig": "s"}))],
        )
        .await;

    assert_eq!(unsigned.unwrap_err(), TransportError::DeviceNotApproved);
    tag_of(&signed.unwrap()[0]);
}

#[tokio::test]
async fn a_request_and_its_steps_are_bound_to_their_dpop_keys() {
    let server = FakeServer::new();
    let new = device(&server, "dev_new", false);
    let mac = device(&server, "dev_mac", true);
    let request = "5E2C8B14-7A3D-4F61-9B08-C4D2E6F1A357";
    let step = |name: &str| format!("{request}/{name}");

    let foreign = new
        .push(
            ScopeName::Personal,
            vec![write(
                "key.request",
                request,
                None,
                json!({"suite": "tp1", "dsk": dsk_of(&mac)}),
            )],
        )
        .await
        .unwrap();
    new.push(
        ScopeName::Personal,
        vec![write(
            "key.request",
            request,
            None,
            json!({"suite": "tp1", "dsk": dsk_of(&new)}),
        )],
    )
    .await
    .unwrap();
    let nonce_wrong = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "key.sas",
                &step("nonce"),
                None,
                json!({"suite": "tp1", "dsk": dsk_of(&new)}),
            )],
        )
        .await
        .unwrap();
    let nonce = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "key.sas",
                &step("nonce"),
                None,
                json!({"suite": "tp1", "dsk": dsk_of(&mac)}),
            )],
        )
        .await
        .unwrap();
    let reveal_by_approver = mac
        .push(
            ScopeName::Personal,
            vec![write("key.sas", &step("reveal"), None, json!({"suite": "tp1"}))],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&foreign[0]), RejectedCode::WriterBound);
    assert_eq!(rejected(&nonce_wrong[0]), RejectedCode::WriterBound);
    tag_of(&nonce[0]);
    assert_eq!(rejected(&reveal_by_approver[0]), RejectedCode::WriterBound);
}

#[tokio::test]
async fn a_team_version_wrap_and_ring_are_bound_to_their_signer() {
    let server = FakeServer::new();
    let team = TeamId(Uuid::new_v4());
    server.add_team(team, &[(account(), Role::Owner)]);
    let mac = device(&server, "dev_mac", true);
    let owner = tablepro_keys::encoding::uuid_to_wire(team.0);
    let stranger = "019A6B30-1D27-7E9A-8C44-2F5B7A1E0C63";

    let as_other = mac
        .push(
            ScopeName::Team(team),
            vec![write(
                "key.version",
                &format!("{owner}/team/1"),
                None,
                json!({"suite": "tp1", "signer": stranger}),
            )],
        )
        .await
        .unwrap();
    let set = mac
        .push(
            ScopeName::Team(team),
            vec![
                write(
                    "key.version",
                    &format!("{owner}/team/2"),
                    None,
                    json!({"suite": "tp1", "signer": ACCOUNT}),
                ),
                write("key.ring", &format!("{owner}/team/2"), None, json!({"suite": "tp1"})),
            ],
        )
        .await
        .unwrap();
    let wrap = format!("{owner}/team/2/account/{ACCOUNT}/1");
    let wrapped_as_other = mac
        .push(
            ScopeName::Team(team),
            vec![write(
                "key.wrap",
                &wrap,
                None,
                json!({"suite": "tp1", "wrapper": stranger}),
            )],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&as_other[0]), RejectedCode::WriterBound);
    tag_of(&set[0]);
    tag_of(&set[1]);
    assert_eq!(rejected(&wrapped_as_other[0]), RejectedCode::WriterBound);
}

#[tokio::test]
async fn sign_out_under_a_reset_s_dsk_ends_that_reset() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let other = device(&server, "dev_other", true);
    let reset = format!("{ACCOUNT}/8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F78");
    let body = json!({
        "suite": "tp1",
        "account": {"suite": "tp1", "kind": 2},
        "device": {"suite": "tp1", "dsk": dsk_of(&mac)},
    });
    mac.push(ScopeName::Personal, vec![write("key.reset", &reset, None, body)])
        .await
        .unwrap();

    other.client.revoke_key_device(other.key.clone()).await.unwrap();
    let kept = server
        .stored(ScopeOwner::Personal(account()), "key.reset", &reset)
        .unwrap()
        .deleted;
    mac.client.revoke_key_device(mac.key.clone()).await.unwrap();
    let ended = server
        .stored(ScopeOwner::Personal(account()), "key.reset", &reset)
        .unwrap()
        .deleted;

    assert_eq!(kept, None);
    assert_eq!(ended, Some(DeletedReason::User));
}

// 0051, Resets: kind 2 comes from a row its proof makes approved, kind 3 from one it does not, and the proposed
// device certificate names the proof's key.
#[tokio::test]
async fn a_reset_proposal_is_judged_by_the_row_s_standing_and_its_proof() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let signed_in = device(&server, "dev_new", false);
    let fresh_proof = Device {
        client: mac.client.clone(),
        key: DpopKey(Arc::new(Ed25519Seed::generate().unwrap())),
    };
    let fresh_dsk = dsk_of(&fresh_proof);
    let proposal = |id: &str, kind: u64, dsk: &str| {
        write(
            "key.reset",
            &format!("{ACCOUNT}/{id}"),
            None,
            json!({
                "suite": "tp1",
                "account": {"suite": "tp1", "kind": kind},
                "device": {"suite": "tp1", "dsk": dsk},
            }),
        )
    };

    let kind_2_fresh_keys = fresh_proof
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F71", 2, &fresh_dsk)],
        )
        .await
        .unwrap();
    let kind_3_approved = mac
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F72", 3, &dsk_of(&mac))],
        )
        .await
        .unwrap();
    let kind_2_signed_in = signed_in
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F73", 2, &dsk_of(&signed_in))],
        )
        .await
        .unwrap();
    let another_dsk = mac
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F74", 2, &fresh_dsk)],
        )
        .await
        .unwrap();
    let kind_3_signed_in = signed_in
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F75", 3, &dsk_of(&signed_in))],
        )
        .await
        .unwrap();
    let kind_2_approved = mac
        .push(
            ScopeName::Personal,
            vec![proposal("8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F76", 2, &dsk_of(&mac))],
        )
        .await
        .unwrap();

    assert_eq!(rejected(&kind_2_fresh_keys[0]), RejectedCode::BadStatement);
    assert_eq!(rejected(&kind_3_approved[0]), RejectedCode::BadStatement);
    assert_eq!(rejected(&kind_2_signed_in[0]), RejectedCode::BadStatement);
    assert_eq!(rejected(&another_dsk[0]), RejectedCode::WriterBound);
    tag_of(&kind_3_signed_in[0]);
    tag_of(&kind_2_approved[0]);
}

// 0114, What the server checks: a personal data kind only as a sealed body under a wire id and the current personal
// key version, never deleted, and only from a client that asks for sealed records.
#[tokio::test]
async fn a_personal_record_is_taken_only_sealed_under_a_wire_id_and_the_current_key_version() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let created = mac.push(ScopeName::Personal, vec![sealed_tag(&server)]).await.unwrap();
    let wire = keys().wire_id("tag", CONNECTION);
    let tag = tag_of(&created[0]);
    // A device of the account that holds versions 1 to 3 seals under each.
    let at = |kv: u32| {
        let mut keys = keys();
        keys.newest = Version::new(3).unwrap();
        keys.seal_one(
            "tag",
            CONNECTION,
            Version::new(kv).unwrap(),
            Version::FIRST,
            tablepro_sync::api::key_flows::RecordBody::Fields(json!({"name": "b"})),
        )
    };
    let mut extra = at(1);
    extra["x"] = json!(1);
    let mut short_nonce = at(1);
    short_nonce["nonce"] = json!("AAAA");

    let refused = mac
        .push(
            ScopeName::Personal,
            vec![
                write(
                    "connection",
                    &keys().wire_id("connection", CONNECTION),
                    None,
                    json!({"name": "plain"}),
                ),
                delete("tag", &wire, Some(tag.clone())),
                write("group", &keys().wire_id("group", CONNECTION), None, extra),
                write(
                    "saved_query",
                    &keys().wire_id("saved_query", CONNECTION),
                    None,
                    short_nonce,
                ),
                write("tag", CONNECTION, None, at(1)),
            ],
        )
        .await
        .unwrap();
    server.set_personal_version(account(), 2);
    let stale = mac
        .push(ScopeName::Personal, vec![write("tag", &wire, Some(tag.clone()), at(1))])
        .await
        .unwrap();
    let unknown = mac
        .push(ScopeName::Personal, vec![write("tag", &wire, Some(tag), at(3))])
        .await
        .unwrap();

    let codes: Vec<RejectedCode> = refused.iter().map(rejected).collect();
    assert_eq!(
        codes,
        [
            RejectedCode::SealedRequired,
            RejectedCode::SealedRequired,
            RejectedCode::SealedRequired,
            RejectedCode::SealedRequired,
            RejectedCode::BadRecordId,
        ]
    );
    assert_eq!(rejected(&stale[0]), RejectedCode::KeyVersionStale);
    assert_eq!(rejected(&unknown[0]), RejectedCode::KeyVersionUnknown);
}

// 0114, Clients ask for sealed records: without the header an approved pull serves no personal data kind and a push of
// one is refused; the cursor it got expires once the header comes. With it a plaintext row is skipped and a sealed
// create over it applies.
#[tokio::test]
async fn a_client_that_asks_for_no_sealed_records_gets_none_and_its_cursor_expires_once_it_asks() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    mac.push(ScopeName::Personal, vec![sealed_tag(&server)]).await.unwrap();
    mac.push(
        ScopeName::Personal,
        vec![write("key.account", &member(1), None, json!({"suite": "tp1"}))],
    )
    .await
    .unwrap();
    let older = Device {
        client: mac.client.clone().without_sealed_header(),
        key: mac.key.clone(),
    };

    let (seen, cursor) = older.pull_all(ScopeName::Personal).await;
    let pushed = older
        .push(ScopeName::Personal, vec![sealed_tag(&server)])
        .await
        .unwrap();
    let expired = mac.pull(ScopeName::Personal, Some(cursor)).await.unwrap_err();
    server.plant(
        ScopeOwner::Personal(account()),
        tablepro_records::Kind::Group,
        &keys().wire_id("group", CONNECTION),
        json!({"name": "plaintext an older task wrote"}),
    );
    let (with_header, _) = mac.pull_all(ScopeName::Personal).await;
    let over = mac
        .push(
            ScopeName::Personal,
            vec![write(
                "group",
                &keys().wire_id("group", CONNECTION),
                None,
                keys().seal_one(
                    "group",
                    CONNECTION,
                    Version::FIRST,
                    Version::FIRST,
                    tablepro_sync::api::key_flows::RecordBody::Fields(json!({"name": "g"})),
                ),
            )],
        )
        .await
        .unwrap();

    assert_eq!(seen, [member(1)]);
    assert_eq!(rejected(&pushed[0]), RejectedCode::SealedRequired);
    assert_eq!(expired, TransportError::CursorExpired);
    assert_eq!(with_header.len(), 2, "{with_header:?}");
    assert!(!with_header.contains(&keys().wire_id("group", CONNECTION)));
    tag_of(&over[0]);
}

#[tokio::test]
async fn the_scopes_body_lists_sealed_records_until_the_server_is_an_older_release() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let listed = |answer: ScopesAnswer| match answer {
        ScopesAnswer::Body { body, .. } => body.capabilities,
        ScopesAnswer::NotModified => panic!("a body"),
    };

    let now = listed(mac.client.scopes(None, mac.proof()).await.unwrap());
    server.set_sealed_records(false);
    let older = listed(mac.client.scopes(None, mac.proof()).await.unwrap());

    assert_eq!(now, ["sealed_records"]);
    assert!(older.is_empty());
}

// 0152, What the server checks. No key sealed this: the server looks only at its shape, a 12-byte nonce and 128 padded
// bytes with the tag.
fn body(kv: u32) -> Value {
    json!({"suite": "tp1", "kv": kv, "nonce": "A".repeat(16), "ct": "A".repeat(192)})
}

fn folder(base: Option<ChangeTag>, fields: Value) -> Change {
    write("library_folder", CONNECTION, base, fields)
}

fn marker(kv: u32) -> Change {
    write("library_state", "state", None, body(kv))
}

fn plant_version(server: &FakeServer, holder: Option<AccountId>, version: u32) {
    let scope = ScopeOwner::Team(team());
    let owner = tablepro_keys::encoding::uuid_to_wire(team().0);
    server.plant(
        scope,
        tablepro_records::Kind::KeyVersion,
        &format!("{owner}/team/{version}"),
        json!({"suite": "tp1"}),
    );
    if let Some(holder) = holder {
        server.plant(
            scope,
            tablepro_records::Kind::KeyWrap,
            &format!("{owner}/team/{version}/account/{}/1", holder.to_wire()),
            json!({"suite": "tp1"}),
        );
    }
}

// A team the account is in as `role`, with a team key at version 2 the account holds.
fn library_server(role: Role, library: LibraryState) -> (Arc<FakeServer>, Device) {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), role)]);
    server.set_sealed_library(true);
    server.set_library(team(), Some(library));
    plant_version(&server, Some(account()), 1);
    plant_version(&server, Some(account()), 2);
    let mac = device(&server, "dev_mac", true);
    (server, mac)
}

async fn one(device: &Device, change: Change) -> ChangeOutcome {
    device
        .push(ScopeName::Team(team()), vec![change])
        .await
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn an_off_library_takes_plaintext_until_the_install_s_date_and_nothing_sealed() {
    let (server, mac) = library_server(Role::Owner, LibraryState::Off);

    let plain = tag_of(&one(&mac, folder(None, json!({"name": "a"}))).await);
    assert_eq!(
        rejected(&one(&mac, folder(Some(plain.clone()), body(2))).await),
        RejectedCode::LibraryNotSealed
    );
    assert_eq!(rejected(&one(&mac, marker(2)).await), RejectedCode::LibraryNotSealed);

    server.require_sealed(team());
    assert_eq!(
        rejected(&one(&mac, folder(Some(plain.clone()), json!({"name": "b"}))).await),
        RejectedCode::SealedRequired
    );
    tag_of(&one(&mac, delete("library_folder", CONNECTION, Some(plain))).await);
}

#[tokio::test]
async fn a_sealed_library_takes_only_a_sealed_body_under_the_current_key_of_an_account_that_holds_it() {
    let (server, mac) = library_server(Role::Editor, LibraryState::Sealed);

    let mut long = body(2);
    long["name"] = json!("a");
    for change in [
        folder(None, json!({"name": "a"})),
        folder(None, long),
        delete("library_folder", CONNECTION, None),
    ] {
        assert_eq!(rejected(&one(&mac, change).await), RejectedCode::SealedRequired);
    }
    assert_eq!(
        rejected(&one(&mac, folder(None, body(1))).await),
        RejectedCode::KeyVersionStale
    );
    assert_eq!(
        rejected(&one(&mac, folder(None, body(3))).await),
        RejectedCode::KeyVersionUnknown
    );
    server.set_rotation_due(team(), true);
    assert_eq!(
        rejected(&one(&mac, folder(None, body(1))).await),
        RejectedCode::RotationDue
    );
    server.set_rotation_due(team(), false);
    tag_of(&one(&mac, folder(None, body(2))).await);

    plant_version(&server, None, 3);
    assert_eq!(
        rejected(&one(&mac, write("library_query", CONNECTION, None, body(3))).await),
        RejectedCode::Role
    );
}

#[tokio::test]
async fn the_marker_is_the_owner_s_or_the_first_writer_s_in_a_team_created_encrypted() {
    let (server, editor) = library_server(Role::Editor, LibraryState::Sealing);

    assert_eq!(rejected(&one(&editor, marker(2)).await), RejectedCode::Role);
    assert_eq!(
        rejected(&one(&editor, write("library_state", "other", None, body(2))).await),
        RejectedCode::BadRecordId
    );
    let personal = editor.push(ScopeName::Personal, vec![marker(2)]).await.unwrap();
    assert_eq!(rejected(&personal[0]), RejectedCode::KindNotInScope);

    server.set_library(team(), Some(LibraryState::Sealed));
    let stored = tag_of(&one(&editor, marker(2)).await);
    let again = write("library_state", "state", Some(stored), body(2));
    assert_eq!(rejected(&one(&editor, again.clone()).await), RejectedCode::Role);
    server.set_role(team(), account(), Some(Role::Owner));
    tag_of(&one(&editor, again).await);
}

#[tokio::test]
async fn a_sealed_item_needs_an_approved_device_and_a_build_with_no_header_sees_no_such_team() {
    let (server, mac) = library_server(Role::Owner, LibraryState::Sealed);
    let pending = device(&server, "dev_new", false);
    let older = Device {
        client: mac.client.clone().without_library_header(),
        key: mac.key.clone(),
    };

    let unapproved = pending.push(ScopeName::Team(team()), vec![folder(None, body(2))]).await;
    let plain = pending
        .push(ScopeName::Team(team()), vec![folder(None, json!({"name": "a"}))])
        .await
        .unwrap();
    let pulled = older.pull(ScopeName::Team(team()), None).await;
    let pushed = older.push(ScopeName::Team(team()), vec![folder(None, body(2))]).await;
    let account_push = |kind: u8| {
        older.push(
            ScopeName::Personal,
            vec![write(
                "key.account",
                &member(2),
                None,
                json!({"suite": "tp1", "kind": kind}),
            )],
        )
    };
    let refused = [account_push(0).await, account_push(1).await, account_push(2).await];
    let ScopesAnswer::Body { body: seen, .. } = older.client.scopes(None, older.proof()).await.unwrap() else {
        panic!("a body");
    };

    assert_eq!(unapproved.unwrap_err(), TransportError::DeviceNotApproved);
    assert_eq!(rejected(&plain[0]), RejectedCode::SealedRequired);
    assert_eq!(pulled.unwrap_err(), TransportError::NotFound);
    assert_eq!(pushed.unwrap_err(), TransportError::NotFound);
    let refused = refused.map(|answer| match answer {
        Err(TransportError::Server { status, code, .. }) => (status, code),
        other => panic!("a whole refusal, not {other:?}"),
    });
    assert_eq!(
        refused,
        [403, 503, 403].map(|status| (status, "library_sealed".to_owned()))
    );
    assert!(seen.scopes.iter().all(|scope| scope.scope != ScopeName::Team(team())));
}

#[tokio::test]
async fn the_write_that_leaves_no_unsealed_item_ends_the_conversion_and_empties_the_tombstones() {
    let (server, mac) = library_server(Role::Owner, LibraryState::Off);
    let first = tag_of(&one(&mac, folder(None, json!({"name": "a"}))).await);
    let gone = tag_of(
        &one(
            &mac,
            write("library_query", CONNECTION, None, json!({"name": "q", "query": "1"})),
        )
        .await,
    );
    tag_of(&one(&mac, delete("library_query", CONNECTION, Some(gone))).await);

    server.start_sealing(team(), body(2));
    assert_eq!(server.library(team()), Some(LibraryState::Sealing));
    tag_of(&one(&mac, folder(Some(first), body(2))).await);

    assert_eq!(server.library(team()), Some(LibraryState::Sealed));
    let scope = ScopeOwner::Team(team());
    assert_eq!(server.stored(scope, "library_query", CONNECTION).unwrap().fields, None);
    assert_eq!(
        server.stored(scope, "library_folder", CONNECTION).unwrap().fields,
        Some(body(2))
    );
}

fn proposal(device: &Device, id: &str, kind: u64, av: u32) -> Change {
    let body = json!({
        "suite": "tp1",
        "av": av,
        "account": {"suite": "tp1", "kind": kind},
        "device": {"suite": "tp1", "dsk": dsk_of(device)},
    });
    write("key.reset", &format!("{ACCOUNT}/{id}"), None, body)
}

fn certificate(av: u32, kind: u64) -> Change {
    write("key.account", &member(av), None, json!({"suite": "tp1", "kind": kind}))
}

fn is_live(server: &FakeServer, owner: ScopeOwner, kind: &str, id: &str) -> bool {
    server
        .stored(owner, kind, id)
        .is_some_and(|record| record.deleted.is_none())
}

const RESET: &str = "8A41C3E2-5B6D-4F7A-9C10-2E3D4B5A6F71";

// A team `account` holds the key of at `av`.
fn team_held_at(server: &FakeServer, id: u128, av: u32) -> TeamId {
    let team = TeamId(Uuid::from_u128(id));
    server.add_team(team, &[(account(), Role::Owner)]);
    let version = format!("{}/team/1", tablepro_keys::encoding::uuid_to_wire(team.0));
    server.plant(
        ScopeOwner::Team(team),
        tablepro_records::Kind::KeyVersion,
        &version,
        json!({"suite": "tp1", "signer": ACCOUNT, "signer_av": av}),
    );
    team
}

fn someone() -> AccountId {
    AccountId(Uuid::new_v4())
}

async fn is_due(device: &Device, team: TeamId) -> bool {
    let body = device.client.scopes(None, device.proof()).await.unwrap();
    let ScopesAnswer::Body { body, .. } = body else {
        panic!("no body");
    };
    body.scopes
        .iter()
        .any(|info| info.scope == ScopeName::Team(team) && info.rotation_due)
}

#[tokio::test]
async fn a_key_change_ends_the_reset_it_overtakes_and_marks_the_teams_held_under_the_old_keys() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let owner = ScopeOwner::Personal(account());
    mac.push(ScopeName::Personal, vec![certificate(1, 0)]).await.unwrap();
    let (held, held_before) = (team_held_at(&server, 0x7EA5, 1), team_held_at(&server, 0x7EA6, 5));
    let reset = format!("{ACCOUNT}/{RESET}");
    mac.push(ScopeName::Personal, vec![proposal(&mac, RESET, 2, 3)])
        .await
        .unwrap();

    mac.push(ScopeName::Personal, vec![certificate(2, 1)]).await.unwrap();
    let below = is_live(&server, owner, "key.reset", &reset);
    let due = (is_due(&mac, held).await, is_due(&mac, held_before).await);
    mac.push(ScopeName::Personal, vec![certificate(3, 1)]).await.unwrap();

    assert!(below);
    assert_eq!(due, (true, false));
    assert!(!is_live(&server, owner, "key.reset", &reset));
}

// Who holds a team's key follows its signer and the wraps, from an earlier `av` too, while the identity key stays.
#[tokio::test]
async fn a_key_change_marks_a_team_whose_key_a_holder_wrapped_to_the_account() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    for certificate in [certificate(1, 0), certificate(2, 1)] {
        mac.push(ScopeName::Personal, vec![certificate]).await.unwrap();
    }
    let (signer, between, stranger) = (someone(), someone(), someone());
    let signed_earlier = team_held_at(&server, 0x7EA5, 1);
    let wrapped = |id: u128, by: AccountId| {
        let team = TeamId(Uuid::from_u128(id));
        server.add_team(team, &[(account(), Role::Owner)]);
        let version = format!("{}/team/1", tablepro_keys::encoding::uuid_to_wire(team.0));
        let plant = |kind, id: &str, fields| server.plant(ScopeOwner::Team(team), kind, id, fields);
        plant(
            tablepro_records::Kind::KeyVersion,
            &version,
            json!({"suite": "tp1", "signer": signer.to_wire(), "signer_av": 1}),
        );
        for (from, to) in [(by, account()), (signer, between)] {
            plant(
                tablepro_records::Kind::KeyWrap,
                &format!("{version}/account/{}/1", to.to_wire()),
                json!({"suite": "tp1", "wrapper": from.to_wire(), "wrapper_av": 1}),
            );
        }
        team
    };
    let by_holder = wrapped(0x7EA6, between);
    let by_stranger = wrapped(0x7EA7, stranger);
    let teams = [signed_earlier, by_holder, by_stranger];

    mac.push(ScopeName::Personal, vec![certificate(3, 2)]).await.unwrap();
    let mut due = Vec::new();
    for team in teams {
        due.push(is_due(&mac, team).await);
        server.set_rotation_due(team, false);
    }
    mac.push(ScopeName::Personal, vec![certificate(4, 1)]).await.unwrap();
    let mut due_after_a_reset = Vec::new();
    for team in teams {
        due_after_a_reset.push(is_due(&mac, team).await);
    }

    assert_eq!(due, [true, true, false]);
    assert_eq!(due_after_a_reset, [false, false, false]);
}

#[tokio::test]
async fn a_cancel_ends_the_reset_it_names() {
    let server = FakeServer::new();
    let mac = device(&server, "dev_mac", true);
    let reset = format!("{ACCOUNT}/{RESET}");
    mac.push(ScopeName::Personal, vec![proposal(&mac, RESET, 2, 2)])
        .await
        .unwrap();

    mac.push(
        ScopeName::Personal,
        vec![write("key.cancel", &reset, None, json!({"suite": "tp1"}))],
    )
    .await
    .unwrap();

    assert!(!is_live(&server, ScopeOwner::Personal(account()), "key.reset", &reset));
}

#[tokio::test]
async fn an_activation_that_starts_empty_leaves_its_own_row_and_the_account_s_certificates_and_versions() {
    let server = FakeServer::new();
    let owner = ScopeOwner::Personal(account());
    let mac = device(&server, "dev_mac", true);
    mac.push(ScopeName::Personal, vec![certificate(1, 0)]).await.unwrap();
    key_versions(&mac, 1).await;
    mac.push(ScopeName::Personal, vec![sealed_tag(&server)]).await.unwrap();
    let new = device(&server, "dev_new", false);
    new.push(ScopeName::Personal, vec![proposal(&new, RESET, 3, 2)])
        .await
        .unwrap();

    let own = format!("{ACCOUNT}/7B31C3E2-5B6D-4F7A-9C10-2E3D4B5A6F71/2");
    let device_certificate = write("key.device", &own, None, json!({"suite": "tp1", "dsk": dsk_of(&new)}));
    new.push(ScopeName::Personal, vec![certificate(2, 3), device_certificate])
        .await
        .unwrap();

    assert!(!is_live(&server, owner, "tag", &keys().wire_id("tag", CONNECTION)));
    assert!(!is_live(&server, owner, "key.reset", &format!("{ACCOUNT}/{RESET}")));
    assert!(is_live(&server, owner, "key.account", &member(1)));
    assert!(is_live(&server, owner, "key.version", &format!("{ACCOUNT}/personal/1")));
    assert!(is_live(&server, owner, "key.device", &own));
    assert_eq!(
        mac.pull(ScopeName::Personal, None).await.unwrap_err(),
        TransportError::DeviceRemoved
    );
    assert!(server.is_approved(&new.client.device_row));
}
