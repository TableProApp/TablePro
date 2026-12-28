use tablepro_ffi::{
    DroppableObjectTag, EngineBrowse, EngineCell, EngineCellEdit, EngineColumn, EngineColumnDefinition,
    EngineColumnKind, EngineFilterOp, EngineFilterRule, EngineIdentity, EngineIndex, EngineParameter, EnginePlan,
    EngineRowChange, EngineRowRefusal, EngineScript, EngineSession, EngineSort, EngineTableChange, EngineValue,
    ForeignKeyInput, IndexKeyInput, ObjectScopeArg, ReferentialActionTag, TableName,
};

use crate::support::{OWNER, cell, connect, info, run, run_each, run_with, start, text, untyped};

const SETUP: &str = "\
CREATE TABLE things (id NUMBER(9) PRIMARY KEY, name VARCHAR2(40), national NVARCHAR2(400), made DATE,
  seen TIMESTAMP(6) WITH TIME ZONE, share_of BINARY_DOUBLE, body CLOB, blob_data BLOB, code CHAR(6));
INSERT INTO things (id, name, made) SELECT LEVEL, 'Name ' || LEVEL, DATE '2024-01-01' + LEVEL
  FROM dual CONNECT BY LEVEL <= 30;
UPDATE things SET name = '50% off' WHERE id = 30;
CREATE TABLE alike (a NUMBER, b VARCHAR2(9));
INSERT INTO alike SELECT 1, NULL FROM dual CONNECT BY LEVEL <= 3;
CREATE VIEW sums AS SELECT MOD(id, 3) AS id, COUNT(*) AS n FROM things GROUP BY MOD(id, 3);
COMMIT";

fn things() -> TableName {
    TableName {
        schema: Some(OWNER.to_owned()),
        name: "THINGS".to_owned(),
    }
}

fn browse(rules: Vec<EngineFilterRule>) -> EngineBrowse {
    EngineBrowse {
        table: things(),
        rules,
        any_rule: false,
        sort: vec![EngineSort {
            column: "ID".to_owned(),
            descending: false,
        }],
        columns: vec!["ID".to_owned(), "NAME".to_owned()],
        limit: 10,
        offset: 0,
    }
}

fn rule(column: &str, kind: EngineColumnKind, op: EngineFilterOp, value: &str) -> EngineFilterRule {
    EngineFilterRule::Column {
        column: column.to_owned(),
        kind: Some(kind),
        op,
        value: value.to_owned(),
        second_value: None,
        ignores_case: false,
    }
}

async fn ids(session: &EngineSession, browse: EngineBrowse) -> Vec<String> {
    let sql = session.browse_sql(browse).unwrap();
    let read = run(session, &sql).await;
    read.completed();
    read.rows(0).into_iter().map(|mut row| row.remove(0).unwrap()).collect()
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_sql_an_app_asks_for_runs() {
    let fixture = start().await;
    let session = connect(&fixture).await;
    run_each(&session, SETUP).await;
    let major = fixture.version().major();

    pages_follow_each_other(&session, major).await;
    filters_find_their_rows(&session).await;
    changed_rows_are_written(&session).await;
    rows_alike_change_one_at_a_time(&session).await;
    a_key_of_no_known_type_finds_its_own_row(&session).await;
    a_table_is_made_and_changed(&session, major).await;
    scripts_run_once_they_are_filled_in(&session).await;
    a_copied_row_goes_in_under_any_settings(&session).await;
}

async fn pages_follow_each_other(session: &EngineSession, major: u32) {
    let at = |offset, columns: Vec<String>| EngineBrowse {
        offset,
        columns,
        ..browse(Vec::new())
    };
    let named = || vec!["ID".to_owned(), "NAME".to_owned()];

    assert_eq!(ids(session, at(0, named())).await[..2], ["1", "2"]);
    assert_eq!(
        ids(session, at(10, named())).await,
        (11..=20).map(|id| id.to_string()).collect::<Vec<_>>()
    );
    assert_eq!(
        ids(session, at(20, Vec::new())).await,
        (21..=30).map(|id| id.to_string()).collect::<Vec<_>>()
    );

    // Its rows have no address.
    let sums = EngineBrowse {
        table: TableName {
            schema: Some(OWNER.to_owned()),
            name: "SUMS".to_owned(),
        },
        limit: 1,
        ..at(1, Vec::new())
    };
    let read = run(session, &session.browse_sql(sums).unwrap()).await;
    read.completed();
    assert_eq!(read.rows(0), [[Some("1".to_owned()), Some("10".to_owned())]]);

    let own = "SELECT id, name FROM things ORDER BY id -- mine".to_owned();
    let page = session.window_statement(own.clone(), named(), 5, 5).unwrap();
    let read = run(session, &page).await;
    read.completed();
    assert_eq!(read.rows(0)[0], [Some("6".to_owned()), Some("Name 6".to_owned())]);
    assert_eq!(session.window_statement(own, Vec::new(), 5, 5).is_none(), major < 12);
}

async fn filters_find_their_rows(session: &EngineSession) {
    use EngineColumnKind::{Number, Other, Text};
    for (rule, expected) in [
        (rule("ID", Number, EngineFilterOp::In, "3, 4"), vec!["3", "4"]),
        (rule("ID", Number, EngineFilterOp::Between, "5,6"), vec!["5", "6"]),
        (rule("NAME", Text, EngineFilterOp::Contains, "0%"), vec!["30"]),
        (rule("NAME", Text, EngineFilterOp::Equal, "Name 7"), vec!["7"]),
        (rule("NAME", Text, EngineFilterOp::Equal, " Name 7"), vec![]),
        (rule("NAME", Text, EngineFilterOp::Regex, "^Name [89]$"), vec!["8", "9"]),
        (rule("MADE", Other, EngineFilterOp::Equal, "2024-01-03"), vec!["2"]),
        (
            rule("MADE", Other, EngineFilterOp::Less, "2024-01-02T12:00:00"),
            vec!["1"],
        ),
        (rule("BODY", Text, EngineFilterOp::IsNotEmpty, ""), vec![]),
        (
            EngineFilterRule::Raw {
                sql: "id = 1 OR id = 2 -- two".to_owned(),
            },
            vec!["1", "2"],
        ),
    ] {
        assert_eq!(ids(session, browse(vec![rule.clone()])).await, expected, "{rule:?}");
    }
    let folded = EngineFilterRule::Column {
        column: "NAME".to_owned(),
        kind: Some(Text),
        op: EngineFilterOp::StartsWith,
        value: "NAME 2".to_owned(),
        second_value: None,
        ignores_case: true,
    };
    assert_eq!(ids(session, browse(vec![folded])).await.len(), 10);

    for sql in ["id = 1\n\u{c}/\nDROP TABLE things", "id = 1); DROP TABLE things --"] {
        let ending = browse(vec![EngineFilterRule::Raw { sql: sql.to_owned() }]);
        assert_eq!(
            info(session.browse_sql(ending).unwrap_err()).codes,
            ["app_sql.condition_ends_statement"],
            "{sql:?}"
        );
    }
}

fn columns() -> Vec<EngineColumn> {
    [
        ("ID", "NUMBER(9,0)"),
        ("NAME", "VARCHAR2(40)"),
        ("NATIONAL", "NVARCHAR2(400)"),
        ("MADE", "DATE"),
        ("SEEN", "TIMESTAMP(6) WITH TIME ZONE"),
        ("SHARE_OF", "BINARY_DOUBLE"),
        ("BODY", "CLOB"),
        ("BLOB_DATA", "BLOB"),
        ("CODE", "CHAR(6)"),
    ]
    .map(|(name, type_name)| EngineColumn {
        name: name.to_owned(),
        type_name: Some(type_name.to_owned()),
        server_owned: false,
        finds_row: true,
    })
    .to_vec()
}

fn typed(value: &str) -> EngineCell {
    EngineCell::Value { value: text(value) }
}

async fn save(
    session: &EngineSession,
    table: TableName,
    columns: Vec<EngineColumn>,
    key: &[&str],
    changes: Vec<EngineRowChange>,
) {
    let key = key.iter().map(|name| (*name).to_owned()).collect();
    for write in session.row_writes(table, columns, key, changes).unwrap() {
        let parameters: Vec<EngineParameter> = write.parameters.into_iter().map(untyped).collect();
        let saved = run_with(session, &write.sql, parameters).await;
        saved.completed();
        if write.expected_rows.is_some() {
            assert_eq!(saved.affected(), [write.expected_rows], "{}", write.sql);
        }
    }
}

async fn changed_rows_are_written(session: &EngineSession) {
    let national = format!("Lào 😀 \\ it's\n{}", "é".repeat(300));
    let body = "long 'é' ".repeat(2_000);
    let inserted = EngineRowChange::Insert {
        row: 0,
        cells: vec![
            typed("100"),
            typed("00123"),
            typed(&national),
            typed("2024-02-03 04:05:06"),
            typed("2024-02-03 04:05:06.7+02:00"),
            typed("1e300"),
            typed(&body),
            EngineCell::Value {
                value: EngineValue::Bytes { bytes: vec![0, 255] },
            },
            typed("ab"),
        ],
    };
    let mut held = vec![EngineValue::Null; columns().len()];
    held[0] = text("100");
    let updated = EngineRowChange::Update {
        row: 0,
        cells: vec![
            EngineCellEdit {
                column: "NAME".to_owned(),
                cell: EngineCell::Expression {
                    sql: "UPPER('later')".to_owned(),
                },
            },
            EngineCellEdit {
                column: "SHARE_OF".to_owned(),
                cell: EngineCell::Default,
            },
        ],
        original: Some(held),
    };
    save(session, things(), columns(), &["ID"], vec![inserted, updated]).await;

    let read = run(
        session,
        "SELECT name, national, TO_CHAR(made, 'YYYY-MM-DD HH24:MI:SS'), TO_CHAR(SYS_EXTRACT_UTC(seen), \
         'HH24:MI:SS.FF1'), share_of, body, RAWTOHEX(DBMS_LOB.SUBSTR(blob_data, 9, 1)) FROM things WHERE id = 100",
    )
    .await;
    read.completed();
    let row: Vec<Option<String>> = read.rows(0).remove(0);
    let expected = [
        Some("LATER".to_owned()),
        Some(national),
        Some("2024-02-03 04:05:06".to_owned()),
        Some("02:05:06.7".to_owned()),
        None,
        Some(body),
        Some("00FF".to_owned()),
    ];
    assert_eq!(row, expected);

    let deleted = (0..30)
        .map(|row| {
            let mut original = vec![EngineValue::Null; columns().len()];
            original[0] = text(&(row + 1).to_string());
            EngineRowChange::Delete {
                row,
                original: Some(original),
            }
        })
        .collect();
    save(session, things(), columns(), &["ID"], deleted).await;
    assert_eq!(cell(session, "SELECT COUNT(*) FROM things").await.as_deref(), Some("1"));

    let refused = session.row_writes(
        things(),
        columns(),
        Vec::new(),
        vec![EngineRowChange::Delete {
            row: 4,
            original: Some(vec![text("1"); columns().len()]),
        }],
    );
    assert_eq!(
        refused,
        Err(EngineRowRefusal::NotComparable {
            row: 4,
            column: "BODY".to_owned()
        })
    );
}

async fn rows_alike_change_one_at_a_time(session: &EngineSession) {
    let table = TableName {
        schema: None,
        name: "ALIKE".to_owned(),
    };
    let columns = [("A", "NUMBER"), ("B", "VARCHAR2(9)")]
        .map(|(name, type_name)| EngineColumn {
            name: name.to_owned(),
            type_name: Some(type_name.to_owned()),
            server_owned: false,
            finds_row: true,
        })
        .to_vec();
    let original = Some(vec![text("1"), EngineValue::Null]);
    let changes = vec![
        EngineRowChange::Update {
            row: 0,
            cells: vec![EngineCellEdit {
                column: "B".to_owned(),
                cell: typed("x"),
            }],
            original: original.clone(),
        },
        EngineRowChange::Delete { row: 1, original },
    ];

    save(session, table, columns, &[], changes).await;

    let left = cell(session, "SELECT COUNT(*) || ' ' || COUNT(b) FROM alike").await;
    assert_eq!(left.as_deref(), Some("2 1"));
}

async fn a_key_of_no_known_type_finds_its_own_row(session: &EngineSession) {
    let setup = "CREATE TABLE coded (code VARCHAR2(9) PRIMARY KEY, note VARCHAR2(9));\n\
                 INSERT INTO coded VALUES ('1', NULL);\nINSERT INTO coded VALUES ('01', NULL)";
    run_each(session, setup).await;
    let table = TableName {
        schema: None,
        name: "CODED".to_owned(),
    };
    let columns = ["CODE", "NOTE"]
        .map(|name| EngineColumn {
            name: name.to_owned(),
            type_name: None,
            server_owned: false,
            finds_row: true,
        })
        .to_vec();
    let update = EngineRowChange::Update {
        row: 0,
        cells: vec![EngineCellEdit {
            column: "NOTE".to_owned(),
            cell: typed("1.50"),
        }],
        original: Some(vec![text("1"), EngineValue::Null]),
    };

    save(session, table, columns, &["CODE"], vec![update]).await;

    let changed = "SELECT LISTAGG(code || '=' || note, ',') WITHIN GROUP (ORDER BY code) FROM coded";
    assert_eq!(cell(session, changed).await.as_deref(), Some("01=,1=1.50"));
}

fn statements(plan: EnginePlan) -> Vec<String> {
    assert_eq!(plan.refusal, None);
    plan.statements
}

fn column(name: &str, type_name: &str) -> EngineColumnDefinition {
    EngineColumnDefinition {
        name: name.to_owned(),
        type_name: type_name.to_owned(),
        nullable: true,
        identity: None,
        default_sql: None,
        default_on_null: None,
        generated_sql: None,
        comment: None,
    }
}

fn table_changes(numbered: Option<EngineColumnDefinition>) -> Vec<EngineTableChange> {
    let mut columns = vec![
        column("ID", "NUMBER(9)"),
        EngineColumnDefinition {
            comment: Some("it's a note".to_owned()),
            default_sql: Some("'none'".to_owned()),
            ..column("Note", "VARCHAR2(20 CHAR)")
        },
        column("THING", "NUMBER(9)"),
    ];
    columns.extend(numbered);
    let index = |name: &str, column: &str, descending: bool| EngineIndex {
        name: name.to_owned(),
        schema: None,
        keys: vec![IndexKeyInput::Column {
            name: column.to_owned(),
            descending,
        }],
        unique: false,
        primary: false,
        predicate: None,
        is_constraint: false,
    };
    let key = |name: &str| ForeignKeyInput {
        name: name.to_owned(),
        columns: vec!["THING".to_owned()],
        ref_schema: Some(OWNER.to_owned()),
        ref_table: "THINGS".to_owned(),
        ref_columns: vec!["ID".to_owned()],
        on_delete: Some(ReferentialActionTag::Cascade),
        on_update: None,
    };
    let note = columns[1].clone();
    vec![
        EngineTableChange::Create {
            columns,
            key: vec!["ID".to_owned()],
            // A column under a descending index cannot be renamed: ORA-00900.
            indexes: vec![index("By note", "Note", false)],
            foreign_keys: vec![key("")],
        },
        EngineTableChange::AddColumn {
            column: EngineColumnDefinition {
                generated_sql: Some("\"ID\" * 2".to_owned()),
                ..column("TWICE", "NUMBER")
            },
        },
        EngineTableChange::ChangeColumn {
            from: note.clone(),
            to: EngineColumnDefinition {
                name: "Remark".to_owned(),
                type_name: "VARCHAR2(90 CHAR)".to_owned(),
                nullable: false,
                default_sql: None,
                comment: None,
                ..note
            },
        },
        EngineTableChange::AddIndex {
            index: index("BY_THING", "THING", true),
        },
        EngineTableChange::DropIndex {
            name: "By note".to_owned(),
            schema: None,
            is_constraint: false,
        },
        EngineTableChange::AddForeignKey { key: key("TO_THING") },
        EngineTableChange::DropForeignKey {
            name: "TO_THING".to_owned(),
        },
        EngineTableChange::DropColumn {
            name: "TWICE".to_owned(),
        },
        EngineTableChange::Truncate { cascade: false },
    ]
}

async fn a_table_is_made_and_changed(session: &EngineSession, major: u32) {
    let made = TableName {
        schema: Some(OWNER.to_owned()),
        name: "Made".to_owned(),
    };
    let numbered = EngineColumnDefinition {
        identity: Some(EngineIdentity::ByDefault),
        ..column("N", "NUMBER")
    };
    let refusal = session
        .plan_table_change(
            made.clone(),
            EngineTableChange::AddColumn {
                column: numbered.clone(),
            },
        )
        .refusal;
    assert_eq!(refusal.is_some(), major < 12);

    for change in table_changes((major >= 12).then_some(numbered)) {
        // Two keys on the same columns are ORA-02275.
        if matches!(change, EngineTableChange::AddForeignKey { .. }) {
            let unnamed =
                "SELECT constraint_name FROM user_constraints WHERE table_name = 'Made' AND constraint_type = 'R'";
            let name = cell(session, unnamed).await.unwrap();
            let drop = session.plan_table_change(made.clone(), EngineTableChange::DropForeignKey { name });
            run(session, &statements(drop)[0]).await.completed();
        }
        for sql in statements(session.plan_table_change(made.clone(), change)) {
            run(session, &sql).await.completed();
        }
    }
    let columns = session.columns(made.clone(), None).await.unwrap();
    let remark = columns.iter().find(|column| column.name == "Remark").unwrap();
    assert!(!remark.nullable && remark.comment.is_none(), "{remark:?}");
    assert!(remark.type_name.contains("90"), "{remark:?}");
    assert!(columns.iter().all(|column| column.name != "TWICE"));

    let rename = EngineTableChange::Rename {
        name: "KEPT".to_owned(),
    };
    run(session, &statements(session.plan_table_change(made.clone(), rename))[0])
        .await
        .completed();
    let kept = TableName {
        name: "KEPT".to_owned(),
        ..made
    };
    let drop = EngineTableChange::Drop {
        cascade: true,
        if_exists: true,
    };
    run(session, &statements(session.plan_table_change(kept, drop))[0])
        .await
        .completed();
}

async fn scripts_run_once_they_are_filled_in(session: &EngineSession) {
    let view = TableName {
        schema: Some(OWNER.to_owned()),
        name: "THINGS_VIEW".to_owned(),
    };
    let replace = session
        .script(EngineScript::ReplaceView { view: view.clone() })
        .unwrap();
    run(session, &replace.replace("table_name", "things")).await.completed();
    let trigger = session.script(EngineScript::NewTrigger { table: things() }).unwrap();
    let created = run(session, &trigger).await;
    created.completed();
    assert!(created.notices().is_empty(), "{:?}", created.notices());

    let tables = session
        .script(EngineScript::TablesOf {
            schema: OWNER.to_owned(),
        })
        .unwrap();
    let listed = run(session, &tables).await;
    listed.completed();
    assert!(listed.rows(0).iter().any(|row| row[1].as_deref() == Some("THINGS")));

    let drop = session.plan_object_drop(DroppableObjectTag::View, view, false);
    run(session, &statements(drop)[0]).await.completed();
    let objects = session.objects(ObjectScopeArg::DefaultSchema, None).await.unwrap();
    assert!(objects.iter().all(|object| object.name != "THINGS_VIEW"));

    assert_eq!(session.literal(untyped(text("it's"))).unwrap(), "'it''s'");
    assert_eq!(session.quoted("a\"b".to_owned()), "\"a\"\"b\"");
}

const COPIED: &str = "\
CREATE TABLE copied (id NUMBER, made DATE, ancient DATE, seen TIMESTAMP(6), exact TIMESTAMP(9),
  zoned TIMESTAMP(6) WITH TIME ZONE, here TIMESTAMP(6) WITH LOCAL TIME ZONE, price NUMBER(10,2), share_of BINARY_DOUBLE,
  national NVARCHAR2(40), notes VARCHAR2(80), took INTERVAL DAY(2) TO SECOND(6));
INSERT INTO copied VALUES (1, DATE '2020-01-31' + 1/24, DATE '-0044-03-15', TIMESTAMP '2020-01-31 01:02:03.456789',
  TIMESTAMP '2020-01-31 01:02:03.123456789', TIMESTAMP '2020-01-31 01:02:03.5 +07:00',
  TIMESTAMP '2020-01-31 01:02:03 +00:00', 12.5, 0.1, UNISTR('\\65E5\\672C'), 'it''s' || CHR(10) || 'two',
  INTERVAL '3 04:05:06.7' DAY TO SECOND);
COMMIT";

// What the Mac copies: the text of each cell and the type its result names.
async fn a_copied_row_goes_in_under_any_settings(session: &EngineSession) {
    run_each(session, COPIED).await;
    let read = run(session, "SELECT * FROM copied").await;
    read.completed();
    let types: Vec<String> = read
        .run
        .result_set(0)
        .unwrap()
        .columns()
        .into_iter()
        .map(|column| column.type_name)
        .collect();
    let row: Vec<String> = read.rows(0).remove(0).into_iter().map(Option::unwrap).collect();
    let literals: Vec<String> = row
        .iter()
        .zip(&types)
        .map(|(value, type_name)| typed_literal(session, value, type_name))
        .collect();
    let as_text = run(session, &format!("INSERT INTO copied (made) VALUES ('{}')", row[1])).await;
    assert_eq!(
        as_text
            .failure()
            .server
            .as_ref()
            .and_then(|server| server.code.as_deref()),
        Some("ORA-01861")
    );
    // The Mac classifies a DATE by this name, for its time of day.
    assert_eq!(typed_literal(session, &row[1], "TIMESTAMP(0)"), literals[1]);

    for setting in ["NLS_TERRITORY = 'GERMANY'", "NLS_DATE_FORMAT = 'YYYY'"] {
        run(session, &format!("ALTER SESSION SET {setting}")).await.completed();
        run(session, &format!("INSERT INTO copied VALUES ({})", literals.join(", ")))
            .await
            .completed();
        let stored = run(session, "SELECT * FROM copied").await;
        for stored in stored.rows(0) {
            let stored: Vec<String> = stored.into_iter().map(Option::unwrap).collect();
            assert_eq!(stored, row, "{literals:?}");
        }
        let found = format!(
            "SELECT COUNT(*) FROM copied WHERE made = {} AND zoned = {}",
            literals[1], literals[5]
        );
        assert_ne!(cell(session, &found).await.as_deref(), Some("0"), "{found}");
    }

    for (type_name, value) in [
        ("DATE", "2024-05-06"),
        ("TIMESTAMP(6)", "2024-05-06 07:08:09"),
        ("TIMESTAMP(6) WITH TIME ZONE", "2024-05-06 07:08:09"),
        ("TIMESTAMP(6) WITH TIME ZONE", "2024-05-06"),
        ("TIMESTAMP(6) WITH LOCAL TIME ZONE", "2024-05-06 07:08:09"),
    ] {
        let literal = typed_literal(session, value, type_name);
        run(session, &format!("SELECT CAST({literal} AS {type_name}) FROM dual"))
            .await
            .completed();
    }
}

fn typed_literal(session: &EngineSession, value: &str, type_name: &str) -> String {
    session
        .literal(EngineParameter {
            type_name: Some(type_name.to_owned()),
            ..untyped(text(value))
        })
        .unwrap()
}
