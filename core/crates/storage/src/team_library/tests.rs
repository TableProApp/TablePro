#![expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::journal::recording::Recording;
use crate::store_identity::StoreContinuity;

fn paths(root: &tempfile::TempDir) -> StoragePaths {
    StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro")
}

fn owner(origin: &str, account: &str) -> TeamLibraryOwner {
    TeamLibraryOwner {
        origin: origin.to_owned(),
        account_id: account.to_owned(),
    }
}

fn item(kind: TeamLibraryKind, id: &str, name: &str) -> TeamLibraryItem {
    TeamLibraryItem {
        kind,
        id: id.to_owned(),
        fields: json!({"name": name}),
    }
}

#[test]
fn each_origin_and_account_has_a_store_of_its_own() {
    let root = tempfile::tempdir().expect("tempdir");
    let mine = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_1"));
    let other_account = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_2"));
    let other_server = TeamLibraryStore::new(&paths(&root), owner("https://sync.example.com/v2", "acct_1"));

    mine.put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "Revenue")])
        .expect("put");

    assert_eq!(mine.teams_blocking().expect("teams").len(), 1);
    assert!(other_account.teams_blocking().expect("teams").is_empty());
    assert!(other_server.teams_blocking().expect("teams").is_empty());
    assert_ne!(mine.path(), other_account.path());
    assert_ne!(mine.path(), other_server.path());
}

#[test]
fn a_file_of_another_account_is_refused_for_reads_and_writes() {
    let root = tempfile::tempdir().expect("tempdir");
    let theirs = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_2"));
    theirs
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Folder, "f1", "Shared")])
        .expect("put");
    let mine = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_1"));
    std::fs::create_dir_all(mine.path().parent().expect("parent")).expect("dir");
    std::fs::copy(theirs.path(), mine.path()).expect("copied over");
    let before = std::fs::read(mine.path()).expect("read");

    assert!(matches!(
        mine.teams_blocking(),
        Err(StorageError::StoreOwnerMismatch { .. })
    ));
    assert!(matches!(
        mine.put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q", "x")]),
        Err(StorageError::StoreOwnerMismatch { .. })
    ));
    assert_eq!(std::fs::read(mine.path()).expect("read"), before);
}

#[test]
fn the_file_name_is_a_digest_whatever_id_the_server_chose() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "../../escape"));

    let name = store.path().file_name().and_then(|name| name.to_str()).expect("a name");

    assert_eq!(
        store.path().parent(),
        Some(paths(&root).state.join("team-library").as_path())
    );
    assert_eq!(name.len(), 64 + ".json".len());
    assert!(name.trim_end_matches(".json").chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn an_item_is_replaced_by_its_exact_id_and_case() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_1"));

    store
        .put_items_blocking(
            "team_a",
            vec![
                item(
                    TeamLibraryKind::Connection,
                    "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44",
                    "prod",
                ),
                item(
                    TeamLibraryKind::Connection,
                    "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44",
                    "upper",
                ),
            ],
        )
        .expect("put");
    store
        .put_items_blocking(
            "team_a",
            vec![item(
                TeamLibraryKind::Connection,
                "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44",
                "renamed",
            )],
        )
        .expect("replace");
    let team = store.team_blocking("team_a").expect("read").expect("the team");

    assert_eq!(team.items.len(), 2);
    assert_eq!(team.items[0].fields, json!({"name": "renamed"}));
    assert_eq!(team.items[1].fields, json!({"name": "upper"}));
}

#[test]
fn fields_must_be_an_object() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));

    let refused = store.put_items_blocking(
        "team_a",
        vec![TeamLibraryItem {
            kind: TeamLibraryKind::Query,
            id: "q".to_owned(),
            fields: json!(["not", "an", "object"]),
        }],
    );

    assert!(matches!(refused, Err(StorageError::Schema(_))));
}

// The version before drops the field when it writes, and the version after reads a file without it.
#[test]
fn a_file_that_does_not_say_whether_a_team_takes_changes_and_one_with_more_than_this_build_knows_both_read() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .update_local_blocking("team_a", |local| {
            local.synced_at_ms = Some(5);
            local.pull_only = true;
        })
        .expect("kept");
    let file = std::fs::read_to_string(store.path()).expect("the file");
    let member = "\"pull_only\"";
    assert_eq!(file.matches(member).count(), 1);

    std::fs::write(store.path(), file.replace(member, "\"later_field\"")).expect("rewritten");
    let read = store.local_blocking("team_a").expect("read");

    assert_eq!(read.synced_at_ms, Some(5));
    assert!(!read.pull_only);
}

#[test]
fn writes_raise_the_sequence_and_a_restore_starts_a_generation() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");
    let backup = std::fs::read(store.path()).expect("a backup");
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q2", "b")])
        .expect("put");
    let seen = store.identity_blocking().expect("identity").expect("stamped");

    std::fs::write(store.path(), &backup).expect("restored by hand");
    let older = store.identity_blocking().expect("identity").expect("stamped");
    let renewed = store.start_new_generation_blocking().expect("restored by the host");

    assert_eq!(seen.sequence, 2);
    assert_eq!(older.compared_with(seen), StoreContinuity::WentBack);
    assert_eq!(renewed.compared_with(seen), StoreContinuity::NewGeneration);
}

#[test]
fn each_write_tells_the_journal_the_library_kinds_it_changed() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let journal = Arc::new(Recording::default());
    store.set_journal(Some(journal.clone()));

    store
        .put_items_blocking(
            "team_a",
            vec![
                item(TeamLibraryKind::Query, "q1", "a"),
                item(TeamLibraryKind::Folder, "f1", "b"),
            ],
        )
        .expect("put");
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("same item");
    store
        .remove_items_blocking("team_a", &[(TeamLibraryKind::Query, "q1".to_owned())])
        .expect("remove");
    store
        .put_items_blocking("team_b", vec![item(TeamLibraryKind::Connection, "c1", "c")])
        .expect("put");
    leave(&store, "team_b");

    assert_eq!(
        journal.take(),
        vec![
            vec![RecordKind::LibraryFolder, RecordKind::LibraryQuery],
            vec![RecordKind::LibraryQuery],
            vec![RecordKind::LibraryConnection],
            vec![RecordKind::LibraryConnection],
        ]
    );
}

#[test]
fn signing_out_deletes_the_accounts_file() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");

    store.delete_blocking().expect("deleted");

    assert!(!store.path().exists());
    assert!(store.teams_blocking().expect("teams").is_empty());
}

#[test]
fn what_only_this_device_knows_of_a_team_outlives_its_items_and_tells_the_journal_nothing() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let journal = Arc::new(Recording::default());
    store.set_journal(Some(journal.clone()));

    store
        .update_local_blocking("team_a", |local| {
            local.name = Some("Acme".to_owned());
            local.published.push(TeamLibraryRef {
                kind: TeamLibraryKind::Query,
                id: "Q1".to_owned(),
            });
        })
        .expect("local");
    let held = store.local_blocking("team_a").expect("read");
    let unknown = store.local_blocking("team_b").expect("read");
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");
    leave(&store, "team_a");

    assert_eq!(held.name.as_deref(), Some("Acme"));
    assert!(held.published[0].names(TeamLibraryKind::Query, "q1"));
    assert!(!held.published[0].names(TeamLibraryKind::Folder, "q1"));
    assert_eq!(unknown.team_id, "team_b");
    assert!(unknown.published.is_empty());
    assert!(store.locals_blocking().expect("read").is_empty());
    assert_eq!(
        journal.take(),
        vec![vec![RecordKind::LibraryQuery], vec![RecordKind::LibraryQuery]]
    );
}

#[test]
fn a_delete_cut_off_after_its_mark_keeps_the_owner_s_file_unread_until_the_mark_clears() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");

    store.mark_deleting_blocking("db1").expect("marked");
    let reopened = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let while_marked = reopened.teams_blocking();
    let write_while_marked = reopened.put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q2", "b")]);
    reopened.delete_owed_blocking("db1", false).expect("deleted");
    reopened.clear_deleting_blocking("db1").expect("cleared");

    assert!(matches!(while_marked, Err(StorageError::DeletePending { .. })));
    assert!(matches!(write_while_marked, Err(StorageError::DeletePending { .. })));
    assert!(!reopened.delete_pending_blocking());
    assert!(!reopened.path().exists());
    assert!(reopened.teams_blocking().expect("teams").is_empty());
}

// One marker per state database (K8t leftover): once the file is gone the owner reads again, each database's marker
// stays for its own rows until that database clears it, one database never clears another's, and a database that
// finishes late leaves a refilled file alone.
#[test]
fn each_state_database_keeps_its_own_delete_marker() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");

    store.mark_deleting_blocking("db1").expect("marked");
    store.mark_deleting_blocking("db2").expect("marked");
    let before_settled = store.delete_pending_blocking();
    store.delete_owed_blocking("db1", false).expect("deleted");
    let after_settled = store.delete_pending_blocking();
    store.clear_deleting_blocking("db1").expect("cleared");
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q2", "b")])
        .expect("refilled");
    store.delete_owed_blocking("db2", true).expect("nothing owed");

    assert!(before_settled);
    assert!(!after_settled);
    assert!(store.path().exists());
    assert!(!store.deleting_blocking("db1"));
    assert!(store.deleting_blocking("db2"));
    assert!(!store.delete_pending_blocking());
    assert_eq!(store.teams_blocking().expect("teams").len(), 1);
    assert!(store.mark_deleting_blocking("../db").is_err());
}

// A folder whose markers cannot be listed hides no delete: the owner stays unread (K8t leftover, Codex round 1). A
// file where the folder should be fails the listing for any user, root included, as the Linux container runs.
#[test]
fn markers_that_cannot_be_listed_keep_the_owner_unread() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let folder = store.path().parent().expect("folder").to_owned();
    std::fs::create_dir_all(folder.parent().expect("the state folder")).expect("the state folder");
    std::fs::write(&folder, b"not a folder").expect("a file in the folder's place");

    let pending = store.delete_pending_blocking();
    // The listing itself answers the failure, rather than an empty list that would read as no delete.
    let listed = store.database_markers();
    std::fs::remove_file(&folder).expect("the file goes");

    assert!(pending);
    assert!(listed.is_err(), "{listed:?}");
    assert!(!store.delete_pending_blocking());
}

#[test]
fn a_delete_takes_the_copies_a_cut_off_write_left_beside_the_file() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");
    let name = store.path().file_name().expect("name").to_string_lossy().into_owned();
    let left = store.path().with_file_name(format!(".{name}.x1y2.tmp"));
    let other = store.path().with_file_name(".someone-else.json.x1y2.tmp");
    std::fs::write(&left, b"{\"teams\": []}").expect("left");
    std::fs::write(&other, b"{}").expect("other");

    store.delete_blocking().expect("deleted");

    assert!(!store.path().exists());
    assert!(!left.exists());
    assert!(other.exists());
}

#[test]
fn another_owner_s_file_goes_and_stays_unread_while_the_kept_owner_s_stays() {
    let root = tempfile::tempdir().expect("tempdir");
    let kept = owner("https://api.tablepro.app/v2", "acct_1");
    let mine = TeamLibraryStore::new(&paths(&root), kept.clone());
    let theirs = TeamLibraryStore::new(&paths(&root), owner("https://sync.example.com/v2", "acct_2"));
    for store in [&mine, &theirs] {
        store
            .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
            .expect("put");
    }
    std::fs::write(paths(&root).state.join("team-library").join("notes.txt"), b"x").expect("a stray file");

    delete_other_owners_blocking(&paths(&root), Some(&kept)).expect("deleted");

    assert_eq!(mine.teams_blocking().expect("teams").len(), 1);
    assert!(!theirs.path().exists());
    assert!(theirs.delete_pending_blocking());
    assert!(matches!(
        theirs.teams_blocking(),
        Err(StorageError::DeletePending { .. })
    ));
    assert!(paths(&root).state.join("team-library").join("notes.txt").exists());

    delete_other_owners_blocking(&paths(&root), None).expect("deleted");

    assert!(!mine.path().exists());
    assert!(mine.delete_pending_blocking());
}

#[test]
fn another_owner_s_copy_a_first_write_left_without_its_file_goes_too() {
    let root = tempfile::tempdir().expect("tempdir");
    let theirs = TeamLibraryStore::new(&paths(&root), owner("https://sync.example.com/v2", "acct_2"));
    let name = theirs.path().file_name().expect("name").to_string_lossy().into_owned();
    let left = theirs.path().with_file_name(format!(".{name}.x1y2.tmp"));
    std::fs::create_dir_all(left.parent().expect("folder")).expect("folder");
    std::fs::write(&left, b"{\"teams\": []}").expect("left");

    delete_other_owners_blocking(&paths(&root), None).expect("deleted");

    assert!(!left.exists());
    assert!(theirs.delete_pending_blocking());
}

#[test]
fn an_item_s_writer_is_replaced_by_the_next_pull_and_goes_with_the_item() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let writer = |name: &str, at_ms| TeamLibraryWriter {
        kind: TeamLibraryKind::Query,
        id: "q1".to_owned(),
        name: Some(name.to_owned()),
        at_ms,
    };
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");

    store
        .record_writers_blocking("team_a", vec![writer("Ada", 1)])
        .expect("writers");
    store
        .record_writers_blocking("team_a", vec![writer("Grace", 2)])
        .expect("writers");
    let held = store.local_blocking("team_a").expect("read").writers;
    store
        .remove_items_blocking("team_a", &[(TeamLibraryKind::Query, "q1".to_owned())])
        .expect("remove");

    assert_eq!(held, [writer("Grace", 2)]);
    assert!(store.local_blocking("team_a").expect("read").writers.is_empty());
}

fn envelope(id: &str, kv: u32) -> TeamLibraryEnvelope {
    TeamLibraryEnvelope {
        id: id.to_owned(),
        fields: json!({"suite": "tp1", "kv": kv, "nonce": "bm9uY2U", "ct": "Y3Q"}),
    }
}

#[test]
fn a_team_s_sealed_envelopes_round_trip_keep_the_team_and_tell_the_journal_nothing() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let journal = Arc::new(Recording::default());
    store.set_journal(Some(journal.clone()));
    let id = "library_connection/c1/password";

    store
        .put_envelopes_blocking("team_a", vec![envelope(id, 1)])
        .expect("put");
    let first = store
        .team_blocking("team_a")
        .expect("read")
        .expect("a team of envelopes alone");
    store
        .put_envelopes_blocking("team_a", vec![envelope(id, 2)])
        .expect("replaced");
    let second = store.team_blocking("team_a").expect("read").expect("team");
    let refused = store.put_envelopes_blocking(
        "team_a",
        vec![TeamLibraryEnvelope {
            id: id.to_owned(),
            fields: json!("plaintext"),
        }],
    );
    store
        .remove_envelopes_blocking("team_a", &[id.to_owned()])
        .expect("removed");

    assert_eq!(first.envelopes, vec![envelope(id, 1)]);
    assert!(first.items.is_empty());
    assert_eq!(second.envelopes, vec![envelope(id, 2)]);
    assert!(matches!(refused, Err(StorageError::Schema(_))));
    assert!(store.team_blocking("team_a").expect("read").is_none());
    assert!(journal.take().is_empty());
}

// Its rows in the state file went between the two writes.
fn leave(store: &TeamLibraryStore, team: &str) {
    let seen = store.team_blocking(team).expect("read");
    assert!(
        store
            .leave_team_blocking(team, seen.as_ref(), TeamLibraryLeavings::default())
            .expect("left the team")
    );
    assert!(store.local_blocking(team).expect("read").leaving);
    store
        .update_local_blocking(team, |local| local.leaving = false)
        .expect("rows gone");
}

#[test]
fn a_lost_team_leaves_only_what_it_never_took_and_waits_for_an_edit_made_meanwhile() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");
    let seen = store.team_blocking("team_a").expect("read");
    let left = TeamLibraryLeavings {
        edits: vec![TeamLibraryImported {
            kind: TeamLibraryKind::Query,
            id: "q1".to_owned(),
            base_version: Some(3),
            base_fields: None,
            base_digest: Some("aa".to_owned()),
            fields: Some(json!({"name": "a"})),
            moved: false,
            refused: None,
        }],
        passwords: Vec::new(),
    };
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q2", "b")])
        .expect("an edit meanwhile");

    let early = store
        .leave_team_blocking("team_a", seen.as_ref(), left.clone())
        .expect("write");
    let kept = store.team_blocking("team_a").expect("read");
    let gone = store
        .leave_team_blocking("team_a", kept.as_ref(), left.clone())
        .expect("write");

    assert_eq!((early, gone), (false, true));
    assert_eq!(kept.expect("untouched").items.len(), 2);
    assert_eq!(store.team_blocking("team_a").expect("read"), None);
    assert_eq!(store.local_blocking("team_a").expect("read").imports, left.edits);
}

#[test]
fn a_file_without_envelopes_reads_as_none_and_a_team_that_leaves_takes_them() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Connection, "c1", "Shop")])
        .expect("put");
    let written = std::fs::read_to_string(store.path()).expect("file");
    store
        .put_envelopes_blocking("team_a", vec![envelope("library_connection/c1/password", 1)])
        .expect("put");

    leave(&store, "team_a");

    assert!(!written.contains("envelopes"));
    assert!(store.teams_blocking().expect("teams").is_empty());
}

// A call taken with `in_flight` and handed to another thread keeps `settled` waiting until it returns, so an engine's
// close cuts no write.
#[tokio::test]
async fn settled_waits_for_a_call_still_in_flight() {
    use std::future::Future;

    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_1"));
    let in_flight = store.in_flight().await;

    let mut settling = Box::pin(store.settled());
    let while_held = std::future::poll_fn(|cx| std::task::Poll::Ready(settling.as_mut().poll(cx))).await;
    drop(in_flight);
    if while_held.is_pending() {
        settling.await;
    }

    assert!(while_held.is_pending());
}

#[test]
fn a_save_is_one_write_with_what_the_state_file_still_needs() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let envelope = |id: &str| TeamLibraryEnvelope {
        id: id.to_owned(),
        fields: json!({"ct": id}),
    };
    store
        .put_items_blocking("team_a", vec![item(TeamLibraryKind::Query, "q1", "a")])
        .expect("put");
    store
        .put_envelopes_blocking("team_a", vec![envelope("e1")])
        .expect("put");
    let before = store.identity_blocking().expect("read").expect("written");
    let question = TeamLibraryQuestion {
        kind: TeamLibraryKind::Connection,
        id: "c1".to_owned(),
        base: None,
        mine: Some(json!({"port": 6000})),
        theirs: None,
    };
    let save = TeamLibrarySave {
        items: vec![item(TeamLibraryKind::Connection, "c2", "Shop")],
        removed_items: vec![(TeamLibraryKind::Query, "q1".to_owned())],
        envelopes: vec![envelope("e2")],
        removed_envelopes: vec!["e1".to_owned()],
    };
    store
        .save_blocking("team_a", save, |local| local.questions.push(question.clone()))
        .expect("saved");

    let after = store.identity_blocking().expect("read").expect("written");
    let team = store.team_blocking("team_a").expect("read").expect("held");
    assert_eq!(after.sequence, before.sequence + 1);
    assert_eq!(team.items, [item(TeamLibraryKind::Connection, "c2", "Shop")]);
    assert_eq!(team.envelopes, [envelope("e2")]);
    assert_eq!(store.local_blocking("team_a").expect("read").questions, [question]);
}

// An older build's file names no moves, and one with none is written as that build wrote it.
#[test]
fn a_move_that_waits_is_read_back_and_a_file_without_moves_opens() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let row = TeamLibraryMove {
        kind: TeamLibraryKind::Query,
        id: "q1".to_owned(),
        from: None,
        to: Some("team_a".to_owned()),
        source: "d".to_owned(),
        wrote: Some("w".to_owned()),
        accepted: None,
        brought: Vec::new(),
        ended: Some("quota_exceeded".to_owned()),
        undone: true,
    };
    store
        .save_with_ledger_blocking(
            "team_a",
            TeamLibrarySave {
                items: vec![item(TeamLibraryKind::Query, "q1", "a")],
                ..TeamLibrarySave::default()
            },
            |ledger| ledger.moves.push(row.clone()),
        )
        .expect("save");
    let reopened = TeamLibraryStore::new(&paths(&root), owner("o", "a"));

    assert_eq!(reopened.moves_blocking().expect("read"), std::slice::from_ref(&row));
    leave(&reopened, "team_a");
    assert_eq!(
        reopened.moves_blocking().expect("read"),
        [row],
        "the team's row outlives it"
    );
    let old: TeamLibraryDocument = serde_json::from_value(json!({"owner": owner("o", "a")})).expect("an older file");
    assert!(old.moves.is_empty());
    assert!(serde_json::to_value(&old).expect("written").get("moves").is_none());
}

#[test]
fn a_file_that_names_no_set_passwords_opens_and_keeps_its_waiting_ones() {
    let old = json!({"team_id": "team_a", "agreed_envelopes": [{"id": "e1"}], "left_envelopes": [{"id": "e2"}]});

    let local: TeamLibraryLocal = serde_json::from_value(old.clone()).expect("an older file");

    assert!(local.set_envelopes.is_empty());
    assert_eq!((local.agreed_envelopes.len(), local.left_envelopes.len()), (1, 1));
    assert_eq!(serde_json::to_value(&local).expect("written"), old);
}

#[test]
fn a_deletion_a_move_made_is_kept_for_its_own_account_and_outlives_the_team() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let gone = TeamLibraryDeparted {
        kind: TeamLibraryKind::Query,
        id: "q1".to_owned(),
        from: Some("team_a".to_owned()),
        relies_on: None,
        fields: json!({"name": "Revenue", "query": "select 1"}),
    };
    store
        .save_with_ledger_blocking(
            "team_a",
            TeamLibrarySave {
                items: vec![item(TeamLibraryKind::Query, "q2", "a")],
                ..TeamLibrarySave::default()
            },
            |ledger| ledger.departed.push(gone.clone()),
        )
        .expect("save");
    let reopened = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let other = TeamLibraryStore::new(&paths(&root), owner("o", "b"));

    leave(&reopened, "team_a");

    assert_eq!(reopened.departed_blocking().expect("read"), [gone]);
    assert!(other.departed_blocking().expect("another account").is_empty());
    let old: TeamLibraryDocument = serde_json::from_value(json!({"owner": owner("o", "a")})).expect("an older file");
    assert!(old.departed.is_empty());
    assert!(serde_json::to_value(&old).expect("written").get("departed").is_none());
}

// Asked before a sweep, which marks each owner first: one already marked was asked then.
#[test]
fn a_sweep_reads_what_the_moves_of_every_other_owner_deleted() {
    let root = tempfile::tempdir().expect("tempdir");
    let gone = |id: &str| TeamLibraryDeparted {
        kind: TeamLibraryKind::Query,
        id: id.to_owned(),
        from: None,
        relies_on: Some("team_a".to_owned()),
        fields: json!({"name": id}),
    };
    let with_record = |account: &str| {
        let store = TeamLibraryStore::new(&paths(&root), owner("o", account));
        store
            .save_with_ledger_blocking("team_a", TeamLibrarySave::default(), |ledger| {
                ledger.departed.push(gone(account));
            })
            .expect("save");
        TeamLibraryStore::path_for(&paths(&root), &owner("o", account))
    };
    for account in ["kept", "other"] {
        with_record(account);
    }
    crate::fs::write_private_blocking(&marker_for(&with_record("marked")), b"").expect("a mark");
    std::fs::write(with_record("damaged"), b"{").expect("damaged");

    let read = |keep: Option<&TeamLibraryOwner>| departed_of_other_owners_blocking(&paths(&root), keep).expect("read");

    assert_eq!(read(Some(&owner("o", "kept"))), [gone("other")]);
    assert_eq!(read(None).len(), 2);
}

// A move and a waiting team password are saved by different paths over one file.
#[test]
fn a_move_and_a_team_s_waiting_passwords_keep_each_other() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let agreed = TeamLibraryAgreed {
        id: "e1".to_owned(),
        fields: Some(json!({"v": 1})),
    };
    let left = TeamLibraryLeft {
        id: "e2".to_owned(),
        place: None,
    };
    let row = TeamLibraryMove {
        kind: TeamLibraryKind::Query,
        id: "q1".to_owned(),
        from: Some("team_a".to_owned()),
        to: None,
        source: "d".to_owned(),
        wrote: None,
        accepted: None,
        brought: Vec::new(),
        ended: None,
        undone: false,
    };
    let moved_in = TeamLibraryRef {
        kind: TeamLibraryKind::Query,
        id: "q2".to_owned(),
    };
    store
        .update_ledger_blocking(|ledger| {
            ledger.moves.push(row.clone());
            ledger.local("team_a").moved_in.push(moved_in.clone());
        })
        .expect("a move");
    store
        .save_blocking("team_a", TeamLibrarySave::default(), |local| {
            local.agreed_envelopes.push(agreed.clone());
            local.left_envelopes.push(left.clone());
            local.set_envelopes.push("e3".to_owned());
        })
        .expect("a password");
    store
        .save_with_ledger_blocking("team_a", TeamLibrarySave::default(), |ledger| {
            ledger.moves[0].wrote = Some("w".to_owned());
        })
        .expect("the move goes on");

    let reopened = TeamLibraryStore::new(&paths(&root), owner("o", "a"));
    let local = reopened.local_blocking("team_a").expect("read");
    assert_eq!(
        (local.agreed_envelopes, local.left_envelopes, local.set_envelopes),
        (vec![agreed], vec![left], vec!["e3".to_owned()])
    );
    assert_eq!(local.moved_in, [moved_in]);
    let row = TeamLibraryMove {
        wrote: Some("w".to_owned()),
        ..row
    };
    assert_eq!(reopened.moves_blocking().expect("read"), [row]);
}

#[test]
fn every_owners_connections_are_held_until_a_delete_marks_the_owner() {
    let root = tempfile::tempdir().expect("tempdir");
    let (mine, theirs) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let stores: Vec<TeamLibraryStore> = [("acct_1", mine), ("acct_2", theirs)]
        .into_iter()
        .map(|(account, connection)| {
            let store = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", account));
            let items = vec![
                item(
                    TeamLibraryKind::Connection,
                    &connection.to_string().to_uppercase(),
                    "prod",
                ),
                item(TeamLibraryKind::Query, &Uuid::from_u128(3).to_string(), "top"),
            ];
            store.put_items_blocking("team_a", items).expect("put");
            store
        })
        .collect();
    assert_eq!(
        connection_ids_blocking(&paths(&root)).expect("read"),
        HashSet::from([mine, theirs])
    );

    stores[1].delete_blocking().expect("delete");
    assert_eq!(
        connection_ids_blocking(&paths(&root)).expect("read"),
        HashSet::from([mine])
    );

    std::fs::write(stores[0].path(), b"{").expect("damage");
    assert!(connection_ids_blocking(&paths(&root)).is_err());
}

#[cfg(unix)]
#[test]
fn a_marker_that_cannot_be_checked_says_nothing_about_its_owner() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().expect("tempdir");
    let store = TeamLibraryStore::new(&paths(&root), owner("https://api.tablepro.app/v2", "acct_1"));
    let items = vec![item(
        TeamLibraryKind::Connection,
        &Uuid::from_u128(1).to_string(),
        "prod",
    )];
    store.put_items_blocking("team_a", items).expect("put");
    let folder = store.path().parent().expect("a folder").to_owned();
    // Its names can be listed and nothing in it looked at.
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o400)).expect("close");
    let closed = std::fs::symlink_metadata(store.path()).is_err();

    let read = connection_ids_blocking(&paths(&root));

    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).expect("open");
    // Root looks at it anyway.
    assert_eq!(read.is_err(), closed);
}
