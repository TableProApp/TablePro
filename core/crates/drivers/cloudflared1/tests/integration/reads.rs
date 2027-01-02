//! The catalog, pages, filters and values of a live D1 database.

use tablepro_core::browse::{ExportFields, ExportRequest, SortKey, build_count, build_export};
use tablepro_core::column::ColumnKind;
use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue};
use tablepro_core::meta::{ObjectScope, PagePosition};
use tablepro_core::value::Value;
use tablepro_core::{ReadStatement, TableRef};

use crate::support::{CALL, EventSink, Events, browsed, close, connect, live, rows, run, session, setup, within};

/// Past the 50 bytes D1 gives a LIKE pattern.
const LONG: &str = "A 50% text_ longer than D1 lets a LIKE pattern be, by far";
const LARGE: i64 = 9_007_199_254_740_993;

fn rule(column: &str, op: FilterOp, value: &str) -> FilterSet {
    FilterSet {
        rules: vec![FilterRule {
            column: column.to_owned(),
            op,
            value: Some(FilterValue::Single(value.to_owned())),
        }],
        ..FilterSet::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn the_catalog_lists_a_table_and_its_structure() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-child\"",
            "DROP TABLE IF EXISTS \"tablepro-throwaway-parent\"",
            "CREATE TABLE \"tablepro-throwaway-parent\" (id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT 'x')",
            "CREATE TABLE \"tablepro-throwaway-child\" (id INTEGER PRIMARY KEY, \
             parent INTEGER REFERENCES \"tablepro-throwaway-parent\" (id) ON DELETE CASCADE)",
            "CREATE UNIQUE INDEX \"tablepro-throwaway-by-name\" ON \"tablepro-throwaway-parent\" (name)",
        ],
    )
    .await;

    let objects = connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects");
    let names: Vec<&str> = objects.iter().map(|object| object.name.as_str()).collect();
    assert!(names.contains(&"tablepro-throwaway-parent"), "{names:?}");
    assert!(names.contains(&"tablepro-throwaway-child"), "{names:?}");
    assert!(!names.iter().any(|name| name.starts_with("_cf_")), "{names:?}");

    let parent = browsed(connection.as_ref(), "tablepro-throwaway-parent").await;
    assert_eq!(parent.columns.len(), 2);
    assert!(parent.columns[0].primary_key);
    assert!(matches!(parent.columns[0].column_type.kind, ColumnKind::Integer(_)));
    assert!(!parent.columns[1].nullable);
    let indexes = connection
        .fetch_indexes(&parent.table, within(CALL))
        .await
        .expect("the indexes");
    assert!(indexes.iter().any(|index| index.name == "tablepro-throwaway-by-name"));
    let keys = connection
        .fetch_foreign_keys(&TableRef::unqualified("tablepro-throwaway-child"), within(CALL))
        .await
        .expect("the foreign keys");
    assert_eq!(keys.len(), 1);

    setup(
        connection.as_ref(),
        &[
            "DROP TABLE \"tablepro-throwaway-child\"",
            "DROP TABLE \"tablepro-throwaway-parent\"",
        ],
    )
    .await;
    close(connection).await;
}

/// Keys either side of 2^53, where a JSON number starts to round: a page
/// that started at a rounded key would skip or repeat a row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn pages_by_key_reach_every_row_once_past_what_json_keeps() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-pages\"",
            "CREATE TABLE \"tablepro-throwaway-pages\" (id INTEGER PRIMARY KEY, n)",
            "WITH RECURSIVE c(x) AS (SELECT 0 UNION ALL SELECT x + 1 FROM c WHERE x < 24) \
             INSERT INTO \"tablepro-throwaway-pages\" SELECT 9007199254740980 + x, x FROM c",
        ],
    )
    .await;
    let pages = browsed(connection.as_ref(), "tablepro-throwaway-pages").await;
    let expected: Vec<Value> = (0..25).map(|x| Value::Int(9_007_199_254_740_980 + x)).collect();
    let all = FilterSet::default();

    for sort in [
        vec![],
        vec![SortKey {
            column: 0,
            ascending: false,
        }],
    ] {
        let mut seen = Vec::new();
        let mut position = PagePosition::First;
        loop {
            let page = pages.page(connection.as_ref(), &all, &sort, &position, 7).await;
            let ids: Vec<Value> = page.result.rows.iter().map(|row| row[0].clone()).collect();
            let full = ids.len() == 7;
            seen.extend(ids);
            if !full {
                break;
            }
            // A sorted table is paged by offset, which the page doesn't hand back.
            position = match sort.is_empty() {
                true => page.next.expect("a full page names the next one"),
                false => PagePosition::Offset(seen.len() as u64),
            };
            assert!(seen.len() <= 25, "a page came twice: {seen:?}");
        }
        if !sort.is_empty() {
            seen.reverse();
        }
        assert_eq!(seen, expected);
    }

    let total = connection
        .count_rows(
            &build_count(&*connection.dialect(), &pages.table, &pages.columns, &all).expect("a count"),
            within(CALL),
        )
        .await
        .expect("a total");
    assert_eq!(total, 25);

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-pages\""]).await;
    close(connection).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn every_storage_class_reads_as_it_is_stored() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-values\"",
            "CREATE TABLE \"tablepro-throwaway-values\" (id INTEGER PRIMARY KEY, whole INTEGER, any_kind, r REAL, t TEXT, b BLOB)",
            "INSERT INTO \"tablepro-throwaway-values\" VALUES \
             (1, 9007199254740993, 9223372036854775807, 0.5, 'tablepro', X'00FF'), \
             (2, -9223372036854775808, 1e17, 1e17, '', X''), \
             (3, NULL, NULL, NULL, NULL, NULL), \
             (4, 5, '9007199254740993', -1.25, 'é ''quoted'' \"text\"', X'61')",
        ],
    )
    .await;
    let values = browsed(connection.as_ref(), "tablepro-throwaway-values").await;
    let text = |text: &str| Value::Text(text.to_owned());
    let expected = vec![
        vec![
            Value::Int(1),
            Value::Int(LARGE),
            Value::Int(i64::MAX),
            Value::Float64(0.5),
            text("tablepro"),
            Value::Bytes(vec![0, 255]),
        ],
        vec![
            Value::Int(2),
            Value::Int(i64::MIN),
            Value::Float64(1e17),
            Value::Float64(1e17),
            text(""),
            Value::Bytes(Vec::new()),
        ],
        vec![
            Value::Int(3),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ],
        vec![
            Value::Int(4),
            Value::Int(5),
            text("9007199254740993"),
            Value::Float64(-1.25),
            text("é 'quoted' \"text\""),
            Value::Bytes(b"a".to_vec()),
        ],
    ];

    let all = FilterSet::default();
    let page = values
        .page(connection.as_ref(), &all, &[], &PagePosition::First, 10)
        .await;
    assert_eq!(page.result.rows, expected);

    let request = ExportRequest {
        table: &values.table,
        columns: &values.columns,
        filter: &all,
        sort: &[],
        identity: &values.identity,
        fields: ExportFields::Listed,
    };
    let export = build_export(&*connection.dialect(), &request).expect("an export");
    let events = Events::default();
    connection
        .stream_read(
            &ReadStatement::Generated(export),
            Box::new(EventSink(events.clone())),
            within(CALL),
        )
        .await
        .expect("the export");
    assert_eq!(events.rows(), expected);

    // In SQL the user wrote nothing marks the rounded value, so it is not shown as if it were exact.
    let session = session(connection.as_ref()).await;
    let (summary, events) = run(
        session.as_ref(),
        "SELECT whole, CAST(whole AS TEXT) FROM \"tablepro-throwaway-values\" WHERE id = 1",
    )
    .await;
    assert!(summary.succeeded(), "{summary:?}");
    assert!(
        events
            .notices()
            .iter()
            .any(|notice| notice.contains("CAST(whole AS TEXT)")),
        "{:?}",
        events.notices()
    );
    let row = &events.rows()[0];
    assert!(matches!(row[0], Value::Undecodable(_)), "{row:?}");
    assert_eq!(row[1], text("9007199254740993"));

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-values\""]).await;
    close(connection).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_filter_takes_wildcards_and_quotes_as_typed() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-filters\"",
            "CREATE TABLE \"tablepro-throwaway-filters\" (id INTEGER PRIMARY KEY, \"odd \"\"name\" TEXT, n INTEGER)",
            "INSERT INTO \"tablepro-throwaway-filters\" VALUES (1, '50% off', 9007199254740993), (2, '50 off', 5), \
             (3, 'a_b', 9007199254740992), (4, 'aXb', NULL), (5, 'it''s \"here\"', 1), (6, 'back\\slash', 2)",
            &format!(
                "INSERT INTO \"tablepro-throwaway-filters\" VALUES (7, '{LONG}', 0), (8, '{LONG}.', 0), (9, '{LONG}{LONG}', 0), \
                 (10, 'A 50% text_ longer than D1''s LIKE pattern may be, or not', 0)"
            ),
        ],
    )
    .await;
    let filters = browsed(connection.as_ref(), "tablepro-throwaway-filters").await;
    let odd = "odd \"name";

    for (filter, expected) in [
        (rule(odd, FilterOp::Contains, "0% o"), vec![1]),
        (rule(odd, FilterOp::Contains, "_b"), vec![3]),
        (rule(odd, FilterOp::Like, "a_b"), vec![3, 4]),
        (rule(odd, FilterOp::Eq, "it's \"here\""), vec![5]),
        (rule(odd, FilterOp::EndsWith, "\\slash"), vec![6]),
        (rule("n", FilterOp::Eq, "9007199254740993"), vec![1]),
        (rule("n", FilterOp::GtEq, "9007199254740992"), vec![1, 3]),
        (rule("n", FilterOp::Eq, "5"), vec![2]),
        (rule(odd, FilterOp::Contains, LONG), vec![7, 8, 9]),
        (rule(odd, FilterOp::StartsWith, &LONG.to_lowercase()), vec![7, 8, 9]),
        (rule(odd, FilterOp::EndsWith, LONG), vec![7, 9]),
    ] {
        let page = filters
            .page(connection.as_ref(), &filter, &[], &PagePosition::First, 10)
            .await;
        let found: Vec<Value> = page.result.rows.iter().map(|row| row[0].clone()).collect();
        let expected: Vec<Value> = expected.into_iter().map(Value::Int).collect();
        assert_eq!(found, expected, "{filter:?}");
    }

    let left = rows(
        connection.as_ref(),
        "SELECT count(*) FROM \"tablepro-throwaway-filters\"",
    )
    .await;
    assert_eq!(left, vec![vec![Value::Int(10)]]);
    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-filters\""]).await;
    close(connection).await;
}
