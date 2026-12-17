use std::time::{Duration, SystemTime};

use super::*;
use crate::SavedQueryDatabase;
use crate::paths::StoragePaths;
use crate::saved_queries::NewSavedQuery;

async fn store(root: &tempfile::TempDir) -> SavedQueries {
    let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
    SavedQueryDatabase::open(&paths).await.expect("open").saved_queries()
}

async fn saved(store: &SavedQueries, name: &str, connection: Option<Uuid>, keyword: Option<&str>) -> Uuid {
    let id = store
        .save(NewSavedQuery {
            name: name.to_owned(),
            query: format!("SELECT '{name}'"),
            connection_id: connection,
            connection_name: "local".to_owned(),
        })
        .await
        .expect("save")
        .id;
    store.set_keyword(id, keyword).await.expect("a keyword");
    id
}

fn query(name: &str, connection: Option<Uuid>, keyword: &str, created_secs: u64) -> SavedQuery {
    SavedQuery {
        id: Uuid::new_v4(),
        name: name.to_owned(),
        query: format!("SELECT '{name}'"),
        connection_id: connection,
        connection_name: "local".to_owned(),
        keyword: Some(keyword.to_owned()),
        folder_id: None,
        order: 0,
        created_at: SystemTime::UNIX_EPOCH + Duration::from_secs(created_secs),
        updated_at: SystemTime::UNIX_EPOCH,
    }
}

fn names<'a>(queries: &[&'a SavedQuery]) -> Vec<&'a str> {
    queries.iter().map(|query| query.name.as_str()).collect()
}

#[test]
fn a_keyword_that_is_an_sql_word_in_any_case_shadows_it() {
    for word in ["select", "SELECT", "Where", "end", "null"] {
        assert!(shadows_sql_keyword(word), "{word}");
    }
    for word in ["sel", "selects", "vacuum", "cnt"] {
        assert!(!shadows_sql_keyword(word), "{word}");
    }
}

#[test]
fn the_connections_own_query_beats_a_global_one_with_its_keyword() {
    let connection = Uuid::new_v4();
    let queries = [
        query("global", None, "cnt", 1),
        query("own", Some(connection), "CNT", 5),
        query("elsewhere", Some(Uuid::new_v4()), "other", 0),
    ];

    assert_eq!(names(&expanding_in(&queries, Some(connection))), ["own"]);
    assert_eq!(names(&expanding_in(&queries, None)), ["global"]);
}

#[test]
fn among_queries_of_one_place_the_one_created_first_keeps_the_keyword() {
    let queries = [
        query("newer", None, "cnt", 9),
        query("older", None, "cnt", 2),
        query("plain", None, "vac", 4),
    ];

    assert_eq!(names(&expanding_in(&queries, None)), ["older", "plain"]);
}

#[test]
fn a_query_with_no_keyword_expands_nowhere() {
    let mut plain = query("plain", None, "x", 0);
    plain.keyword = None;

    assert!(expanding_in(&[plain], None).is_empty());
}

#[tokio::test]
async fn with_keywords_lists_every_query_that_has_one() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    let connection = Uuid::new_v4();
    saved(&store, "global", None, Some("cnt")).await;
    saved(&store, "own", Some(connection), Some("vac")).await;
    saved(&store, "plain", Some(connection), None).await;

    let listed = store.with_keywords().await.expect("list");

    let mut keywords: Vec<&str> = listed.iter().filter_map(|query| query.keyword.as_deref()).collect();
    keywords.sort_unstable();
    assert_eq!(keywords, ["cnt", "vac"]);
}

#[tokio::test]
async fn a_keyword_is_available_where_set_keyword_would_take_it() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    let (mine, other) = (Uuid::new_v4(), Uuid::new_v4());
    let global = saved(&store, "global", None, Some("cnt")).await;
    let own = saved(&store, "own", Some(mine), Some("vac")).await;

    assert!(!store.keyword_available("CNT", Some(other), None).await.expect("check"));
    assert!(!store.keyword_available("vac", None, None).await.expect("check"));
    assert!(store.keyword_available("vac", Some(other), None).await.expect("check"));
    assert!(!store.keyword_available("vac", Some(mine), None).await.expect("check"));
    assert!(
        store
            .keyword_available("vac", Some(mine), Some(own))
            .await
            .expect("check")
    );
    assert!(store.keyword_available("cnt", None, Some(global)).await.expect("check"));
    assert!(
        store
            .keyword_available("  ", Some(mine), None)
            .await
            .expect("a blank keyword")
    );
    assert!(matches!(
        store.keyword_available("two words", None, None).await,
        Err(StorageError::KeywordInvalid { .. })
    ));
}

#[test]
fn a_keyword_check_follows_the_macos_fields_order() {
    assert_eq!(keyword_check("", false), KeywordCheck::Valid);
    assert_eq!(keyword_check("a b", false), KeywordCheck::HasWhitespace);
    assert_eq!(keyword_check(&"k".repeat(65), true), KeywordCheck::Invalid { max: 64 });
    assert_eq!(keyword_check("cnt", false), KeywordCheck::Taken);
    assert_eq!(keyword_check("From", true), KeywordCheck::ShadowsSqlWord);
    assert_eq!(keyword_check("cnt", true), KeywordCheck::Valid);
}

#[tokio::test]
async fn check_keyword_reads_whether_the_keyword_is_taken_where_its_query_shows() {
    let root = tempfile::tempdir().expect("tempdir");
    let store = store(&root).await;
    let (mine, other) = (Uuid::new_v4(), Uuid::new_v4());
    let own = saved(&store, "own", Some(mine), Some("vac")).await;

    assert_eq!(
        store.check_keyword(" vac ", Some(mine), None).await.expect("check"),
        KeywordCheck::Taken
    );
    assert_eq!(
        store.check_keyword("vac", Some(mine), Some(own)).await.expect("check"),
        KeywordCheck::Valid
    );
    assert_eq!(
        store.check_keyword("vac", Some(other), None).await.expect("check"),
        KeywordCheck::Valid
    );
    assert_eq!(
        store.check_keyword("two words", Some(mine), None).await.expect("check"),
        KeywordCheck::HasWhitespace
    );
}
