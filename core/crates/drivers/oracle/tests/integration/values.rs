use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{TableDraft, diff_table};
use tablepro_core::dml::build_insert;
use tablepro_core::edit::{CellInput, parse_literal_text};
use tablepro_core::{Connection, ResultEvent, TableRef, Value};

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

async fn an_hour_that_comes_twice_keeps_its_offset(connection: &dyn Connection) {
    // One reading of the clock, and no name that says which: half an hour apart, and an hour.
    let twice = [
        (
            "2024-04-06 14:45:00",
            "Australia/Lord_Howe",
            "2024-04-07 01:45:00+11:00",
        ),
        (
            "2024-04-06 15:15:00",
            "Australia/Lord_Howe",
            "2024-04-07 01:45:00+10:30",
        ),
        ("2014-10-25 21:30:00", "Europe/Moscow", "2014-10-26 01:30:00+04:00"),
        ("2014-10-25 22:30:00", "Europe/Moscow", "2014-10-26 01:30:00+03:00"),
    ];
    for (utc, region, shown) in twice {
        let moment = format!("SELECT TIMESTAMP '{utc} UTC' AT TIME ZONE '{region}' FROM dual");
        assert_eq!(text(&scalar(connection, &moment).await), shown, "{region}");
    }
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
    an_hour_that_comes_twice_keeps_its_offset(connection).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_value_of_a_rare_type_never_costs_the_rows_beside_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TYPE spot AS OBJECT (x NUMBER, label VARCHAR2(10))",
            "CREATE TYPE names_t AS TABLE OF VARCHAR2(10)",
            "CREATE TYPE scores_t AS VARRAY(3) OF NUMBER",
            "CREATE TABLE spots OF spot",
            "INSERT INTO spots VALUES (1, 'it''s')",
            "CREATE TABLE rare (id NUMBER PRIMARY KEY, points REF spot, names names_t, scores scores_t, at spot) \
             NESTED TABLE names STORE AS rare_names",
            "INSERT INTO rare SELECT 1, REF(s), names_t('a', NULL), scores_t(1, 2.5), VALUE(s) FROM spots s",
            "INSERT INTO rare (id) VALUES (2)",
            "CREATE TABLE by_key (id NUMBER PRIMARY KEY, note VARCHAR2(5)) ORGANIZATION INDEX",
            "INSERT INTO by_key VALUES (7, 'n')",
        ],
    )
    .await;
    let session = session(connection).await;
    let read = async |sql: &str| run_ok(session.as_ref(), sql).await;

    let rare = read("SELECT id, points, names, scores, at FROM rare ORDER BY id").await;
    let named = rare.all().into_iter().find_map(|event| match event {
        ResultEvent::ResultSetStarted { columns } => Some(columns[1].column_type.name.clone()),
        _ => None,
    });
    assert_eq!(named.as_deref(), Some("REF \"TABLEPRO\".\"SPOT\""));
    let rows = rare.rows();
    let digits = scalar(connection, "SELECT REFTOHEX(points) FROM rare WHERE id = 1").await;
    assert_eq!(rows[0][1], digits);
    assert_eq!(rows[0][2], Value::Array(vec![Value::Text("a".to_owned()), Value::Null]));
    assert_eq!(text(&rows[0][3]), "[\"1\",\"2.5\"]");
    assert_eq!(text(&rows[0][4]), "TABLEPRO.SPOT(1, 'it''s')");
    assert!(rows[1][1..].iter().all(Value::is_null), "{:?}", rows[1]);

    let address = read("SELECT ROWID, id FROM by_key").await.rows();
    let Value::Text(address) = &address[0][0] else {
        panic!("{address:?}")
    };
    assert!(address.starts_with('*'), "{address}");
    let cursor = read("SELECT id, CURSOR(SELECT 1 FROM dual) FROM by_key").await.rows();
    assert_eq!(text(&cursor[0][0]), "7");
    assert!(matches!(cursor[0][1], Value::Undecodable(_)), "{cursor:?}");
}
