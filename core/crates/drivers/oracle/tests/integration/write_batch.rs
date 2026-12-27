use tablepro_core::browse::{PageRequest, build_page, split_page};
use tablepro_core::edit::{CellInput, parse_literal_text};
use tablepro_core::filter::FilterSet;
use tablepro_core::meta::{EngineRowId, PagePosition, RowIdentity};
use tablepro_core::save::{ChangeSet, RowChange, RowUpdate, plan_save};
use tablepro_core::{Connection, DriverError, RowLimit, ServerCode, TableRef, Value, WriteReport};

use crate::support::{CALL, columns, connect, owned, rows, scalar, setup, start, statement, text, within, write};

pub struct Page {
    pub rows: Vec<Vec<Value>>,
    pub keys: Vec<Vec<Value>>,
}

pub async fn page(connection: &dyn Connection, table: &TableRef) -> Page {
    let columns = columns(connection, table).await;
    let identity = connection.row_identity(table, within(CALL)).await.expect("an identity");
    let spec = build_page(
        connection.dialect().as_ref(),
        &PageRequest {
            table,
            columns: &columns,
            filter: &FilterSet::default(),
            sort: &[],
            identity: &identity,
            position: &PagePosition::First,
            limit: 100,
        },
    )
    .expect("a page query");
    let result = connection
        .query_bound(&spec.statement, RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the page");
    let page = split_page(result, &spec).expect("a page");
    Page {
        rows: page.rows,
        keys: page.keys.into_iter().map(|key| key.expect("a row key")).collect(),
    }
}

pub async fn save(
    connection: &dyn Connection,
    table: &TableRef,
    changes: Vec<RowChange>,
) -> Result<WriteReport, DriverError> {
    let columns = columns(connection, table).await;
    let identity = connection.row_identity(table, within(CALL)).await.expect("an identity");
    let plan = plan_save(
        connection.dialect().as_ref(),
        table,
        &columns,
        &identity,
        &ChangeSet { changes },
    )
    .expect("a save plan");
    connection.write_batch(&plan.batch, within(CALL)).await
}

pub fn update(key: &[Value], column: usize, value: Value) -> RowChange {
    RowChange::Update(RowUpdate {
        key: key.to_vec(),
        assignments: vec![(column, CellInput::Value(value))],
        read: Vec::new(),
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_table_without_a_key_is_edited_by_its_row_address() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE \"Heap\" (\"note\" VARCHAR2(20))",
            "INSERT INTO \"Heap\" VALUES ('same')",
            "INSERT INTO \"Heap\" VALUES ('same')",
        ],
    )
    .await;
    let table = owned("Heap");
    let identity = connection
        .row_identity(&table, within(CALL))
        .await
        .expect("an identity");
    assert_eq!(identity, RowIdentity::EngineRowId(EngineRowId::OracleRowid));

    let read = page(connection.as_ref(), &table).await;
    let report = save(
        connection.as_ref(),
        &table,
        vec![update(&read.keys[0], 0, Value::Text("mine".to_owned()))],
    )
    .await
    .expect("the save");
    assert_eq!(report.rows_affected, vec![Some(1)]);
    let mut notes: Vec<String> = page(connection.as_ref(), &table)
        .await
        .rows
        .iter()
        .map(|row| text(&row[0]))
        .collect();
    notes.sort();
    assert_eq!(notes, ["mine", "same"]);
}

// Oracle gives a deleted row's address to the next insert, so a stale page must not edit the stranger.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_written_since_the_page_was_read_is_not_overwritten() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE \"Reused\" (\"note\" VARCHAR2(20))",
            "INSERT INTO \"Reused\" VALUES ('old')",
        ],
    )
    .await;
    let table = owned("Reused");
    let read = page(connection.as_ref(), &table).await;
    write(connection.as_ref(), vec![statement("DELETE FROM \"Reused\"")])
        .await
        .expect("the delete");
    write(
        connection.as_ref(),
        vec![statement("INSERT INTO \"Reused\" VALUES ('stranger')")],
    )
    .await
    .expect("the insert");

    let refused = save(
        connection.as_ref(),
        &table,
        vec![update(&read.keys[0], 0, Value::Text("mine".to_owned()))],
    )
    .await;

    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(
        scalar(connection.as_ref(), "SELECT \"note\" FROM \"Reused\"").await,
        Value::Text("stranger".to_owned())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_unique_index_names_rows_only_where_no_column_is_null() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE uk_required (a NUMBER(5) NOT NULL, b VARCHAR2(5) NOT NULL, CONSTRAINT uk_r UNIQUE (a, b))",
            "CREATE TABLE uk_nullable (a NUMBER(5) CONSTRAINT uk_n UNIQUE)",
            "CREATE VIEW uk_view AS SELECT a FROM uk_required",
        ],
    )
    .await;
    let identity = async |name: &str| {
        connection
            .row_identity(&owned(name), within(CALL))
            .await
            .expect("an identity")
    };

    assert_eq!(
        identity("UK_REQUIRED").await,
        RowIdentity::UniqueKey {
            columns: vec!["A".to_owned(), "B".to_owned()]
        }
    );
    assert_eq!(
        identity("UK_NULLABLE").await,
        RowIdentity::EngineRowId(EngineRowId::OracleRowid)
    );
    assert_eq!(identity("UK_VIEW").await, RowIdentity::Unordered);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn edited_large_values_and_xml_are_saved_whole() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE docs (id NUMBER(5) PRIMARY KEY, body CLOB, bytes BLOB, doc XMLTYPE, wide NCLOB)",
            "INSERT INTO docs (id) VALUES (1)",
        ],
    )
    .await;
    let table = owned("DOCS");
    let long = "é1234567890".repeat(30_000);
    let bytes: Vec<u8> = (0..200_000_u32).map(|index| (index % 251) as u8).collect();
    let xml = parse_literal_text(
        "<b>edited</b>",
        &columns(connection.as_ref(), &table).await[3].column_type,
    )
    .expect("an XML edit");

    let key = [Value::Int(1)];
    let report = save(
        connection.as_ref(),
        &table,
        vec![RowChange::Update(RowUpdate {
            key: key.to_vec(),
            assignments: vec![
                (1, CellInput::Value(Value::Text(long.clone()))),
                (2, CellInput::Value(Value::Bytes(bytes.clone()))),
                (3, CellInput::Value(xml)),
                (4, CellInput::Value(Value::Text(long.clone()))),
            ],
            read: Vec::new(),
        })],
    )
    .await
    .expect("the save");
    assert_eq!(report.rows_affected, vec![Some(1)]);

    let read = page(connection.as_ref(), &table).await.rows.remove(0);
    assert_eq!(read[1], Value::Text(long.clone()));
    assert_eq!(read[2], Value::Bytes(bytes));
    assert_eq!(text(&read[3]).trim(), "<b>edited</b>");
    assert_eq!(read[4], Value::Text(long));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_refused_row_among_many_is_named_and_nothing_stays() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE many (id NUMBER(5) PRIMARY KEY, label VARCHAR2(50))"],
    )
    .await;
    let table = owned("MANY");
    let insert = |id: i64| RowChange::Insert {
        cells: vec![
            CellInput::Value(Value::Int(id)),
            CellInput::Value(match id % 3 {
                0 => Value::Null,
                _ => Value::Text(format!("row {id}")),
            }),
        ],
    };

    let mut changes: Vec<RowChange> = (0..500).map(insert).collect();
    changes.push(insert(7));
    changes.extend((500..700).map(insert));
    let refused = save(connection.as_ref(), &table, changes).await;
    let Err(DriverError::RolledBack {
        statement_index,
        source,
    }) = refused
    else {
        unreachable!("{refused:?}");
    };
    assert_eq!(statement_index, 500);
    assert!(
        matches!(&*source, DriverError::Server(diagnostics) if diagnostics.code == Some(ServerCode::Oracle { number: 1 })),
        "{source:?}"
    );
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM many").await),
        "0"
    );

    let report = save(connection.as_ref(), &table, (0..2_500).map(insert).collect())
        .await
        .expect("the import");
    assert_eq!(report.rows_affected.len(), 2_500);
    let read = rows(
        connection.as_ref(),
        "SELECT COUNT(*), COUNT(label), MAX(LENGTH(label)) FROM many",
    )
    .await;
    assert_eq!(read[0].iter().map(text).collect::<Vec<_>>(), ["2500", "1666", "8"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_deferred_constraint_that_refuses_the_commit_rolls_back() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE many (id NUMBER(5), label VARCHAR2(9), \
             CONSTRAINT late UNIQUE (id) DEFERRABLE INITIALLY DEFERRED)"],
    )
    .await;

    let refused = write(
        connection.as_ref(),
        vec![
            statement("INSERT INTO many VALUES (1, 'a')"),
            statement("INSERT INTO many VALUES (1, 'b')"),
        ],
    )
    .await;

    assert!(matches!(refused, Err(DriverError::RolledBack { .. })), "{refused:?}");
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM many").await),
        "0"
    );
}
