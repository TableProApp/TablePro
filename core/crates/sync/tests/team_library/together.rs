// What a live session asks of a vault: whether its query may be edited together, and the saved copy it starts from
// (0164).

use serde_json::json;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamLibraryControl, TeamQuery};

use crate::harness::account;
use crate::support::{Mac, item, lower, owner, query, team, team_server, uuid};

async fn saved(mac: &Mac, id: &str) -> Option<(String, String, String)> {
    let saved = mac.device.sync.saved_vault_query(team(), id).await.unwrap()?;
    Some((saved.record_id, saved.change_tag, saved.text))
}

#[tokio::test]
async fn a_query_is_edited_together_by_who_may_change_it_while_the_vault_takes_writes() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let may = async || {
        mac.device.sync().await;
        mac.device.sync.vault_editing(team()).map(|editing| editing.together)
    };
    assert!(
        mac.device
            .sync
            .vault_editing(team())
            .is_none_or(|editing| !editing.together)
    );

    // A server from before live editing.
    assert_eq!(may().await, Some(false));
    server.set_live_editing(team(), true);
    assert_eq!(may().await, Some(true));
    server.set_role(team(), account(), Some(Role::Member));
    assert_eq!(may().await, Some(false));
    server.set_role(team(), account(), Some(Role::Admin));
    assert_eq!(may().await, Some(true));
    server.set_lapsed(true);
    assert_eq!(may().await, Some(false));
}

// Every device has to name the query the same, whatever case its own id is in.
#[tokio::test]
async fn the_saved_copy_has_the_server_s_id_text_and_tag() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let id = uuid(0xAB).hyphenated().to_string().to_uppercase();
    let fields = |sql: &str| json!({"name": "Revenue", "query": sql, "sort_order": 0});
    server.plant(owner(), tablepro_records::Kind::LibraryQuery, &id, fields("select 1"));
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;

    let (record, first, text) = saved(&mac, &lower(0xAB)).await.unwrap();
    assert_eq!((record.as_str(), text.as_str()), (id.as_str(), "select 1"));
    assert_eq!(saved(&mac, &lower(4)).await, None);

    server.plant(owner(), tablepro_records::Kind::LibraryQuery, &id, fields("select 2"));
    mac.device.sync().await;
    let (_, second, text) = saved(&mac, &id).await.unwrap();
    assert_eq!(text, "select 2");
    assert_ne!(first, second);

    server.delete_as_user(owner(), "library_query", &id);
    mac.device.sync().await;
    assert_eq!(saved(&mac, &id).await, None);
}

#[tokio::test]
async fn a_save_on_its_way_changes_the_saved_copy_once_the_server_has_it() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let publish = async |sql: &str| {
        let query = TeamQuery {
            query: sql.to_owned(),
            ..query(3, "Q", None)
        };
        let sent = mac
            .device
            .sync
            .publish_team_saved_queries(team(), Vec::new(), vec![query]);
        sent.await.unwrap().unsent
    };
    mac.device.wire.drop_next_push();
    assert_eq!(publish("select 1").await, 1);
    assert_eq!(saved(&mac, &lower(3)).await, None);
    mac.device.sync().await;
    let (_, first, text) = saved(&mac, &lower(3)).await.unwrap();
    assert_eq!(text, "select 1");

    mac.device.wire.drop_next_push();
    assert_eq!(publish("select 2").await, 1);
    let (_, still, text) = saved(&mac, &lower(3)).await.unwrap();
    assert_eq!((still, text.as_str()), (first.clone(), "select 1"));
    mac.device.sync().await;
    let (_, second, text) = saved(&mac, &lower(3)).await.unwrap();
    assert_eq!(text, "select 2");
    assert_ne!(first, second);

    let gone = vec![item(TeamLibraryKind::Query, lower(3))];
    mac.device.sync.remove_team_items(team(), gone).await.unwrap();
    assert_eq!(saved(&mac, &lower(3)).await, None);
}
