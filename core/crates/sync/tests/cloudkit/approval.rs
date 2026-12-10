// Nothing waits for the person on iCloud (0114, Approvals): a pulled change lands on pull, a connection new to the
// device lands whole, and the rows a build before 0114 left settle at the start of the next pass.

use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_sync::api::control::{PassReason, SyncControl};
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::state::{ApprovalDecision, ApprovalRow, HeldReason, HeldRow, LegacyMirrorRow, Row, Table};
use tablepro_sync::api::transport::PulledRecord;

use crate::support::{A, B, C, Rig, key, projected};

fn prod(host: &str, port: i64) -> Value {
    json!({"name": "prod", "host": host, "port": port})
}

fn asked(id: &str, field: &str, pulled: Value, decision: ApprovalDecision) -> Row {
    Row::Approval(ApprovalRow {
        key: key(Kind::Connection, id),
        field: field.to_owned(),
        pulled,
        decision,
    })
}

// A record a build before 0114 held whole: its base and its held copy are the pulled one, and the store lacks it.
async fn held_whole(rig: &Rig, id: &str, decision: ApprovalDecision) -> Vec<Row> {
    let base = rig.base(Kind::Connection, id).await.unwrap();
    rig.store(Kind::Connection).remove(id);
    let pulled = base.fields.clone().unwrap();
    vec![
        Row::Held(HeldRow {
            key: key(Kind::Connection, id),
            reason: HeldReason::AwaitingApproval,
            record: PulledRecord {
                kind: KindName::of(Kind::Connection),
                record_id: id.to_owned(),
                tag: base.tag,
                fields: Some(pulled.clone()),
                fields_json: None,
                deleted: None,
                service: None,
            },
        }),
        asked(id, "/host", pulled["host"].clone(), decision),
    ]
}

fn prior(id: &str) -> Row {
    Row::LegacyMirror(LegacyMirrorRow {
        item: format!("prior/connection/{id}"),
        value: vec![0, 0, 0, 0, 0, 0, 0, 2, b'{', b'}'],
    })
}

#[tokio::test]
async fn a_pulled_host_applies_on_pull_and_nothing_goes_back_over_it() {
    let rig = Rig::new().await;
    rig.save_elsewhere(Kind::Connection, A, &prod("db.internal", 5432));
    rig.fetch().await.unwrap();
    let moved = json!({"name": "prod 2", "host": "elsewhere.example.com", "port": 6432});
    rig.save_elsewhere(Kind::Connection, A, &moved);

    rig.fetch().await.unwrap();
    let pushed = rig.push().await.unwrap();

    let pulled = projected(Kind::Connection, A, &moved);
    assert_eq!(rig.store(Kind::Connection).fields(A), Some(pulled.clone()));
    assert!(rig.rows(Table::Approvals).await.is_empty());
    assert_eq!(pushed.queued, 0);
    assert_eq!(rig.zone_fields(Kind::Connection, A), Some(pulled));
}

#[tokio::test]
async fn a_connection_new_to_the_device_lands_whole_on_the_pass_that_pulls_it() {
    let rig = Rig::new().await;
    rig.save_elsewhere(Kind::Connection, A, &prod("db.example.com", 5432));
    let sync = rig.sync(None);

    sync.run_pass(PassReason::Launch).await.unwrap();
    let status = sync.status();
    let pushed = sync.run_pass(PassReason::Poll).await.unwrap().push;

    assert_eq!(
        rig.store(Kind::Connection).fields(A),
        Some(projected(Kind::Connection, A, &prod("db.example.com", 5432)))
    );
    assert!(rig.held(Kind::Connection, A).await.is_none());
    assert_eq!(status.waiting_approvals, 0);
    assert!(sync.approvals().await.unwrap().is_empty());
    assert_eq!(pushed.queued, 0);
}

// The value that waited lands, the value a refusal kept goes up as the person's edit, and a record held whole lands
// whole whether it waited or was refused, so nothing reads its absence from the store as a deletion made here.
#[tokio::test]
async fn rows_an_earlier_build_left_land_what_waited_and_send_what_was_refused() {
    let rig = Rig::new().await;
    rig.save_elsewhere(Kind::Connection, A, &prod("db.internal", 5432));
    rig.fetch().await.unwrap();
    rig.save_elsewhere(Kind::Connection, A, &prod("db2.internal", 6432));
    rig.save_elsewhere(Kind::Connection, B, &prod("db.b", 5432));
    rig.save_elsewhere(Kind::Connection, C, &prod("db.c", 5432));
    rig.fetch().await.unwrap();
    rig.store(Kind::Connection)
        .put(A, projected(Kind::Connection, A, &prod("db.internal", 5432)));
    let mut left = vec![
        asked(
            A,
            "/host",
            json!("db2.internal"),
            ApprovalDecision::Waiting {
                kept: Some(json!("db.internal")),
            },
        ),
        asked(
            A,
            "/port",
            json!(6432),
            ApprovalDecision::Rejected { local: json!(5432) },
        ),
        prior(A),
    ];
    left.extend(
        held_whole(
            &rig,
            B,
            ApprovalDecision::Waiting {
                kept: Some(Value::Null),
            },
        )
        .await,
    );
    left.extend(held_whole(&rig, C, ApprovalDecision::Rejected { local: Value::Null }).await);
    rig.put_rows(left).await;
    let sync = rig.sync(None);

    sync.run_pass(PassReason::Launch).await.unwrap();

    let settled = projected(Kind::Connection, A, &prod("db2.internal", 5432));
    assert_eq!(rig.store(Kind::Connection).fields(A), Some(settled.clone()));
    assert_eq!(rig.zone_fields(Kind::Connection, A), Some(settled));
    for (id, host) in [(B, "db.b"), (C, "db.c")] {
        let pulled = projected(Kind::Connection, id, &prod(host, 5432));
        assert_eq!(rig.store(Kind::Connection).fields(id), Some(pulled.clone()), "{id}");
        assert_eq!(rig.zone_fields(Kind::Connection, id), Some(pulled), "{id}");
    }
    assert!(rig.rows(Table::Approvals).await.is_empty());
    assert!(rig.rows(Table::Held).await.is_empty());
    assert!(rig.rows(Table::LegacyMirror).await.iter().all(|row| match row {
        Row::LegacyMirror(row) => !row.item.starts_with("prior/"),
        _ => true,
    }));
    assert_eq!(sync.status().waiting_approvals, 0);
}

#[tokio::test]
async fn a_record_its_store_cannot_read_keeps_what_an_earlier_build_left_for_a_later_pass() {
    let rig = Rig::new().await;
    rig.save_elsewhere(Kind::Connection, A, &prod("db.internal", 5432));
    rig.fetch().await.unwrap();
    rig.save_elsewhere(Kind::Connection, A, &prod("db2.internal", 5432));
    rig.fetch().await.unwrap();
    let kept = projected(Kind::Connection, A, &prod("db.internal", 5432));
    rig.put_rows(vec![asked(
        A,
        "/host",
        json!("db2.internal"),
        ApprovalDecision::Waiting {
            kept: Some(json!("db.internal")),
        },
    )])
    .await;
    rig.store(Kind::Connection).make_unreadable(A);
    let sync = rig.sync(None);

    sync.run_pass(PassReason::Launch).await.unwrap();
    let left = rig.rows(Table::Approvals).await.len();
    let listed = sync.approvals().await.unwrap();
    let counted = sync.status().waiting_approvals;
    rig.store(Kind::Connection).put(A, kept);
    sync.run_pass(PassReason::Poll).await.unwrap();

    let landed = projected(Kind::Connection, A, &prod("db2.internal", 5432));
    assert_eq!(left, 1);
    assert!(listed.is_empty());
    assert_eq!(counted, 0);
    assert_eq!(rig.store(Kind::Connection).fields(A), Some(landed.clone()));
    assert!(rig.rows(Table::Approvals).await.is_empty());
    assert_eq!(rig.zone_fields(Kind::Connection, A), Some(landed));
}
