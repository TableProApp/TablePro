use super::*;
use crate::SavedQueryDatabase;
use crate::paths::StoragePaths;

async fn store(root: &tempfile::TempDir) -> SavedQueries {
    let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
    SavedQueryDatabase::open(&paths).await.expect("open").saved_queries()
}

fn imported(name: &str, sql: &str, connection: Option<Uuid>, keyword: Option<&str>) -> ImportedQuery {
    ImportedQuery {
        query: NewSavedQuery {
            name: name.to_owned(),
            query: sql.to_owned(),
            connection_id: connection,
            connection_name: String::new(),
        },
        keyword: keyword.map(str::to_owned),
    }
}

fn added(outcome: &ImportOutcome) -> (&str, Option<&str>, Option<KeywordDrop>) {
    match outcome {
        ImportOutcome::Added {
            name, keyword, dropped, ..
        } => (name.as_str(), keyword.as_deref(), *dropped),
        other => panic!("not added: {other:?}"),
    }
}

#[tokio::test]
async fn an_imported_query_is_saved_with_its_keyword() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;

    let outcomes = store
        .import(&[imported(
            "Count rows",
            "SELECT COUNT(*) FROM ${1:t};",
            None,
            Some(" cnt "),
        )])
        .await
        .expect("import");

    assert_eq!(added(&outcomes[0]), ("Count rows", Some("cnt"), None));
    let ImportOutcome::Added { id, .. } = &outcomes[0] else {
        panic!("not added");
    };
    let saved = store.get(*id).await.expect("get").expect("the query");
    assert_eq!(saved.query, "SELECT COUNT(*) FROM ${1:t};");
    assert_eq!(saved.connection_id, None);
    assert_eq!(saved.keyword.as_deref(), Some("cnt"));
}

#[tokio::test]
async fn a_keyword_in_use_anywhere_is_dropped_and_the_query_kept() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    let elsewhere = store
        .save(NewSavedQuery {
            name: "theirs".to_owned(),
            query: "SELECT 1".to_owned(),
            connection_id: Some(Uuid::new_v4()),
            connection_name: "db".to_owned(),
        })
        .await
        .expect("save")
        .id;
    store.set_keyword(elsewhere, Some("Cnt")).await.expect("a keyword");

    let outcomes = store
        .import(&[imported("mine", "SELECT 2", None, Some("cnt"))])
        .await
        .expect("import");

    assert_eq!(added(&outcomes[0]), ("mine", None, Some(KeywordDrop::InUse)));
    assert_eq!(store.list(None).await.expect("list").len(), 2);
}

#[tokio::test]
async fn an_sql_word_or_two_words_is_dropped_as_invalid() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;

    let outcomes = store
        .import(&[
            imported("a", "SELECT 1", None, Some("SELECT")),
            imported("b", "SELECT 2", None, Some("two words")),
            imported("c", "SELECT 3", None, Some(&"x".repeat(65))),
        ])
        .await
        .expect("import");

    for outcome in &outcomes {
        assert_eq!(added(outcome).2, Some(KeywordDrop::Invalid), "{outcome:?}");
    }
}

#[tokio::test]
async fn the_first_of_two_asking_for_one_keyword_keeps_it() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;

    let outcomes = store
        .import(&[
            imported("first", "SELECT 1", None, Some("cnt")),
            imported("second", "SELECT 2", None, Some("CNT")),
        ])
        .await
        .expect("import");

    assert_eq!(added(&outcomes[0]), ("first", Some("cnt"), None));
    assert_eq!(added(&outcomes[1]), ("second", None, Some(KeywordDrop::InUse)));
}

#[tokio::test]
async fn a_name_the_place_holds_with_other_sql_takes_the_next_free_number() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;

    let outcomes = store
        .import(&[
            imported("Count", "SELECT 1", None, None),
            imported("Count", "SELECT 2", None, None),
            imported("Count", "SELECT 3", None, None),
        ])
        .await
        .expect("import");

    let saved: Vec<&str> = outcomes.iter().map(|outcome| added(outcome).0).collect();
    assert_eq!(saved, ["Count", "Count (2)", "Count (3)"]);
}

#[tokio::test]
async fn a_query_saved_under_its_name_in_any_case_with_its_sql_is_skipped() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    store
        .import(&[imported("Count", "SELECT 1", None, Some("cnt"))])
        .await
        .expect("import");

    let again = store
        .import(&[imported(" count ", "  SELECT 1\n", None, Some("cnt"))])
        .await
        .expect("import again");

    assert_eq!(again, [ImportOutcome::AlreadySaved]);
    assert_eq!(store.list(None).await.expect("list").len(), 1);
}

#[tokio::test]
async fn a_query_over_the_size_limit_is_not_saved_and_the_rest_are() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;

    let outcomes = store
        .import(&[
            imported("big", &"x".repeat(MAX_QUERY_BYTES + 1), None, None),
            imported("small", "SELECT 1", None, None),
        ])
        .await
        .expect("import");

    assert_eq!(outcomes[0], ImportOutcome::TooLarge);
    assert_eq!(added(&outcomes[1]).0, "small");
}

#[tokio::test]
async fn an_import_tells_the_followers_once() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    let mut changes = store.changes();
    let before = *changes.borrow_and_update();

    store
        .import(&[
            imported("a", "SELECT 1", None, None),
            imported("b", "SELECT 2", None, None),
        ])
        .await
        .expect("import");

    assert_eq!(*changes.borrow_and_update(), before.wrapping_add(1));
}

#[tokio::test]
async fn a_query_saved_under_a_numbered_name_is_skipped_when_imported_again() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    store
        .import(&[imported("Count", "SELECT 1", None, None)])
        .await
        .expect("import");
    let first = store
        .import(&[imported("Count", "SELECT 2", None, None)])
        .await
        .expect("import");
    assert_eq!(added(&first[0]).0, "Count (2)");

    let again = store
        .import(&[imported("Count", "SELECT 2", None, None)])
        .await
        .expect("import again");

    assert_eq!(again, [ImportOutcome::AlreadySaved]);
    assert_eq!(store.list(None).await.expect("list").len(), 2);
}
