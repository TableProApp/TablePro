//! Filters on columns that are not text but are searched as text.

use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter};
use tablepro_core::meta::TableRef;
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{Connection, ReadStatement, RowLimit, TlsConfig, Value, WorkspaceSettings};
use tablepro_test_fixtures::CockroachFixture;
use tablepro_test_support::conformance::test_liveness;

use crate::support::{
    CALL, EventSink, Events, connect, connect_with, direct, options_over, password, scalar, setup, start, statement,
    within,
};

async fn ids_where(connection: &dyn Connection, column: &str, op: FilterOp, text: &str) -> Vec<Value> {
    let table = TableRef::new(Some("public".to_owned()), "docs");
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    let dialect = connection.dialect();
    let mut builder = StatementBuilder::new();
    builder.push_sql(&format!("SELECT id FROM {} WHERE ", dialect.qualify(&table)));
    let filter = FilterSet {
        rules: vec![FilterRule {
            column: column.to_owned(),
            op,
            value: Some(FilterValue::Single(text.to_owned())),
        }],
        ..FilterSet::default()
    };
    build_filter(&mut builder, dialect.as_ref(), &columns, &filter).expect("a filter");
    builder.push_sql(" ORDER BY id");
    connection
        .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the filtered rows")
        .rows
        .into_iter()
        .filter_map(|row| row.into_iter().next())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn contains_and_equals_on_json_jsonb_xml_and_enum() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TYPE mood AS ENUM ('calm', 'cross')",
            "CREATE TABLE docs (id int PRIMARY KEY, j json, jb jsonb, x xml, m mood)",
            "INSERT INTO docs VALUES \
             (1, '{\"tag\":\"red\"}', '{\"tag\":\"red\"}', '<a>red</a>', 'calm'), \
             (2, '{\"tag\":\"blue\"}', '{\"tag\":\"blue\"}', '<a>blue</a>', 'cross')",
        ],
    )
    .await;
    let first = || vec![Value::Int(1)];

    for column in ["j", "jb", "x"] {
        assert_eq!(
            ids_where(connection.as_ref(), column, FilterOp::Contains, "red").await,
            first(),
            "{column}"
        );
    }
    assert_eq!(
        ids_where(connection.as_ref(), "m", FilterOp::StartsWith, "ca").await,
        first()
    );
    assert_eq!(
        ids_where(connection.as_ref(), "j", FilterOp::Eq, "{\"tag\":\"red\"}").await,
        first()
    );
    assert_eq!(
        ids_where(connection.as_ref(), "x", FilterOp::Eq, "<a>red</a>").await,
        first()
    );
    assert_eq!(ids_where(connection.as_ref(), "m", FilterOp::Eq, "calm").await, first());
}

/// A binary key followed from another table arrives as its hex text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn equals_on_bytea_takes_the_hex_form() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE docs (id int PRIMARY KEY, b bytea)",
            "INSERT INTO docs VALUES (1, '\\x0aff'), (2, '\\x0a')",
        ],
    )
    .await;

    assert_eq!(
        ids_where(connection.as_ref(), "b", FilterOp::Eq, "0x0AFF").await,
        vec![Value::Int(1)]
    );
    assert_eq!(
        ids_where(connection.as_ref(), "b", FilterOp::NotEq, "0x0aff").await,
        vec![Value::Int(2)]
    );
}

/// None of these has a LIKE of its own but citext, whose LIKE ignores
/// case, a domain over it included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn text_operators_on_types_with_no_text_form_of_their_own_and_on_citext() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE EXTENSION hstore",
            "CREATE EXTENSION ltree",
            "CREATE EXTENSION citext",
            "CREATE DOMAIN email AS citext",
            "CREATE TABLE docs (id int PRIMARY KEY, h hstore, v tsvector, l ltree, r int4range, d daterange, \
             c citext, e email)",
            "INSERT INTO docs VALUES \
             (1, 'color=>red', 'red fox', 'top.red', '[10,20)', '[2024-01-01,2024-02-01)', 'Red', 'Red@example.com'), \
             (2, 'color=>blue', 'blue whale', 'sea.blue', '[30,40)', '[2025-01-01,2025-02-01)', 'Blue', \
              'Blue@example.com')",
        ],
    )
    .await;

    for (column, op, text) in [
        ("h", FilterOp::Contains, "red"),
        ("v", FilterOp::Contains, "red"),
        ("l", FilterOp::StartsWith, "top"),
        ("l", FilterOp::EndsWith, ".red"),
        ("r", FilterOp::StartsWith, "[10"),
        ("r", FilterOp::EndsWith, "20)"),
        ("d", FilterOp::Like, "%2024-02%"),
        ("c", FilterOp::Contains, "red"),
        ("c", FilterOp::Eq, "RED"),
        ("e", FilterOp::StartsWith, "red@"),
        ("e", FilterOp::Eq, "red@EXAMPLE.com"),
    ] {
        assert_eq!(
            ids_where(connection.as_ref(), column, op, text).await,
            vec![Value::Int(1)],
            "{column} {op:?} {text}"
        );
    }
}

// A page, a count and an export read a typed filter's backslash the way the filter check did.
async fn reads_a_backslash_as_a_character(connection: &dyn Connection) {
    let path = vec![Value::Text("C:\\".into())];
    let page = connection
        .query_bound(
            &statement(r"SELECT 'C:\' AS path"),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("the page");
    assert_eq!(page.rows, vec![path.clone()]);

    let count = statement(r"SELECT count(*) FROM (VALUES (1)) AS t (n) WHERE 'C:\' <> 'D:\'");
    assert_eq!(connection.count_rows(&count, within(CALL)).await.expect("the count"), 1);

    let events = Events::default();
    connection
        .stream_read(
            &ReadStatement::Generated(statement(r"SELECT 'C:\' AS path")),
            Box::new(EventSink::new(&events)),
            within(CALL),
        )
        .await
        .expect("the export");
    assert_eq!(events.rows(), vec![path]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_backslash_in_a_filter_or_a_default_is_a_character_whatever_the_role_sets() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    reads_a_backslash_as_a_character(owner.as_ref()).await;

    setup(
        owner.as_ref(),
        &["ALTER ROLE CURRENT_USER SET standard_conforming_strings = off"],
    )
    .await;
    let escaping = connect(&fixture, false).await;
    assert_eq!(
        scalar(
            escaping.as_ref(),
            "SELECT current_setting('standard_conforming_strings')"
        )
        .await,
        Value::Text("off".into())
    );

    reads_a_backslash_as_a_character(escaping.as_ref()).await;

    setup(
        escaping.as_ref(),
        &[
            "CREATE TABLE folders (id int)",
            r"ALTER TABLE folders ADD COLUMN path text DEFAULT 'C:\temp'",
            "INSERT INTO folders (id) VALUES (1)",
        ],
    )
    .await;
    assert_eq!(
        scalar(escaping.as_ref(), "SELECT path FROM folders").await,
        Value::Text(r"C:\temp".into())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn cockroachdb_reads_a_backslash_in_a_filter_as_a_character() {
    let fixture = CockroachFixture::start().await.expect("a CockroachDB container");
    let connection = connect_with(options_over(
        direct(fixture.host(), fixture.port(), &test_liveness()),
        password(&fixture.password_credentials()),
        fixture.database(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        test_liveness(),
    ))
    .await;

    reads_a_backslash_as_a_character(connection.as_ref()).await;
}
