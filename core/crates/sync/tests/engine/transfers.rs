// What a pass does on a link that cuts calls off or a proxy that takes smaller bodies than the server (0105).

use std::sync::Arc;

use serde_json::json;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_sync::api::ids::{RecordKey, ScopeName};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{Row, RowKey};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use uuid::Uuid;

use super::harness::{DeviceBuilder, MemoryAdapter, StoreFile, account, id, stored_personal};

fn team() -> TeamId {
    TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00BB))
}

#[tokio::test]
async fn a_scope_the_network_cuts_off_leaves_the_other_scopes_to_pull_and_push() {
    let server = FakeServer::new();
    server.add_team(team(), &[(account(), Role::Owner)]);
    let scope = ScopeName::Team(team());
    let queries = MemoryAdapter::new(Kind::LibraryQuery, "team_library", StoreFile::new());
    let mac = DeviceBuilder::new(&server, "dev_mac")
        .adapter(scope, Arc::clone(&queries))
        .build()
        .await;
    mac.sync().await;
    mac.connections.put(&id(1), json!({"name": "Prod"}));
    queries.put("q1", json!({"name": "Report", "query": "select 1", "sort_order": 1}));
    mac.wire.cut_next_pull(ScopeName::Personal);

    let cut = mac.pass().await;
    let team_copy = server.stored(ScopeOwner::of(scope, account()), "library_query", "q1");
    let personal_copy = stored_personal(&server, "connection", &id(1));
    let again = mac.pass().await;

    assert_eq!(cut.unwrap_err().code(), "sync.network");
    assert!(team_copy.is_some());
    assert!(personal_copy.is_none());
    assert!(again.is_ok(), "{again:?}");
    assert!(stored_personal(&server, "connection", &id(1)).is_some());
}

// Smaller pages after a pull the network cut off, and the server's own size again after a pass with no cut.
#[tokio::test]
async fn a_cut_off_pull_asks_for_smaller_pages_until_a_pass_goes_through_whole() {
    let server = FakeServer::new();
    let mac = DeviceBuilder::new(&server, "dev_mac").build().await;
    mac.sync().await;
    mac.wire.cut_next_pull(ScopeName::Personal);

    let cut = mac.pass().await;
    let before = mac.wire.limits.lock().unwrap().len();
    mac.sync().await;
    let smaller = mac.wire.limits.lock().unwrap()[before..].to_vec();
    mac.sync().await;
    let whole = mac.wire.limits.lock().unwrap().last().copied();

    assert!(cut.is_err());
    assert!(smaller.contains(&Some(250)), "{smaller:?}");
    assert!(smaller.iter().all(|limit| *limit == Some(250)), "{smaller:?}");
    assert_eq!(whole, Some(None));
}

// A proxy that takes smaller bodies than the server's limit: the batch goes in halves until each fits, and a change
// too large alone is refused as too large, so the rest still go and the same body is not sent every poll.
#[tokio::test]
async fn a_batch_a_proxy_refuses_as_too_large_goes_in_halves_and_a_change_too_large_alone_is_refused() {
    let server = FakeServer::new();
    let mac = DeviceBuilder::new(&server, "dev_mac").build().await;
    mac.sync().await;
    for n in 1..=8 {
        mac.connections.put(
            &id(n),
            json!({"name": format!("Prod {n}"), "icon_name": "x".repeat(2_000)}),
        );
    }
    mac.connections
        .put(&id(9), json!({"name": "Huge", "icon_name": "x".repeat(40_000)}));
    mac.wire.proxy_takes_bodies_up_to(12_000);

    let report = mac.sync().await;
    let sent = mac.wire.pushed();
    let again = mac.sync().await;

    for n in 1..=8 {
        assert!(stored_personal(&server, "connection", &id(n)).is_some(), "{n}");
    }
    assert!(stored_personal(&server, "connection", &id(9)).is_none());
    assert!(sent.iter().all(|kinds| kinds.len() <= 5), "{sent:?}");
    assert_eq!(report.refused, vec![(key(&id(9)), "too_large".to_owned())]);
    let Some(Row::Refused(refused)) = mac.row(RowKey::Refused(key(&id(9)))).await else {
        panic!("the change too large alone is not kept as refused");
    };
    assert_eq!(refused.code, "too_large");
    assert_eq!(again.pushed, 0);
    assert_eq!(mac.wire.pushed().len(), sent.len());
}

fn key(record: &str) -> RecordKey {
    RecordKey::new(ScopeName::Personal, Kind::Connection, record)
}
