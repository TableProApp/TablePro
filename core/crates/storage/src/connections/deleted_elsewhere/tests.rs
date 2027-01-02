use std::time::SystemTime;

use tempfile::TempDir;

use super::*;
use crate::StoragePaths;
use crate::connections::{LibraryChange, LibraryWrite, SavedConnection};

const PROD: Uuid = Uuid::from_u128(1);

fn store(root: &TempDir) -> ConnectionStore {
    ConnectionStore::new(&StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro"))
}

fn prod() -> SavedConnection {
    serde_json::from_str(
        r#"{"id": "00000000-0000-0000-0000-000000000001", "name": "prod", "driver_id": "PostgreSQL", "host": "db",
            "port": 5432, "database": "", "username": "", "tls": {"mode": "disable"}, "safe_mode": "off",
            "external_access": "read_only", "ai_policy": "ask"}"#,
    )
    .expect("a connection")
}

fn pull(store: &ConnectionStore, change: LibraryChange) {
    store.apply_synced_blocking(|_| vec![change]).expect("pull");
}

fn listed(store: &ConnectionStore) -> Vec<Uuid> {
    store.read_library_blocking().expect("read").deleted_elsewhere
}

fn digest(store: &ConnectionStore) -> Option<String> {
    store.read_library_blocking().expect("read").digest
}

fn secrets(store: &ConnectionStore) -> Vec<SecretOwner> {
    let mut waiting = Vec::new();
    store
        .delete_waiting_secrets_blocking(|owner| {
            waiting.push(owner);
            false
        })
        .expect("secrets");
    waiting
}

#[test]
fn a_deletion_is_remembered_until_the_app_and_the_secrets_are_done() {
    let root = TempDir::new().expect("tempdir");
    let first = store(&root);
    first.upsert_blocking(prod()).expect("save");

    pull(&first, LibraryChange::ConnectionDeleted(PROD));
    let relaunched = store(&root);
    let named = (listed(&relaunched), secrets(&relaunched));
    relaunched
        .forget_deleted_elsewhere_blocking(&[PROD], None, |_| false)
        .expect("forget");
    let refused = listed(&relaunched);
    relaunched
        .forget_deleted_elsewhere_blocking(&[PROD], None, |_| true)
        .expect("forget");

    assert_eq!(
        named,
        (vec![PROD], vec![SecretOwner::new(SecretOwnerKind::Connection, PROD)])
    );
    assert_eq!(refused, [PROD], "its secrets are still here");
    assert!(listed(&relaunched).is_empty());
    assert!(!relaunched.has_secrets_to_delete_blocking().expect("secrets"));
}

#[test]
fn a_file_the_host_did_not_vouch_for_deletes_nothing() {
    let root = TempDir::new().expect("tempdir");
    let store = store(&root);
    store.upsert_blocking(prod()).expect("save");
    let vouched = digest(&store);
    pull(&store, LibraryChange::ConnectionDeleted(PROD));
    let mut asked = 0;

    let refused = store.forget_deleted_elsewhere_blocking(&[PROD], vouched.as_deref(), |_| {
        asked += 1;
        true
    });
    let now = digest(&store);
    let taken = store.forget_deleted_elsewhere_blocking(&[PROD], now.as_deref(), |_| true);

    assert!(matches!(refused, Err(StorageError::LibraryChanged)), "{refused:?}");
    assert_eq!(asked, 0);
    assert!(taken.is_ok(), "{taken:?}");
    assert!(listed(&store).is_empty());
}

#[test]
fn one_that_only_leaves_the_list_or_was_never_here_is_no_deletion() {
    let root = TempDir::new().expect("tempdir");
    let store = store(&root);
    store.upsert_blocking(prod()).expect("save");

    pull(&store, LibraryChange::ConnectionGone(PROD));
    pull(&store, LibraryChange::ConnectionDeleted(Uuid::from_u128(2)));

    assert!(store.list_blocking().expect("list").connections.is_empty());
    assert!(listed(&store).is_empty());
    assert!(secrets(&store).is_empty());
}

#[test]
fn one_that_comes_back_keeps_what_is_here_for_it() {
    let root = TempDir::new().expect("tempdir");
    let store = store(&root);
    store.upsert_blocking(prod()).expect("save");
    pull(&store, LibraryChange::ConnectionDeleted(PROD));

    pull(
        &store,
        LibraryChange::Connection {
            connection: Box::new(prod()),
            favorite: false,
        },
    );

    assert!(listed(&store).is_empty());
    assert!(secrets(&store).is_empty());
    assert!(!store.has_secrets_to_delete_blocking().expect("secrets"));
}

// Its ids come from a file nobody vouches for.
#[test]
fn a_rebuilt_library_deletes_nothing_by_the_old_file() {
    let root = TempDir::new().expect("tempdir");
    let store = store(&root);
    store.upsert_blocking(prod()).expect("save");
    pull(&store, LibraryChange::ConnectionDeleted(PROD));

    store
        .rebuild_library_blocking(LibraryWrite::default(), SystemTime::now())
        .expect("rebuild");

    assert!(listed(&store).is_empty());
    assert!(secrets(&store).is_empty());
}

#[test]
fn an_id_this_build_cannot_read_leaves_the_library_usable() {
    let root = TempDir::new().expect("tempdir");
    let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
    let first = store(&root);
    first.upsert_blocking(prod()).expect("save");
    let other = Uuid::from_u128(2);
    let file = paths.connections_file();
    let text = std::fs::read_to_string(&file).expect("the file");
    let named = format!(r#"{{"deleted_elsewhere": ["newer:1", "{other}"],"#);
    std::fs::write(&file, text.replacen('{', &named, 1)).expect("the file");

    let relaunched = store(&root);
    let (read, held) = (
        listed(&relaunched),
        relaunched.list_blocking().expect("list").connections.len(),
    );
    relaunched
        .forget_deleted_elsewhere_blocking(&[other], None, |_| true)
        .expect("forget");

    assert_eq!((read, held), (vec![other], 1));
    assert!(listed(&relaunched).is_empty());
    let written = std::fs::read_to_string(&file).expect("the file");
    assert!(written.contains("newer:1") && !written.contains(&other.to_string()));
}
