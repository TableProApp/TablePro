use std::sync::Arc;

use tablepro_core::column::{ColumnDefault, ColumnInfo};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::RowIdentity;
use tablepro_core::query_result::QueryResult;
use tablepro_core::value::Temporal;
use tablepro_core::{ServerInfo, Value};
use tablepro_driver_clickhouse::ClickHouseDialect;
use tablepro_test_support::{ConnectionScript, FakeReply};

use super::CellEdit;
use crate::catalog::TableName;
use crate::run::RunListener;
use crate::session::DatabaseSession;
use crate::test_session::started;

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

fn column(dialect: &ClickHouseDialect, name: &str, type_text: &str, primary_key: bool) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: dialect.parse_type(type_text).expect("a ClickHouse type"),
        nullable: false,
        primary_key,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

// Two rows an hour apart in the hour a clock change repeats on a New York server: both read 2024-11-03 01:00:00.
#[tokio::test]
async fn an_edit_names_the_row_picked_of_two_whose_times_read_alike() {
    let dialect = ClickHouseDialect::new(&ServerInfo::new("ClickHouse", "26.8", 26, 8, 0));
    let columns = [
        column(&dialect, "ts", "DateTime", true),
        column(&dialect, "hits", "UInt32", false),
    ];
    let shown_at = chrono::NaiveDate::from_ymd_opt(2024, 11, 3)
        .and_then(|date| date.and_hms_opt(1, 0, 0))
        .unwrap();
    let row = |hits: i64, instant: i64| {
        vec![
            Value::Timestamp(Temporal::Finite(shown_at)),
            Value::Int(hits),
            Value::Int(instant),
        ]
    };
    let read = columns
        .iter()
        .chain([&column(&dialect, "__tablepro_key_0", "Int64", false)])
        .map(ColumnInfo::result_column)
        .collect::<Vec<_>>();
    let mut script = ConnectionScript {
        dialect: Arc::new(dialect),
        ..ConnectionScript::default()
    };
    script.fetch_columns.always(FakeReply::ok(columns.to_vec()));
    script.row_identity.always(FakeReply::ok(RowIdentity::SortingKey {
        expressions: vec!["ts".to_owned()],
    }));
    script.query_bound.always(FakeReply::ok(QueryResult::new(
        read,
        vec![row(1, 1_730_610_000), row(2, 1_730_613_600)],
    )));
    let (session, tasks) = started(script);
    let session = DatabaseSession::new(session, tasks);
    let table = TableName {
        schema: None,
        name: "hourly".to_owned(),
    };

    let page = session
        .read_table_page(table.clone(), None, None, 100, 0, None, Box::new(Quiet), None)
        .await
        .unwrap();
    page.run().outcome().await.unwrap();
    let rows = page.run().result_set(0).unwrap();
    let editor = session.table_editor(table, false, None).await.unwrap();
    editor
        .set_cell(rows.clone(), 1, 1, CellEdit::Text { text: "999".to_owned() })
        .unwrap();
    let overlay = editor.overlay(rows);
    let preview = editor.preview().unwrap();

    assert_eq!(page.visible_columns(), 2);
    assert_eq!(overlay.modified_rows, [1], "the edit showed on the other row too");
    assert_eq!(
        preview.statements[0].sql,
        "ALTER TABLE `hourly` UPDATE `hits` = {p0:UInt32} WHERE `ts` = toDateTime({p1:Int64})"
    );
    assert_eq!(preview.statements[0].values, ["999", "1730613600"]);
}
