use serde_json::json;

use super::*;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::transport::DeletedReason;

fn team_item(kind: TeamLibraryKind, id: &str, fields: Value) -> Placed {
    Placed::of_team(&TeamLibraryItem {
        kind,
        id: id.to_owned(),
        fields,
    })
    .unwrap()
}

fn personal(kind: TeamLibraryKind, id: &str, fields: Value) -> Placed {
    Placed::of_personal(
        kind,
        &LocalRecord {
            record_id: id.to_owned(),
            fields,
            standing: Standing::Syncs,
        },
    )
}

#[test]
fn a_digest_reads_the_same_in_both_places_and_leaves_out_where_the_query_sits() {
    let kind = TeamLibraryKind::Query;
    let mine = personal(
        kind,
        "Q",
        json!({"name": "Q", "query": "select 1", "connection_id": "ABC", "folder_id": "F", "sort_order": 4}),
    );
    let theirs = |query: &str| {
        team_item(
            kind,
            "q",
            json!({"name": "Q", "query": query, "connection_client_id": "abc", "keyword": "", "sort_order": 0}),
        )
    };

    assert_eq!(mine.content(), theirs("select 1").content());
    assert_ne!(mine.content(), theirs("select 2").content());
    assert_ne!(mine.whole(), theirs("select 1").whole());
}

// My Queries has no place for it, so a move out that dropped the team's copy would lose it.
#[test]
fn a_member_this_build_does_not_know_makes_the_copies_differ() {
    let kind = TeamLibraryKind::Query;
    let fields = |later: Option<bool>| json!({"name": "Q", "query": "select 1", "later": later});

    assert_ne!(
        team_item(kind, "q", fields(Some(true))).content(),
        personal(kind, "q", json!({"name": "Q", "query": "select 1"})).content()
    );
}

#[test]
fn what_a_folder_holds_comes_with_it_parents_first_and_once() {
    let folder = |id: &str, parent: Option<&str>| {
        team_item(
            TeamLibraryKind::Folder,
            id,
            json!({"name": id, "parent_client_id": parent}),
        )
    };
    let query = |id: &str, folder: &str| {
        team_item(
            TeamLibraryKind::Query,
            id,
            json!({"name": id, "query": "", "folder_client_id": folder}),
        )
    };
    let held = [
        query("deep", "CHILD"),
        folder("child", Some("top")),
        query("outside", "other"),
        folder("top", None),
        // Two folders in each other, as a merge of two moves can leave them.
        folder("a", Some("b")),
        folder("b", Some("a")),
    ];
    let named = |id: &str| TeamItemRef {
        kind: TeamLibraryKind::Folder,
        id: id.to_owned(),
    };
    let ids = |named: &[TeamItemRef]| -> Vec<String> {
        with_contents(&held, named).into_iter().map(|item| item.id).collect()
    };

    assert_eq!(ids(&[named("child"), named("top")]), ["top", "child", "deep"]);
    assert_eq!(ids(&[named("a")]).len(), 2);
}

#[test]
fn a_member_this_build_does_not_know_goes_to_the_next_team() {
    let moved = team_item(
        TeamLibraryKind::Query,
        "q",
        json!({"name": "Q", "query": "select 1", "folder_client_id": "gone", "later": true}),
    );

    assert_eq!(
        moved.team_fields(Some("here")),
        json!({"name": "Q", "query": "select 1", "sort_order": 0, "folder_client_id": "here", "later": true})
    );
}

// Taking an older copy on the server for the moved one would remove the source with its text nowhere but here.
#[test]
fn an_older_or_deleted_copy_on_the_personal_server_is_not_the_moved_one() {
    let fields = |query: &str| json!({"name": "Q", "query": query, "sort_order": 0});
    let mine = personal(TeamLibraryKind::Query, "Q", fields("select 2"));
    let base = |query: &str, deleted: Option<DeletedReason>| BaseRow {
        key: RecordKey::new(ScopeName::Personal, KindName::of(Kind::SavedQuery), "Q"),
        tag: ChangeTag::Service("t".to_owned()),
        version: Some(1),
        revision: Some(1),
        epoch: None,
        deleted,
        fields: Some(fields(query)),
        created_ms: None,
    };

    assert!(mine.agreed(&base("select 2", None)));
    assert!(!mine.agreed(&base("select 1", None)));
    assert!(!mine.agreed(&base("select 2", Some(DeletedReason::User))));
}
