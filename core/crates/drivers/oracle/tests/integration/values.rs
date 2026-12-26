use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{TableDraft, diff_table};
use tablepro_core::dml::build_insert;
use tablepro_core::edit::{CellInput, parse_literal_text};
use tablepro_core::{Connection, TableRef, Value};

use crate::support::{CALL, columns, connect, owned, rows, run_ok, scalar, session, setup, start, text, within, write};

async fn insert(connection: &dyn Connection, table: &TableRef, cells: &[&str]) {
    let columns = columns(connection, table).await;
    let cells: Vec<CellInput> = columns
        .iter()
        .zip(cells)
        .map(|(column, text)| match *text {
            "" => CellInput::Default,
            text => CellInput::Value(parse_literal_text(text, &column.column_type).expect("a value")),
        })
        .collect();
    let insert = build_insert(connection.dialect().as_ref(), table, &columns, &cells).expect("an insert");
    write(connection, vec![insert]).await.expect("the insert");
}

fn texts(rows: Vec<Vec<Value>>) -> Vec<Vec<String>> {
    rows.iter().map(|row| row.iter().map(text).collect()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_value_reads_as_it_was_stored_and_goes_back_the_same() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE moments (id NUMBER(5) PRIMARY KEY, zoned TIMESTAMP(3) WITH TIME ZONE, \
             here TIMESTAMP(0) WITH LOCAL TIME ZONE, doc BFILE)",
            "CREATE TYPE meeting AS OBJECT (starts TIMESTAMP(0) WITH TIME ZONE)",
        ],
    )
    .await;
    let table = owned("MOMENTS");
    let stored = [
        ["1", "2024-01-02 03:04:05.500+05:30", "", ""],
        ["2", "2024-01-02 03:04:05-03:30", "", "BFILENAME('DOCS', 'it''s.pdf')"],
        ["3", "2024-07-02 03:04:05.500 Europe/Paris", "", ""],
        ["4", "2024-10-27 02:30:00 Europe/Paris CEST", "", ""],
        ["5", "2024-10-27 02:30:00 Europe/Paris CET", "", ""],
        ["6", "-0044-03-15 12:00:00+00:00", "", ""],
        ["7", "", "2024-07-02 03:04:05+00:00", ""],
    ];
    for row in &stored {
        insert(connection, &table, row).await;
    }
    let read = "SELECT id, zoned, doc FROM moments ORDER BY id";

    let first = rows(connection, read).await;
    let shown = texts(first.clone());

    for (row, stored) in shown.iter().zip(&stored).filter(|(row, _)| row[0] != "6") {
        assert_eq!([row[1].as_str(), row[2].as_str()], [stored[1], stored[3]]);
    }
    assert!(matches!(first[0][1], Value::TimestampTz(_)), "{:?}", first[0][1]);

    let columns = columns(connection, &table).await;
    let copies: Vec<String> = first
        .iter()
        .map(|row| {
            let literal = |index: usize, column: usize| {
                connection
                    .dialect()
                    .literal(&row[index], &columns[column].column_type)
                    .expect("a literal")
            };
            format!(
                "INSERT INTO moments (id, zoned, doc) VALUES ({} + 10, {}, {})",
                literal(0, 0),
                literal(1, 1),
                literal(2, 3)
            )
        })
        .collect();
    setup(connection, &copies.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let again = texts(
        rows(
            connection,
            "SELECT id - 10, zoned, doc FROM moments WHERE id > 10 ORDER BY id",
        )
        .await,
    );
    assert_eq!(again, shown);
    assert_eq!(
        text(
            &scalar(
                connection,
                "SELECT COUNT(*) FROM moments a JOIN moments b ON b.id = a.id + 10 AND DUMP(a.zoned) = DUMP(b.zoned)"
            )
            .await
        ),
        stored.len().to_string()
    );

    let session = session(connection).await;
    run_ok(session.as_ref(), "ALTER SESSION SET TIME_ZONE = 'America/New_York'").await;
    let here = "SELECT here FROM moments WHERE id = 7";
    assert_eq!(
        texts(run_ok(session.as_ref(), here).await.rows()),
        [["2024-07-01 23:04:05-04:00"]]
    );
    run_ok(session.as_ref(), "ALTER SESSION SET TIME_ZONE = '+07:00'").await;
    assert_eq!(
        texts(run_ok(session.as_ref(), here).await.rows()),
        [["2024-07-02 10:04:05+07:00"]]
    );
    assert_eq!(
        texts(
            run_ok(
                session.as_ref(),
                "SELECT meeting(TIMESTAMP '2024-07-02 03:04:05 Europe/Paris') FROM dual"
            )
            .await
            .rows()
        ),
        [["TABLEPRO.MEETING('2024-07-02 03:04:05 Europe/Paris')"]]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_of_defaults_goes_in_and_a_default_on_null_stays_one() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let modern = fixture.version().major() >= 12;
    let (numbered, on_null) = match modern {
        true => ("GENERATED ALWAYS AS IDENTITY", "ON NULL"),
        false => ("DEFAULT 1", ""),
    };
    setup(
        connection,
        &[
            &format!("CREATE TABLE filled (id NUMBER {numbered}, state VARCHAR2(10) DEFAULT {on_null} 'new')"),
            "CREATE TABLE plain (id NUMBER, note VARCHAR2(10))",
        ],
    )
    .await;
    for name in ["FILLED", "PLAIN"] {
        insert(connection, &owned(name), &["", ""]).await;
    }
    assert_eq!(
        texts(rows(connection, "SELECT TO_CHAR(id), state FROM filled").await),
        [["1", "new"]]
    );
    assert_eq!(texts(rows(connection, "SELECT id, note FROM plain").await), [["", ""]]);

    let table = owned("FILLED");
    let edit = async |default: ColumnDefault| {
        let original = connection
            .fetch_table_definition(&table, within(CALL))
            .await
            .expect("a definition");
        let mut draft = TableDraft::from_definition(&original);
        draft.columns[1].default = default;
        let dialect = connection.dialect();
        let plan = dialect
            .ddl()
            .expect("a DDL dialect")
            .plan_alter_table(&original, &diff_table(&original, &draft))
            .expect("a plan");
        setup(connection, &plan.sql()).await;
        connection
            .fetch_table_definition(&table, within(CALL))
            .await
            .expect("a definition")
            .columns
            .remove(1)
    };

    let edited = edit(ColumnDefault::Literal(Value::Text("old".to_owned()))).await;
    assert_eq!(edited.info.default.literal().map(text).as_deref(), Some("old"));
    assert_eq!(edited.attributes.unmodeled.len(), usize::from(modern));
    let cleared = edit(ColumnDefault::None).await;
    assert!(cleared.attributes.unmodeled.is_empty(), "{cleared:?}");
}
