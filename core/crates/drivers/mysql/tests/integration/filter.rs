//! The table filter on a JSON column, which MySQL compares by document and
//! MariaDB as the text it stores.

use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter};
use tablepro_core::statement::StatementBuilder;
use tablepro_core::{Connection, RowLimit, Value};
use tablepro_test_fixtures::MysqlFlavour;

use crate::support::{CALL, FLAVOURS, connect, setup, start, table, within};

async fn ids_where(connection: &dyn Connection, op: FilterOp, value: FilterValue, inline: bool) -> Vec<Value> {
    let docs = table("docs");
    let columns = connection
        .fetch_columns(&docs, within(CALL))
        .await
        .expect("the columns");
    let dialect = connection.dialect();
    let mut builder = match inline {
        true => StatementBuilder::inlining(),
        false => StatementBuilder::new(),
    };
    builder.push_sql(&format!("SELECT id FROM {} WHERE ", dialect.qualify(&docs)));
    let filter = FilterSet {
        rules: vec![FilterRule {
            column: "doc".to_owned(),
            op,
            value: Some(value),
        }],
        ..FilterSet::default()
    };
    build_filter(&mut builder, dialect.as_ref(), &columns, &filter).expect("a filter");
    builder.push_sql(" ORDER BY id");
    connection
        .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a filtered read")
        .rows
        .into_iter()
        .filter_map(|row| row.into_iter().next())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_json_column_filters_on_the_text_the_grid_shows() {
    let single = |text: &str| FilterValue::Single(text.to_owned());
    let list = |texts: &[&str]| FilterValue::List(texts.iter().map(|text| (*text).to_owned()).collect());
    let ids = |found: &[i64]| found.iter().copied().map(Value::Int).collect::<Vec<_>>();
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE docs (id int PRIMARY KEY, doc json)",
                r#"INSERT INTO docs VALUES (1, '5'), (2, '"x"'), (3, '{"a": 1.5, "k": "\\n"}'), (4, NULL)"#,
            ],
        )
        .await;
        let connection = connection.as_ref();
        let object = r#"{"a": 1.5, "k": "\n"}"#;

        // A shared or shown statement holds the values themselves, and reads the same rows.
        for inline in [false, true] {
            let found = ids_where(connection, FilterOp::Eq, single(object), inline).await;
            assert_eq!(found, ids(&[3]), "{flavour:?}, inline {inline}");
            let found = ids_where(connection, FilterOp::NotEq, single(object), inline).await;
            assert_eq!(found, ids(&[1, 2]), "{flavour:?}, inline {inline}");
            let found = ids_where(connection, FilterOp::In, list(&["5", object]), inline).await;
            assert_eq!(found, ids(&[1, 3]), "{flavour:?}, inline {inline}");
            let found = ids_where(connection, FilterOp::NotIn, list(&["5", object]), inline).await;
            assert_eq!(found, ids(&[2]), "{flavour:?}, inline {inline}");
        }
        if flavour == MysqlFlavour::Mysql {
            let reordered = single(r#"{"k": "\n", "a": 1.5}"#);
            assert_eq!(ids_where(connection, FilterOp::Eq, reordered, false).await, ids(&[3]));
        }
        connection.close().await.expect("a close");
    }
}
