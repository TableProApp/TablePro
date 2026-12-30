//! Values written through bound parameters and read back through a
//! browse page come back exactly as they went in.

use chrono::{DateTime, FixedOffset, NaiveDate};
use tablepro_core::browse::{PageRequest, build_page, split_page};
use tablepro_core::column::ColumnInfo;
use tablepro_core::edit::{
    CellInput, EditContext, EditParseError, EditText, ReadOnlyReason, edit_text_with, parse_edit_text_with,
};
use tablepro_core::export::render_inserts;
use tablepro_core::filter::FilterSet;
use tablepro_core::meta::{PagePosition, RowIdentity, TableRef};
use tablepro_core::save::{ChangeSet, RowChange, RowUpdate, plan_save};
use tablepro_core::value::{
    BitString, JsonText, OffsetTimestamp, OtherValue, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset,
};
use tablepro_core::{Connection, RowLimit, Value};

use crate::support::{CALL, connect, run_ok, scalar, session, setup, start, text, within};

const MATRIX: &str = "CREATE TABLE matrix (
    id int PRIMARY KEY,
    i2 int2, i4 int4, i8 int8, f4 float4, f8 float8,
    num numeric(20, 5), num_any numeric, b bool,
    txt text, vc varchar(10), ch char(5), bytes bytea, u uuid,
    js json, jb jsonb,
    d date, ts timestamp(6), tstz timestamptz, tm time, ttz timetz, iv interval,
    bt bit(4), vb varbit(8), ip inet, mac macaddr
)";

fn other(type_name: &str, text: &str) -> Value {
    Value::Other(Box::new(OtherValue {
        type_name: type_name.to_owned(),
        text: text.to_owned(),
    }))
}

fn matrix_row() -> Vec<Value> {
    let stamp = NaiveDate::from_ymd_opt(2024, 2, 29)
        .and_then(|date| date.and_hms_micro_opt(13, 45, 30, 123_456))
        .expect("a timestamp");
    let instant = DateTime::parse_from_rfc3339("2024-06-15T06:00:00.5+00:00").expect("an instant");
    vec![
        Value::Int(1),
        Value::Int(-32_768),
        Value::Int(2_147_483_647),
        Value::Int(i64::MIN),
        Value::Float32(1.5),
        Value::Float64(-2.25e100),
        Value::Decimal("12345.67890".parse().expect("a decimal")),
        Value::Decimal(SqlDecimal::nan()),
        Value::Bool(true),
        Value::Text("naïve ✓ ' \\ text".to_owned()),
        Value::Text("short".to_owned()),
        Value::Text("ab   ".to_owned()),
        Value::Bytes(vec![0, 255, 1]),
        Value::Uuid(uuid::Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef)),
        Value::Json(JsonText::parse(r#"{"b": 1, "a": [2]}"#.to_owned()).expect("json")),
        Value::Json(JsonText::parse(r#"{"a": 1}"#.to_owned()).expect("json")),
        Value::Date(Temporal::Infinity),
        Value::Timestamp(Temporal::Finite(stamp)),
        Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(instant))),
        Value::Time("24:00:00".parse::<SqlTime>().expect("a time")),
        Value::TimeTz(TimeWithOffset {
            time: "12:34:56".parse().expect("a time"),
            offset: FixedOffset::east_opt(7 * 3600).expect("an offset"),
        }),
        Value::Interval(SqlInterval {
            months: 14,
            days: -3,
            microseconds: 4_500_000,
        }),
        Value::Bits(BitString::from_u64(0b1010, 4)),
        Value::Bits(BitString::from_u64(0b101, 3)),
        other("inet", "10.0.0.1/8"),
        other("macaddr", "08:00:2b:01:02:03"),
    ]
}

async fn page(connection: &dyn Connection, table: &TableRef) -> Vec<Vec<Value>> {
    let columns = connection
        .fetch_columns(table, within(CALL))
        .await
        .expect("the columns");
    let identity = connection
        .row_identity(table, within(CALL))
        .await
        .expect("the identity");
    let dialect = connection.dialect();
    let filter = FilterSet::default();
    let spec = build_page(
        dialect.as_ref(),
        &PageRequest {
            table,
            columns: &columns,
            filter: &filter,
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
    split_page(result, &spec).expect("a page").rows
}

async fn save(connection: &dyn Connection, table: &TableRef, changes: &ChangeSet) {
    let columns = connection
        .fetch_columns(table, within(CALL))
        .await
        .expect("the columns");
    let identity = connection
        .row_identity(table, within(CALL))
        .await
        .expect("the identity");
    let dialect = connection.dialect();
    let plan = plan_save(dialect.as_ref(), table, &columns, &identity, changes).expect("a save plan");
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("the save");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn f006_round_trip_matrix() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &[MATRIX]).await;
    let table = TableRef::new(Some("public".to_owned()), "matrix");
    let written = matrix_row();
    let changes = ChangeSet {
        changes: vec![RowChange::Insert {
            cells: written.iter().cloned().map(CellInput::Value).collect(),
        }],
    };

    save(connection.as_ref(), &table, &changes).await;
    let read = page(connection.as_ref(), &table).await;

    assert_eq!(read.len(), 1);
    let names = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    for ((column, sent), got) in names.iter().zip(&written).zip(&read[0]) {
        assert_eq!(got, sent, "{} did not round-trip", column.name);
    }
}

/// SQL export and Copy As INSERT write an array through the dialect's
/// literal, which PostgreSQL has to read back as the same array.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_exported_array_inserts_back_as_it_was() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let shape = "(id int PRIMARY KEY, i int[], t text[], m int[][], b bytea[], e int[])";
    setup(
        connection.as_ref(),
        &[
            &format!("CREATE TABLE arrays {shape}"),
            &format!("CREATE TABLE copied {shape}"),
            r#"INSERT INTO arrays VALUES (1, '{1,2,NULL}', ARRAY['a,b', 'NULL', NULL, 'say "hi"', 'back\slash', 'it''s', ''],
               '{{1,2},{3,4}}', ARRAY['\xab00'::bytea], '{}')"#,
        ],
    )
    .await;
    let select = |table: &str| format!("SELECT id, i, t, m, b, e FROM {table}");
    let read = connection
        .query_bound(
            &crate::support::statement(&select("arrays")),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("the read");

    let insert = tablepro_core::export::render_sql_insert(
        connection.dialect().as_ref(),
        &tablepro_core::TableRef::unqualified("copied"),
        &read.columns,
        &[],
        &[],
        &read.rows,
    );
    crate::support::apply(
        connection.as_ref(),
        tablepro_core::WriteKind::RowChanges,
        &[insert.trim_end().trim_end_matches(';')],
    )
    .await
    .expect("the exported INSERT runs");

    assert_eq!(
        crate::support::rows(connection.as_ref(), &select("copied")).await,
        read.rows
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_empty_page_still_has_its_columns() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &[MATRIX]).await;
    let table = TableRef::new(Some("public".to_owned()), "matrix");

    let read = page(connection.as_ref(), &table).await;

    assert!(read.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn set_null_saves_typed_null() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id int PRIMARY KEY, u uuid, d date, n numeric, b bit(3))",
            "INSERT INTO t VALUES (1, gen_random_uuid(), now(), 1.5, B'101')",
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "t");
    let changes = ChangeSet {
        changes: vec![RowChange::Update(RowUpdate {
            key: vec![Value::Int(1)],
            assignments: (1..=4).map(|column| (column, CellInput::Value(Value::Null))).collect(),
            read: Vec::new(),
        })],
    };

    save(connection.as_ref(), &table, &changes).await;
    let read = page(connection.as_ref(), &table).await;

    assert_eq!(read[0][1..], [Value::Null, Value::Null, Value::Null, Value::Null]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn char10_key_update_affects_one_row() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE c (code char(10) PRIMARY KEY, v text)",
            "INSERT INTO c VALUES ('ab', 'x'), ('abc', 'y')",
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "c");
    let identity = connection
        .row_identity(&table, within(CALL))
        .await
        .expect("the identity");
    let changes = ChangeSet {
        changes: vec![RowChange::Update(RowUpdate {
            key: vec![Value::Text("ab".to_owned())],
            assignments: vec![(1, CellInput::Value(Value::Text("changed".to_owned())))],
            read: Vec::new(),
        })],
    };

    save(connection.as_ref(), &table, &changes).await;

    assert_eq!(
        identity,
        RowIdentity::UniqueKey {
            columns: vec!["code".to_owned()]
        }
    );
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT v FROM c WHERE code = 'ab'").await),
        "changed"
    );
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT v FROM c WHERE code = 'abc'").await),
        "y"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn every_cell_expression_is_evaluated_by_the_server() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE stamps (id int PRIMARY KEY, seen timestamp, seen_tz timestamptz, day date, clock time, \
             clock_tz timetz, defaulted timestamp DEFAULT '2000-01-01')",
            "INSERT INTO stamps (id) VALUES (1)",
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "stamps");

    let checked = tablepro_test_support::check_cell_expressions(connection.as_ref(), &table, || within(CALL))
        .await
        .expect("every expression saves");

    assert_eq!(checked, 14);
}

/// Duplicate Rows inserts the values the grid read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_copied_row_keeps_its_arrays() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TYPE mood AS ENUM ('calm', 'very cross')",
            "CREATE TABLE lists (id int GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, t text[], n int[], \
             b bytea[], m mood[], x box[], j jsonb[], s timestamptz[], z int[], v int2vector)",
            r#"INSERT INTO lists (t, n, b, m, x, j, s, z, v) VALUES
             (ARRAY['a,b', 'say "hi"', 'back\slash', 'NULL', NULL, '', ' ', '{}'], '{{1,NULL},{3,4}}',
              ARRAY['\x0aff'::bytea], '{calm,"very cross"}', '{(1,1),(0,0);(3,3),(2,2)}',
              ARRAY['{"a": [1, "x"]}'::jsonb], '{2024-06-15 08:30:00.123456+02}', '[2:3]={7,NULL}', '1 2'),
             ('{}', NULL, '{}', '{NULL}', '{}', '{}', '{infinity}', '{}', '')"#,
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "lists");
    let originals = page(connection.as_ref(), &table).await;
    let copies = originals
        .iter()
        .map(|row| RowChange::Insert {
            cells: std::iter::once(CellInput::Default)
                .chain(row.iter().skip(1).cloned().map(CellInput::Value))
                .collect(),
        })
        .collect();

    save(connection.as_ref(), &table, &ChangeSet { changes: copies }).await;

    let differing = scalar(
        connection.as_ref(),
        "SELECT count(*) FROM lists AS old JOIN lists AS copy ON copy.id = old.id + 2 \
         WHERE to_jsonb(old) - 'id' IS DISTINCT FROM to_jsonb(copy) - 'id' \
         OR old.z::text IS DISTINCT FROM copy.z::text OR old.t::text IS DISTINCT FROM copy.t::text",
    )
    .await;
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM lists").await,
        Value::Int(4)
    );
    assert_eq!(differing, Value::Int(0));
}

/// A dump writes literals and a save binds: both must keep the byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_one_byte_char_keeps_its_byte() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE bytes (id int GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, c \"char\")",
            "INSERT INTO bytes (c) VALUES (''), ('r'), ((-23)::\"char\"), ((-128)::\"char\"), (NULL)",
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "bytes");
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    let read = page(connection.as_ref(), &table).await;
    let copies: Vec<Vec<CellInput>> = read
        .iter()
        .map(|row| vec![CellInput::Default, CellInput::Value(row[1].clone())])
        .collect();

    let changes = ChangeSet {
        changes: copies
            .iter()
            .map(|cells| RowChange::Insert { cells: cells.clone() })
            .collect(),
    };
    save(connection.as_ref(), &table, &changes).await;
    let sql = render_inserts(connection.dialect().as_ref(), &table, &columns, &copies).expect("the copy");
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), &sql).await;

    let stored = scalar(
        connection.as_ref(),
        "SELECT string_agg(coalesce(c::int::text, 'null'), ' ' ORDER BY id) FROM bytes",
    )
    .await;
    assert_eq!(text(&stored), ["0 114 -23 -128 null"; 3].join(" "));
}

async fn array_table(connection: &dyn Connection) -> (TableRef, Vec<ColumnInfo>) {
    setup(
        connection,
        &[
            "CREATE TYPE mood AS ENUM ('sad', 'very happy')",
            "CREATE DOMAIN short AS varchar(3)",
            "CREATE DOMAIN shorts AS varchar(3)[]",
            "CREATE TABLE edited (id int PRIMARY KEY, t text[], i int[], v varchar(3)[], n numeric(5,2)[], m mood[], \
             b bytea[], j jsonb[], x box[], d short[], s shorts, g int[][])",
            r#"INSERT INTO edited VALUES (1, ARRAY['a,b', 'NULL', NULL, ''], '[2:3]={1,2}', '{abc}', '{1.20}', '{sad}',
               ARRAY['\xab00'::bytea], ARRAY['{"a": 1}'::jsonb], '{(1,1),(0,0)}', '{abc}', '{abc}', '{{1,2},{3,4}}')"#,
        ],
    )
    .await;
    let table = TableRef::new(Some("public".to_owned()), "edited");
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    (table, columns)
}

fn named(columns: &[ColumnInfo], name: &str) -> usize {
    columns.iter().position(|column| column.name == name).expect("a column")
}

fn array_update(index: usize, value: CellInput) -> ChangeSet {
    ChangeSet {
        changes: vec![RowChange::Update(RowUpdate {
            key: vec![Value::Int(1)],
            assignments: vec![(index, value)],
            read: Vec::new(),
        })],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_edited_array_is_stored_as_it_was_typed() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (table, columns) = array_table(connection.as_ref()).await;
    let dialect = connection.dialect();
    let read = page(connection.as_ref(), &table).await.swap_remove(0);
    let edits = [
        (
            "t",
            r#"{"a,b","NULL",NULL,""}"#,
            r#"{"say \"hi\"","back\\slash","{x}"," a ",NULL,"null"}"#,
        ),
        ("i", "[2:3]={1,2}", "[-1:0]={5,NULL}"),
        ("v", "{abc}", "{abd,NULL}"),
        ("n", "{1.20}", "{1.25,NaN}"),
        ("m", "{sad}", r#"{"very happy",NULL}"#),
        ("b", r#"{"\\xab00"}"#, r#"{"\\x00ff"}"#),
        ("j", r#"{"{\"a\": 1}"}"#, r#"{"{\"b\": [1, 2]}"}"#),
        ("d", "{abc}", "{ab}"),
        ("s", "{abc}", "{}"),
        ("g", "{{1,2},{3,4}}", "{{5,6}}"),
    ];

    for (name, opens, typed) in edits {
        let index = named(&columns, name);
        let column = &columns[index];
        assert_eq!(
            edit_text_with(&read[index], &column.column_type, Some(dialect.as_ref())),
            EditText::Editable(opens.to_owned()),
            "{name}"
        );
        let value = parse_edit_text_with(
            typed,
            column,
            EditContext::UpdateRow,
            Some(&read[index]),
            Some(dialect.as_ref()),
        )
        .expect("an array");

        save(connection.as_ref(), &table, &array_update(index, value)).await;

        let stored = scalar(connection.as_ref(), &format!("SELECT {name}::text FROM edited")).await;
        assert_eq!(text(&stored), typed, "{name}");
    }

    let boxes = named(&columns, "x");
    assert_eq!(
        edit_text_with(&read[boxes], &columns[boxes].column_type, Some(dialect.as_ref())),
        EditText::ReadOnly(ReadOnlyReason::Composite)
    );
}

/// A cast to the domain `shorts` would cut the text to three characters.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_array_element_that_does_not_fit_is_refused_and_never_cut() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (table, columns) = array_table(connection.as_ref()).await;
    let dialect = connection.dialect();
    let identity = connection
        .row_identity(&table, within(CALL))
        .await
        .expect("the identity");
    let typed = |name: &str, text: &str| {
        let column = &columns[named(&columns, name)];
        parse_edit_text_with(text, column, EditContext::UpdateRow, None, Some(dialect.as_ref()))
    };

    for name in ["v", "d", "s"] {
        let changes = array_update(named(&columns, name), typed(name, "{abcd}").expect("an array"));
        let plan = plan_save(dialect.as_ref(), &table, &columns, &identity, &changes).expect("a save plan");
        assert!(
            connection.write_batch(&plan.batch, within(CALL)).await.is_err(),
            "{name} took the text"
        );
    }

    assert_eq!(typed("n", "{1.239}"), Err(EditParseError::ScaleExceeded { scale: 2 }));
}
