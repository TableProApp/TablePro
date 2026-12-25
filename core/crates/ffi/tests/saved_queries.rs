#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseEnvironmentTag, FavouriteTableInfo, FileOpenRequest, HistoryExportFormat, HistoryOutcomeTag,
    HistoryRun, HostConfig, HostSecretError, HostSecrets, KeywordCheckTag, ProfileKindTag, SavedQueryDraft,
    SecretDeletionTag, SecretItemTag, SecretKindTag,
};

fn shown(text: impl Into<String>, connection: Option<String>) -> tablepro_ffi::HistoryFilterArg {
    tablepro_ffi::HistoryFilterArg {
        text: text.into(),
        connection_ids: connection.map(|id| vec![id]),
        project_id: None,
        sources: None,
        status: tablepro_ffi::HistoryStatusTag::Any,
        executed_after_ms: None,
        executed_before_ms: None,
    }
}

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

const SHOP: &str = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
const OTHER: &str = "1c2d3e4f-5a6b-4c7d-8e9f-a0b1c2d3e4f5";

fn started(dir: &Path) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: Some(dir.display().to_string()),
        },
        Box::new(NoSecrets),
    )
    .unwrap()
}

fn draft(connection: &str, name: &str, sql: &str) -> SavedQueryDraft {
    SavedQueryDraft {
        connection_id: Some(connection.to_owned()),
        connection_name: "shop".to_owned(),
        name: name.to_owned(),
        sql: sql.to_owned(),
    }
}

#[tokio::test]
async fn a_saved_query_comes_back_for_its_connection_only() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();

    let id = queries
        .save(draft(SHOP, "Orders today", "SELECT * FROM orders"), false)
        .await
        .unwrap()
        .unwrap();
    queries
        .save(draft(OTHER, "Elsewhere", "SELECT 1"), false)
        .await
        .unwrap();
    let shop = queries.snapshot(SHOP.to_owned()).await.unwrap();

    let [query] = shop.queries.as_slice() else {
        panic!("{:?}", shop.queries)
    };
    assert_eq!(query.id, id);
    assert_eq!(query.name, "Orders today");
    assert_eq!(query.sql, "SELECT * FROM orders");
    assert_eq!(
        (query.folder_id.as_deref(), query.keyword.as_deref(), query.order),
        (None, None, 0)
    );
    assert!(query.updated_at_ms > 0);
    assert!(shop.folders.is_empty());
}

#[tokio::test]
async fn a_taken_name_is_replaced_only_when_asked_and_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let first = queries
        .save(draft(SHOP, "Daily", "SELECT 1"), false)
        .await
        .unwrap()
        .unwrap();

    let kept = queries.save(draft(SHOP, "Daily", "SELECT 2"), false).await.unwrap();
    let before = queries.snapshot(SHOP.to_owned()).await.unwrap();
    let replaced = queries.save(draft(SHOP, "Daily", "SELECT 2"), true).await.unwrap();
    let after = queries.snapshot(SHOP.to_owned()).await.unwrap();

    assert_eq!(kept, None);
    assert_eq!(before.queries[0].sql, "SELECT 1");
    assert_eq!(replaced, Some(first));
    assert_eq!(after.queries.len(), 1);
    assert_eq!(after.queries[0].sql, "SELECT 2");
}

#[tokio::test]
async fn folders_nest_hold_queries_in_order_and_give_them_back_to_the_top_when_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let reports = queries
        .create_folder(Some(SHOP.to_owned()), "Reports".to_owned(), None)
        .await
        .unwrap();
    let monthly = queries
        .create_folder(Some(SHOP.to_owned()), "Monthly".to_owned(), Some(reports.clone()))
        .await
        .unwrap();
    let a = queries
        .save(draft(SHOP, "A", "SELECT 'a'"), false)
        .await
        .unwrap()
        .unwrap();
    let b = queries
        .save(draft(SHOP, "B", "SELECT 'b'"), false)
        .await
        .unwrap()
        .unwrap();

    queries
        .move_query(a.clone(), Some(monthly.clone()), None)
        .await
        .unwrap();
    queries
        .move_query(b.clone(), Some(monthly.clone()), Some(a.clone()))
        .await
        .unwrap();
    let filed = queries.snapshot(SHOP.to_owned()).await.unwrap();
    queries.delete_folder(reports.clone()).await.unwrap();
    let after = queries.snapshot(SHOP.to_owned()).await.unwrap();

    assert_eq!(filed.folders.len(), 2);
    let inner = filed.folders.iter().find(|folder| folder.id == monthly).unwrap();
    assert_eq!(inner.parent_id, Some(reports));
    let order: Vec<(String, Option<String>, i64)> = filed
        .queries
        .iter()
        .map(|query| (query.id.clone(), query.folder_id.clone(), query.order))
        .collect();
    assert_eq!(order, [(b, Some(monthly.clone()), 0), (a, Some(monthly), 1)]);
    assert!(after.folders.is_empty());
    assert!(after.queries.iter().all(|query| query.folder_id.is_none()));
    assert_eq!(after.queries.len(), 2);
}

#[tokio::test]
async fn a_rename_a_keyword_or_a_folder_name_already_taken_is_refused_by_code() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let one = queries
        .save(draft(SHOP, "One", "SELECT 1"), false)
        .await
        .unwrap()
        .unwrap();
    let two = queries
        .save(draft(SHOP, "Two", "SELECT 2"), false)
        .await
        .unwrap()
        .unwrap();
    queries.set_keyword(one, Some("sel".to_owned())).await.unwrap();
    queries
        .create_folder(Some(SHOP.to_owned()), "Reports".to_owned(), None)
        .await
        .unwrap();

    let name = queries.rename(two.clone(), "One".to_owned()).await.unwrap_err();
    let keyword = queries
        .set_keyword(two.clone(), Some("SEL".to_owned()))
        .await
        .unwrap_err();
    let spaced = queries
        .set_keyword(two, Some("two words".to_owned()))
        .await
        .unwrap_err();
    let folder = queries
        .create_folder(Some(SHOP.to_owned()), "reports".to_owned(), None)
        .await
        .unwrap_err();
    let empty = queries.save(draft(SHOP, "  ", "SELECT 3"), false).await.unwrap_err();
    let unknown = queries
        .delete("8f1d3a52-7c6b-4e1f-9a2d-5b4c3e2f1a09".to_owned())
        .await
        .unwrap_err();
    let malformed = queries.delete("9999".to_owned()).await.unwrap_err();

    assert_eq!(name.code(), "storage.name_taken");
    assert_eq!(keyword.code(), "storage.keyword_taken");
    assert_eq!(spaced.code(), "storage.keyword_invalid");
    assert_eq!(folder.code(), "storage.folder_name_taken");
    assert_eq!(empty.code(), "storage.empty_name");
    assert_eq!(unknown.code(), "storage.not_found");
    assert_eq!(malformed.code(), "library.invalid_id");
    let snapshot = queries.snapshot(SHOP.to_owned()).await.unwrap();
    let keywords: Vec<Option<&str>> = snapshot.queries.iter().map(|query| query.keyword.as_deref()).collect();
    assert_eq!(keywords, [Some("sel"), None]);
}

// Core ADR 0052: the FFI names a query or a folder by its record id, UUID text.
#[tokio::test]
async fn ids_are_uuid_text_and_a_query_with_no_connection_shows_in_every_connection() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let mut everywhere = draft(SHOP, "Everywhere", "SELECT 1");
    everywhere.connection_id = None;

    let id = queries.save(everywhere, false).await.unwrap().unwrap();
    let folder = queries.create_folder(None, "Shared".to_owned(), None).await.unwrap();
    queries
        .move_query(id.clone(), Some(folder.clone()), None)
        .await
        .unwrap();

    assert!(uuid::Uuid::parse_str(&id).is_ok() && uuid::Uuid::parse_str(&folder).is_ok());
    for connection in [SHOP, OTHER] {
        let shown = queries.snapshot(connection.to_owned()).await.unwrap();
        let [query] = shown.queries.as_slice() else {
            panic!("{:?}", shown.queries)
        };
        assert_eq!(
            (&query.id, &query.connection_id, &query.folder_id),
            (&id, &None, &Some(folder.clone()))
        );
        assert_eq!(shown.folders[0].connection_id, None);
    }
}

#[tokio::test]
async fn deleting_a_connections_data_takes_its_queries_folders_and_favourites_only() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let database = core.saved_query_database().await.unwrap();
    let queries = database.saved_queries();
    let favourites = database.favourites();
    queries.save(draft(SHOP, "Mine", "SELECT 1"), false).await.unwrap();
    queries
        .create_folder(Some(SHOP.to_owned()), "Reports".to_owned(), None)
        .await
        .unwrap();
    queries.save(draft(OTHER, "Theirs", "SELECT 2"), false).await.unwrap();
    let table = FavouriteTableInfo {
        database: None,
        schema: Some("main".to_owned()),
        name: "orders".to_owned(),
    };
    favourites.add_table(SHOP.to_owned(), table.clone()).await.unwrap();
    favourites.add_table(OTHER.to_owned(), table).await.unwrap();

    let removed = queries.delete_for_connection(SHOP.to_owned()).await.unwrap();

    assert_eq!(removed, 1);
    let mine = queries.snapshot(SHOP.to_owned()).await.unwrap();
    assert!(mine.queries.is_empty() && mine.folders.is_empty());
    assert!(favourites.tables(SHOP.to_owned()).await.unwrap().is_empty());
    assert_eq!(queries.snapshot(OTHER.to_owned()).await.unwrap().queries.len(), 1);
    assert_eq!(favourites.tables(OTHER.to_owned()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn favourite_tables_and_databases_are_kept_per_connection() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let favourites = core.saved_query_database().await.unwrap().favourites();
    let orders = FavouriteTableInfo {
        database: Some("shop".to_owned()),
        schema: Some(String::new()),
        name: "orders".to_owned(),
    };

    favourites.add_table(SHOP.to_owned(), orders.clone()).await.unwrap();
    favourites.add_table(SHOP.to_owned(), orders.clone()).await.unwrap();
    favourites
        .set_database(SHOP.to_owned(), "shop".to_owned(), DatabaseEnvironmentTag::Testing)
        .await
        .unwrap();
    favourites
        .set_database(SHOP.to_owned(), "shop".to_owned(), DatabaseEnvironmentTag::Production)
        .await
        .unwrap();
    let tables = favourites.tables(SHOP.to_owned()).await.unwrap();
    let databases = favourites.databases(SHOP.to_owned()).await.unwrap();
    favourites.remove_table(SHOP.to_owned(), orders).await.unwrap();
    favourites
        .remove_database(SHOP.to_owned(), "shop".to_owned())
        .await
        .unwrap();

    let [table] = tables.as_slice() else {
        panic!("{tables:?}")
    };
    assert_eq!(table.database.as_deref(), Some("shop"));
    assert_eq!(table.schema, None, "an empty schema is none");
    assert_eq!(table.name, "orders");
    assert_eq!(databases.len(), 1);
    assert_eq!(databases[0].environment, DatabaseEnvironmentTag::Production);
    assert!(favourites.tables(SHOP.to_owned()).await.unwrap().is_empty());
    assert!(favourites.databases(SHOP.to_owned()).await.unwrap().is_empty());
    assert!(favourites.tables("not-an-id".to_owned()).await.is_err());
}

#[tokio::test]
async fn a_pinned_run_comes_first_and_an_export_writes_the_runs_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let session = core
        .open_file(
            FileOpenRequest {
                path: dir.path().join("app.sqlite").display().to_string(),
                driver_id: None,
                read_only: false,
                create: true,
                key: None,
            },
            None,
        )
        .await
        .unwrap();
    let history = core.history().await.unwrap();
    let ran = |sql: &str, at_secs: i64| HistoryRun {
        sql: sql.to_owned(),
        executed_at_ms: at_secs * 1_000,
        duration_us: None,
        rows_affected: None,
        outcome: HistoryOutcomeTag::Succeeded,
        details: Default::default(),
    };
    let old = history
        .record(session.clone(), ran("SELECT 'old'", 1_700_000_000))
        .await
        .unwrap()
        .unwrap();
    let new = history
        .record(session.clone(), ran("SELECT 'new'", 1_700_000_100))
        .await
        .unwrap()
        .unwrap();

    history.set_pinned(old, true).await.unwrap();
    let pinned = history.search(shown(String::new(), None), None, 50).await.unwrap();
    history.set_pinned(old, false).await.unwrap();
    let unpinned = history.search(shown(String::new(), None), None, 50).await.unwrap();
    let sql_file = dir.path().join("history.sql");
    let csv_file = dir.path().join("history.csv");
    history
        .export(vec![old], HistoryExportFormat::Sql, sql_file.display().to_string())
        .await
        .unwrap();
    history
        .export(vec![old, new], HistoryExportFormat::Csv, csv_file.display().to_string())
        .await
        .unwrap();
    let relative = history
        .export(vec![old], HistoryExportFormat::Sql, "history.sql".to_owned())
        .await
        .unwrap_err();

    let order: Vec<(i64, bool)> = pinned.entries.iter().map(|entry| (entry.id, entry.pinned)).collect();
    assert_eq!(order, [(old, true), (new, false)]);
    let order: Vec<i64> = unpinned.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(order, [new, old]);
    let script = std::fs::read_to_string(&sql_file).unwrap();
    assert!(
        script.contains("SELECT 'old'") && !script.contains("SELECT 'new'"),
        "{script}"
    );
    let csv = std::fs::read_to_string(&csv_file).unwrap();
    assert!(csv.starts_with("\"executed_at\","), "{csv}");
    assert_eq!(csv.lines().count(), 3, "{csv}");
    assert_eq!(relative.code(), "ffi.export_bad_path");
    session.close().await.unwrap();
}

#[tokio::test]
async fn an_edit_by_id_reaches_the_query_after_a_rename_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let id = queries
        .save(draft(SHOP, "Daily", "SELECT 1"), false)
        .await
        .unwrap()
        .unwrap();
    queries.rename(id.clone(), "Weekly".to_owned()).await.unwrap();

    queries.set_sql(id.clone(), "SELECT 7".to_owned()).await.unwrap();
    let gone = queries
        .set_sql("8f1d3a52-7c6b-4e1f-9a2d-5b4c3e2f1a09".to_owned(), "SELECT 2".to_owned())
        .await
        .unwrap_err();

    let snapshot = queries.snapshot(SHOP.to_owned()).await.unwrap();
    let [query] = snapshot.queries.as_slice() else {
        panic!("{:?}", snapshot.queries)
    };
    assert_eq!(
        (query.id.as_str(), query.name.as_str(), query.sql.as_str()),
        (id.as_str(), "Weekly", "SELECT 7")
    );
    assert_eq!(gone.code(), "storage.not_found");
}

#[tokio::test]
async fn a_keyword_is_checked_as_it_is_typed_with_the_macos_fields_rules() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let queries = core.saved_query_database().await.unwrap().saved_queries();
    let id = queries
        .save(draft(SHOP, "Count", "SELECT COUNT(*) FROM t"), false)
        .await
        .unwrap()
        .unwrap();
    queries.set_keyword(id.clone(), Some("cnt".to_owned())).await.unwrap();
    let long = "k".repeat(65);
    let mut checks = Vec::new();
    for (keyword, excluding) in [
        ("cnt", None),
        ("cnt", Some(id)),
        ("a b", None),
        ("select", None),
        (long.as_str(), None),
        ("", None),
    ] {
        let check = queries
            .check_keyword(keyword.to_owned(), Some(SHOP.to_owned()), excluding)
            .await
            .unwrap();
        checks.push(check);
    }

    assert_eq!(
        checks,
        [
            KeywordCheckTag::Taken,
            KeywordCheckTag::Valid,
            KeywordCheckTag::HasWhitespace,
            KeywordCheckTag::ShadowsSqlWord,
            KeywordCheckTag::Invalid { max: 64 },
            KeywordCheckTag::Valid,
        ]
    );
}
