use tablepro_core::app_sql::{
    AppCellInput, AppColumn, AppParameter, AppRowChange, AppRowEdit, AppRowRefusal, AppRowWrite, AppValue,
    fill_placeholders, row_writes,
};
use tablepro_core::column::ResultColumn;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::edit::{CellInput, EditContext, parse_edit_text};
use tablepro_core::export::value_text;
use tablepro_core::{Connection, EditorSession, ResultEvent, RunEnd, RunOptions, TableRef, Value};
use tokio_util::sync::CancellationToken;

use crate::support::{Events, columns, connect, owned, run_ok, scalar, session, setup, start, text};
use crate::write_batch::{page, save, update};

struct Cell {
    declared: &'static str,
    since: u32,
    stored: &'static [(&'static str, &'static str)],
    // What is typed over each of them, and what the cell shows then.
    typed: &'static str,
    becomes: &'static str,
    // What the grid of the Linux and Windows apps says to the same text, where that differs.
    grid: Option<&'static str>,
}

const fn cell(
    declared: &'static str,
    stored: &'static [(&'static str, &'static str)],
    typed: &'static str,
    becomes: &'static str,
) -> Cell {
    Cell {
        declared,
        since: 11,
        stored,
        typed,
        becomes,
        grid: None,
    }
}

const NULL: &str = "NULL";

const CELLS: &[Cell] = &[
    cell(
        "NUMBER",
        &[
            ("NULL", NULL),
            ("0", "0"),
            ("-1.5", "-1.5"),
            ("12345678901234567890.123456789", "12345678901234567890.123456789"),
            ("1e40", "10000000000000000000000000000000000000000"),
        ],
        "42",
        "42",
    ),
    Cell {
        grid: Some("ScaleExceeded { scale: 2 }"),
        ..cell("NUMBER(10,2)", &[("123.4", "123.40")], "99.999", "100.00")
    },
    cell("INTEGER", &[("-2147483648", "-2147483648")], "7", "7"),
    cell("SMALLINT", &[("32767", "32767")], "2", "2"),
    cell("FLOAT", &[("1.5", "1.5")], "2.25", "2.25"),
    cell("DECIMAL(10,3)", &[("1.25", "1.250")], "-3.125", "-3.125"),
    cell("REAL", &[("2.5", "2.5")], "0.125", "0.125"),
    cell("DOUBLE PRECISION", &[("0.1", "0.1")], "8", "8"),
    cell(
        "BINARY_FLOAT",
        &[("1.5", "1.5"), ("BINARY_FLOAT_INFINITY", "Infinity")],
        "-0.5",
        "-0.5",
    ),
    cell(
        "BINARY_DOUBLE",
        &[
            ("0.1", "0.1"),
            ("BINARY_DOUBLE_NAN", "NaN"),
            ("-2.5e-7d", "-0.00000025"),
        ],
        "Infinity",
        "Infinity",
    ),
    cell(
        "VARCHAR2(100 CHAR)",
        &[
            ("''", NULL),
            ("'ünïcode 日本 🎉'", "ünïcode 日本 🎉"),
            ("'two' || CHR(10) || 'lines'", "two\nlines"),
            ("'back\\slash ''quote'' \"double\"'", "back\\slash 'quote' \"double\""),
            ("'true'", "true"),
            ("'=1+1'", "=1+1"),
        ],
        "007, \"quoted\"",
        "007, \"quoted\"",
    ),
    cell("NVARCHAR2(50)", &[("N'ñandú 日本'", "ñandú 日本")], "ø", "ø"),
    cell("CHAR(5)", &[("'ab'", "ab   ")], "xyz", "xyz  "),
    cell("NCHAR(3)", &[("N'é'", "é  ")], "ü", "ü  "),
    cell(
        "CLOB",
        &[("NULL", NULL), ("'clob text'", "clob text"), ("EMPTY_CLOB()", NULL)],
        "more",
        "more",
    ),
    cell("NCLOB", &[("N'nclob ✓'", "nclob ✓")], "ø", "ø"),
    cell("LONG", &[("'long text'", "long text")], "l", "l"),
    cell(
        "DATE",
        &[
            ("NULL", NULL),
            ("TO_DATE('-0044-03-15', 'SYYYY-MM-DD')", "0044-03-15 00:00:00 BC"),
            (
                "TO_DATE('2026-10-20 15:22:20', 'YYYY-MM-DD HH24:MI:SS')",
                "2026-10-20 15:22:20",
            ),
            ("DATE '0001-01-01'", "0001-01-01 00:00:00"),
        ],
        "2000-02-29 12:00:00",
        "2000-02-29 12:00:00",
    ),
    cell(
        "TIMESTAMP",
        &[("TIMESTAMP '2026-10-06 15:22:20.05'", "2026-10-06 15:22:20.050000")],
        "1999-12-31 23:59:59",
        "1999-12-31 23:59:59.000000",
    ),
    cell(
        "TIMESTAMP WITH TIME ZONE",
        &[
            (
                "TIMESTAMP '2026-10-06 15:22:20.000001 -05:30'",
                "2026-10-06 15:22:20.000001-05:30",
            ),
            (
                "TIMESTAMP '2026-01-01 00:00:00 Europe/Paris'",
                "2026-01-01 00:00:00 Europe/Paris",
            ),
        ],
        "2000-01-01 00:00:00+00:00",
        "2000-01-01 00:00:00.000000+00:00",
    ),
    Cell {
        grid: Some("OffsetRequired"),
        ..cell(
            "TIMESTAMP WITH LOCAL TIME ZONE",
            &[(
                "TIMESTAMP '2026-10-06 15:22:20 +00:00'",
                "2026-10-06 22:22:20.000000+07:00",
            )],
            "2000-01-01 00:00:00",
            "2000-01-01 00:00:00.000000+07:00",
        )
    },
    cell(
        "INTERVAL DAY(3) TO SECOND(6)",
        &[
            ("NULL", NULL),
            ("INTERVAL '1 02:03:04.5' DAY TO SECOND", "1 02:03:04.5"),
            ("INTERVAL '-0 02:03:04' DAY TO SECOND", "-0 02:03:04"),
            ("INTERVAL '0' DAY", "0 00:00:00"),
        ],
        "-120 03:04:05.25",
        "-120 03:04:05.25",
    ),
    // Digits past the microseconds an interval of ours keeps.
    cell(
        "INTERVAL DAY(3) TO SECOND(9)",
        &[("TO_DSINTERVAL('-3 04:05:06.789000001')", "-3 04:05:06.789000001")],
        "1 00:00:00.000000001",
        "1 00:00:00.000000001",
    ),
    cell(
        "INTERVAL YEAR(4) TO MONTH",
        &[
            ("INTERVAL '2-3' YEAR TO MONTH", "2-03"),
            ("INTERVAL '-0-11' YEAR TO MONTH", "-0-11"),
            ("INTERVAL '0' YEAR", "0-00"),
        ],
        "-1200-01",
        "-1200-01",
    ),
    cell(
        "RAW(16)",
        &[("NULL", NULL), ("HEXTORAW('00FF7F80')", "0x00ff7f80")],
        "0xdeadbeef",
        "0xdeadbeef",
    ),
    cell("LONG RAW", &[("HEXTORAW('CAFE')", "0xcafe")], "0xbabe", "0xbabe"),
    cell(
        "BLOB",
        &[
            ("NULL", NULL),
            ("HEXTORAW('48656C6C6F')", "0x48656c6c6f"),
            ("EMPTY_BLOB()", NULL),
        ],
        "0xff",
        "0xff",
    ),
    cell(
        "BFILE",
        &[
            ("NULL", NULL),
            ("BFILENAME('TP_DIR', 'file.txt')", "BFILENAME('TP_DIR', 'file.txt')"),
        ],
        "BFILENAME('TP_DIR', 'it''s.txt')",
        "BFILENAME('TP_DIR', 'it''s.txt')",
    ),
    cell(
        "XMLTYPE",
        &[("XMLTYPE('<a>1</a>')", "<a>1</a>")],
        "<b>2</b>",
        "<b>2</b>",
    ),
    cell(
        "ROWID",
        &[("'AAAR3sAAEAAAACXAAA'", "AAAR3sAAEAAAACXAAA")],
        "AAAR3sAAEAAAACXAAB",
        "AAAR3sAAEAAAACXAAB",
    ),
    cell(
        "UROWID",
        &[("'AAAR3sAAEAAAACXAAA'", "AAAR3sAAEAAAACXAAA")],
        "AAAR3sAAEAAAACXAAC",
        "AAAR3sAAEAAAACXAAC",
    ),
    Cell {
        since: 23,
        ..cell(
            "BOOLEAN",
            &[("NULL", NULL), ("TRUE", "true"), ("FALSE", "false")],
            "false",
            "false",
        )
    },
    Cell {
        since: 21,
        ..cell(
            "JSON",
            &[("'{\"b\":1,\"a\":[2,3]}'", "{\"a\":[2,3],\"b\":1}")],
            "{\"k\":\"v\"}",
            "{\"k\":\"v\"}",
        )
    },
    Cell {
        since: 23,
        grid: Some("NotEditable(Composite)"),
        ..cell(
            "VECTOR(3, FLOAT32)",
            &[("'[1.5, 2, 3]'", "[1.5,2,3]")],
            "[4, 5, 6]",
            "[4,5,6]",
        )
    },
];

struct Read {
    columns: Vec<AppColumn>,
    rows: Vec<Vec<AppValue>>,
}

fn shown(value: &AppValue) -> String {
    match value {
        AppValue::Null => NULL.to_owned(),
        AppValue::Text(text) => text.clone(),
        AppValue::Bytes(bytes) => format!("0x{}", tablepro_core::hex::encode_lower(bytes)),
    }
}

fn typed(text: &str) -> AppValue {
    match text.strip_prefix("0x").and_then(tablepro_core::hex::decode) {
        Some(bytes) => AppValue::Bytes(bytes),
        None => AppValue::Text(text.to_owned()),
    }
}

// As the macOS and iOS apps hold it: a type's name, and each value as NULL, text or bytes.
async fn read(session: &dyn EditorSession, sql: &str) -> Read {
    let events = run_ok(session, sql).await;
    let types = events
        .all()
        .into_iter()
        .rev()
        .find_map(|event| match event {
            ResultEvent::ResultSetStarted { columns } | ResultEvent::ColumnsResolved { columns, .. } => Some(columns),
            _ => None,
        })
        .expect("a result set");
    let value = |(value, column): (&Value, &ResultColumn)| match value {
        Value::Null => AppValue::Null,
        Value::Bytes(bytes) => AppValue::Bytes(bytes.clone()),
        other => AppValue::Text(value_text(other, &column.column_type).unwrap_or_else(|| format!("{other:?}"))),
    };
    Read {
        rows: events
            .rows()
            .iter()
            .map(|row| row.iter().zip(types.iter()).map(value).collect())
            .collect(),
        columns: types
            .iter()
            .map(|column| AppColumn {
                name: column.name.to_owned(),
                type_name: Some(column.column_type.name.clone()),
                server_owned: false,
                finds_row: true,
            })
            .collect(),
    }
}

// Finds the row by all it held, and by its key where that can't, since the type has no `=`.
async fn type_over(
    connection: &dyn Connection,
    session: &dyn EditorSession,
    table: &TableRef,
    read: &Read,
    row: usize,
    typed: AppValue,
) -> Result<(), String> {
    let change = AppRowChange {
        row: 0,
        edit: AppRowEdit::Update {
            cells: vec![("V".to_owned(), AppCellInput::Value(typed))],
            original: Some(read.rows[row].clone()),
        },
    };
    let dialect = connection.dialect();
    let changes = [change];
    let writes = |key: &[String]| row_writes(dialect.as_ref(), table, &read.columns, key, &changes);
    let by_key = || writes(&["ID".to_owned()]);
    let writes = match writes(&[]) {
        Err(AppRowRefusal::NotComparable { .. }) => by_key(),
        writes => writes,
    }
    .map_err(|refusal| format!("{refusal:?}"))?;
    carry_out(dialect.as_ref(), session, writes).await
}

async fn carry_out(
    dialect: &dyn SqlDialect,
    session: &dyn EditorSession,
    writes: Vec<AppRowWrite>,
) -> Result<(), String> {
    for write in writes {
        let parameters: Vec<AppParameter> = write.parameters.into_iter().map(AppParameter::untyped).collect();
        let statement = fill_placeholders(dialect, &write.sql, &parameters).map_err(|e| format!("{e:?}"))?;
        let events = Events::default();
        let summary = session
            .control()
            .expect("a session that takes parameters")
            .run_statement(
                statement,
                RunOptions::new(CancellationToken::new()),
                Box::new(events.clone()),
            )
            .await
            .map_err(|error| format!("{}: {error:?}", write.sql))?;
        let affected = events.all().into_iter().find_map(|event| match event {
            ResultEvent::CommandCompleted { rows_affected } => rows_affected,
            _ => None,
        });
        if summary.end != RunEnd::Completed || affected != write.expected_rows {
            return Err(format!("{}: {affected:?} rows, {:?}", write.sql, summary.end));
        }
    }
    Ok(())
}

// As the Linux and Windows apps save it.
async fn type_in_the_grid(connection: &dyn Connection, table: &TableRef, text: &str) -> Result<(), String> {
    let column = columns(connection, table).await.remove(1);
    let value = match typed(text) {
        AppValue::Bytes(bytes) => Value::Bytes(bytes),
        _ => {
            match parse_edit_text(text, &column, EditContext::UpdateRow, None).map_err(|error| format!("{error:?}"))? {
                CellInput::Value(value) => value,
                other => return Err(format!("{other:?}")),
            }
        }
    };
    let first = page(connection, table).await.keys.remove(0);
    save(connection, table, vec![update(&first, 1, value)])
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_cell_of_every_type_shows_its_value_and_takes_an_edit() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let session = session(connection).await;
    let session = session.as_ref();
    run_ok(session, "ALTER SESSION SET TIME_ZONE = '+07:00'").await;
    let mut wrong = Vec::new();

    // 21c indents a stored document even when it is asked not to.
    let indents_xml = fixture.version().major() == 21;
    let cells = CELLS.iter().filter(|cell| cell.since <= fixture.version().major());
    for (index, cell) in cells.enumerate() {
        let name = format!("CELL_{index}");
        let table = owned(&name);
        let mut statements = vec![format!(
            "CREATE TABLE {name} (id NUMBER(5) PRIMARY KEY, v {})",
            cell.declared
        )];
        for (id, (sql, _)) in cell.stored.iter().enumerate() {
            statements.push(format!("INSERT INTO {name} VALUES ({id}, {sql})"));
        }
        setup(connection, &statements.iter().map(String::as_str).collect::<Vec<_>>()).await;
        let select = format!("SELECT * FROM {name} ORDER BY id");
        let ends = if indents_xml && cell.declared == "XMLTYPE" {
            "\n"
        } else {
            ""
        };
        let mut check = |what: &str, found: &str, expected: &str| {
            if found != expected {
                wrong.push(format!("{} {what}: {found}, not {expected}", cell.declared));
            }
        };

        let first = read(session, &select).await;
        if ["CLOB", "NCLOB", "BLOB", "LONG", "LONG RAW"].contains(&cell.declared) {
            let named = first.columns[1].type_name.as_deref().unwrap_or_default();
            check("by name", named, cell.declared);
        }
        for (row, (sql, expected)) in cell.stored.iter().enumerate() {
            check(sql, &shown(&first.rows[row][1]), &format!("{expected}{ends}"));
            if let Err(error) = type_over(connection, session, &table, &first, row, typed(cell.typed)).await {
                check(sql, &error, "an edit");
            }
        }
        let becomes = format!("{}{ends}", cell.becomes);
        for row in &read(session, &select).await.rows {
            check("after the edit", &shown(&row[1]), &becomes);
        }

        setup(connection, &[&format!("UPDATE {name} SET v = NULL")]).await;
        let saved = match type_in_the_grid(connection, &table, cell.typed).await {
            Ok(()) => shown(&read(session, &select).await.rows[0][1]),
            Err(refusal) => refusal,
        };
        check("in the grid", &saved, cell.grid.unwrap_or(&becomes));
    }

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_without_a_key_is_not_written_where_an_empty_lob_and_a_null_look_alike() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let session = session(connection).await;
    let session = session.as_ref();
    let table = owned("ALIKE");
    // RAW is a parameter, so each place of the condition needs its own.
    setup(
        connection,
        &[
            "CREATE TABLE alike (n NUMBER, r RAW(4), c CLOB, nc NCLOB, b BLOB)",
            "INSERT INTO alike VALUES (7, HEXTORAW('CAFE'), NULL, NULL, NULL)",
            "INSERT INTO alike VALUES (7, HEXTORAW('CAFE'), NULL, NULL, EMPTY_BLOB())",
            "INSERT INTO alike VALUES (8, HEXTORAW('CAFE'), EMPTY_CLOB(), EMPTY_CLOB(), NULL)",
            "INSERT INTO alike VALUES (8, HEXTORAW('CAFE'), EMPTY_CLOB(), EMPTY_CLOB(), NULL)",
            "INSERT INTO alike VALUES (9, HEXTORAW('CAFE'), NULL, NULL, NULL)",
        ],
    )
    .await;
    let mut found = read(session, "SELECT * FROM alike ORDER BY n").await;
    let left = async || {
        text(
            &scalar(
                connection,
                "SELECT LISTAGG(n, ' ') WITHIN GROUP (ORDER BY n) FROM alike",
            )
            .await,
        )
    };

    for named in [true, false] {
        if !named {
            for column in &mut found.columns {
                column.type_name = None;
            }
        }
        let delete = |row: usize| {
            let edit = AppRowEdit::Delete {
                original: Some(found.rows[row].clone()),
            };
            row_writes(
                dialect.as_ref(),
                &table,
                &found.columns,
                &[],
                &[AppRowChange { row: 0, edit }],
            )
            .expect("a write")
        };
        for row in [0, 1] {
            let refused = carry_out(dialect.as_ref(), session, delete(row)).await;
            assert!(refused.is_err(), "{named} {row}");
        }
        assert_eq!(left().await, if named { "7 7 8 8 9" } else { "7 7 8" });
        let sure = if named { vec![2, 4] } else { vec![3] };
        for row in sure {
            assert_eq!(
                carry_out(dialect.as_ref(), session, delete(row)).await,
                Ok(()),
                "{named} {row}"
            );
        }
    }
    assert_eq!(left().await, "7 7");
}
