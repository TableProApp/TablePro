use tablepro_core::app_sql::{
    AppBrowse, AppCellInput, AppChangeRefusal, AppColumn, AppColumnDefinition, AppColumnKind, AppDefaultOnNull,
    AppFilter, AppFilterOp, AppFilterRule, AppIdentity, AppRowChange, AppRowEdit, AppRowRefusal, AppRowWrite,
    AppScript, AppSort, AppTableChange, AppValue, browse_sql, column_definition_sql, foreign_key_definition_sql,
    plan_identity_restart, plan_table_change, row_writes, window_statement,
};
use tablepro_core::ddl::{BuildDdlError, ForeignKeyDetails, ReferentialAction, SaveBlocker};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::filter::Combinator;
use tablepro_core::meta::{IndexInfo, IndexKey, TableRef};
use tablepro_core::{ForeignKeyInfo, app_sql};

use crate::dialect::OracleDialect;

const NEW: OracleDialect = OracleDialect::new(23);
const OLD: OracleDialect = OracleDialect::new(11);

fn orders() -> TableRef {
    TableRef::new(Some("SHOP".to_owned()), "ORDERS")
}

fn browse(offset: u64) -> AppBrowse {
    AppBrowse {
        table: orders(),
        filter: AppFilter::default(),
        sort: Vec::new(),
        columns: vec!["ID".to_owned(), "NAME".to_owned(), "ID".to_owned()],
        limit: 100,
        offset,
    }
}

fn rule(op: AppFilterOp, kind: Option<AppColumnKind>, value: &str) -> AppFilterRule {
    AppFilterRule::Column {
        column: "C".to_owned(),
        kind,
        op,
        value: value.to_owned(),
        second_value: None,
        ignores_case: false,
    }
}

fn folded(op: AppFilterOp, kind: Option<AppColumnKind>, value: &str) -> AppFilterRule {
    match rule(op, kind, value) {
        AppFilterRule::Column {
            column,
            kind,
            op,
            value,
            second_value,
            ..
        } => AppFilterRule::Column {
            column,
            kind,
            op,
            value,
            second_value,
            ignores_case: true,
        },
        raw => raw,
    }
}

fn condition(rules: Vec<AppFilterRule>) -> String {
    let browse = AppBrowse {
        filter: AppFilter {
            combinator: Combinator::And,
            rules,
        },
        ..browse(0)
    };
    let sql = browse_sql(&NEW, &browse).unwrap();
    let rest = sql.strip_prefix("SELECT * FROM \"SHOP\".\"ORDERS\"").unwrap();
    rest.strip_suffix(" OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY")
        .unwrap()
        .trim_start_matches(" WHERE ")
        .to_owned()
}

#[test]
fn a_page_reads_the_table_as_it_is_and_an_old_server_counts_the_rows() {
    let sorted = |offset| AppBrowse {
        sort: vec![AppSort {
            column: "NAME".to_owned(),
            descending: true,
        }],
        ..browse(offset)
    };

    assert_eq!(
        browse_sql(&NEW, &sorted(200)).unwrap(),
        "SELECT * FROM \"SHOP\".\"ORDERS\" ORDER BY \"NAME\" DESC OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY"
    );
    assert_eq!(
        browse_sql(&OLD, &sorted(0)).unwrap(),
        "SELECT * FROM (SELECT * FROM \"SHOP\".\"ORDERS\" ORDER BY \"NAME\" DESC) WHERE ROWNUM <= 100"
    );
    assert_eq!(
        browse_sql(&OLD, &sorted(200)).unwrap(),
        "SELECT \"ID\", \"NAME\" FROM (SELECT page.*, ROWNUM AS \"__tablepro_row\" FROM (SELECT * FROM \
         \"SHOP\".\"ORDERS\" ORDER BY \"NAME\" DESC) page WHERE ROWNUM <= 300) WHERE \"__tablepro_row\" > 200 \
         ORDER BY \"__tablepro_row\""
    );
}

#[test]
fn an_old_server_numbers_a_later_page_of_unknown_columns() {
    let unknown = AppBrowse {
        columns: Vec::new(),
        ..browse(100)
    };

    assert_eq!(
        browse_sql(&OLD, &unknown).unwrap(),
        "SELECT * FROM (SELECT page.*, ROWNUM AS \"__tablepro_row\" FROM (SELECT * FROM \"SHOP\".\"ORDERS\") page \
         WHERE ROWNUM <= 200) WHERE \"__tablepro_row\" > 100 ORDER BY \"__tablepro_row\""
    );
    assert_eq!(window_statement(&OLD, "SELECT 1 FROM t", &[], 10, 10), None);
    assert!(window_statement(&NEW, "SELECT 1 FROM t", &[], 10, 10).is_some());
}

#[test]
fn a_comment_at_the_end_takes_nothing_with_it() {
    assert_eq!(
        window_statement(&NEW, "SELECT 1 FROM t -- all", &[], 10, 0).as_deref(),
        Some("SELECT 1 FROM t -- all\n OFFSET 0 ROWS FETCH NEXT 10 ROWS ONLY")
    );
    assert_eq!(
        condition(vec![AppFilterRule::Raw("a = 1 -- one".to_owned())]),
        "(a = 1 -- one\n)"
    );
}

#[test]
fn a_value_is_written_for_the_kind_of_its_column() {
    use AppColumnKind::{Boolean, Number, Other, Text};
    for (kind, value, written) in [
        (Some(Number), "1.50", "1.50"),
        (Some(Number), "abc", "'abc'"),
        (Some(Text), "007", "'007'"),
        (Some(Text), "NULL", "'NULL'"),
        (None, "42", "42"),
        (None, "007", "'007'"),
        (None, "nan", "'nan'"),
        (None, "null", "NULL"),
        (Some(Other), "2024-01-02", "DATE '2024-01-02'"),
        (
            Some(Other),
            "2024-01-02T03:04:05.5",
            "TIMESTAMP '2024-01-02 03:04:05.500'",
        ),
        (
            Some(Other),
            "2024-01-02 03:04:05+02:00",
            "TIMESTAMP '2024-01-02 03:04:05 +02:00'",
        ),
        (Some(Other), "02-JAN-24", "'02-JAN-24'"),
        (Some(Boolean), "yes", "TRUE"),
        (Some(Text), "it's", "'it''s'"),
        (Some(Text), " ABC\t", "' ABC\t'"),
        (None, " ABC", "' ABC'"),
        (None, " 007", "' 007'"),
        (None, " 42 ", "42"),
        (Some(Number), " 42 ", "42"),
        (Some(Other), " 2024-01-02 ", "DATE '2024-01-02'"),
    ] {
        assert_eq!(
            condition(vec![rule(AppFilterOp::Equal, kind, value)]),
            format!("\"C\" = {written}"),
            "{value}"
        );
    }
}

#[test]
fn each_operator_has_its_sql() {
    let text = Some(AppColumnKind::Text);
    let number = Some(AppColumnKind::Number);
    for (rule, sql) in [
        (rule(AppFilterOp::NotEqual, number, "1"), "\"C\" <> 1"),
        (rule(AppFilterOp::GreaterOrEqual, number, "1"), "\"C\" >= 1"),
        (rule(AppFilterOp::IsEmpty, text, ""), "\"C\" IS NULL"),
        (rule(AppFilterOp::IsNotEmpty, text, ""), "\"C\" IS NOT NULL"),
        (
            rule(AppFilterOp::Contains, text, "50%"),
            "\"C\" LIKE '%50!%%' ESCAPE '!'",
        ),
        (
            rule(AppFilterOp::NotContains, text, "a"),
            "\"C\" NOT LIKE '%a%' ESCAPE '!'",
        ),
        (rule(AppFilterOp::StartsWith, text, "a"), "\"C\" LIKE 'a%' ESCAPE '!'"),
        (
            folded(AppFilterOp::EndsWith, text, "a"),
            "LOWER(\"C\") LIKE LOWER('%a') ESCAPE '!'",
        ),
        (rule(AppFilterOp::In, number, "1, 2,,3"), "\"C\" IN (1, 2, 3)"),
        (
            folded(AppFilterOp::NotIn, text, "a,b"),
            "LOWER(\"C\") NOT IN (LOWER('a'), LOWER('b'))",
        ),
        (folded(AppFilterOp::Equal, text, "a"), "LOWER(\"C\") = LOWER('a')"),
        (folded(AppFilterOp::Equal, number, "1"), "\"C\" = 1"),
        (rule(AppFilterOp::In, text, " a, b ,, c"), "\"C\" IN ('a', 'b', 'c')"),
        (rule(AppFilterOp::Less, text, " a"), "\"C\" < ' a'"),
        (rule(AppFilterOp::Between, number, "1,5"), "\"C\" BETWEEN 1 AND 5"),
        (rule(AppFilterOp::Between, text, "a, b"), "\"C\" BETWEEN 'a' AND 'b'"),
        (rule(AppFilterOp::Regex, text, "^a"), "REGEXP_LIKE(\"C\", '^a')"),
        (folded(AppFilterOp::Regex, text, "^a"), "REGEXP_LIKE(\"C\", '^a', 'i')"),
        (rule(AppFilterOp::In, number, ""), ""),
        (rule(AppFilterOp::Between, number, "1"), ""),
    ] {
        assert_eq!(condition(vec![rule.clone()]), sql, "{rule:?}");
    }
}

#[test]
fn bounds_given_apart_keep_their_spaces() {
    let between = AppFilterRule::Column {
        column: "C".to_owned(),
        kind: Some(AppColumnKind::Text),
        op: AppFilterOp::Between,
        value: " a".to_owned(),
        second_value: Some("b ".to_owned()),
        ignores_case: false,
    };

    assert_eq!(condition(vec![between]), "\"C\" BETWEEN ' a' AND 'b '");
}

fn column(name: &str, type_name: &str) -> AppColumn {
    AppColumn {
        name: name.to_owned(),
        type_name: Some(type_name.to_owned()),
        server_owned: false,
        finds_row: true,
    }
}

fn text(text: &str) -> AppValue {
    AppValue::Text(text.to_owned())
}

fn value(value: &str) -> AppCellInput {
    AppCellInput::Value(text(value))
}

fn writes(columns: &[AppColumn], key: &[&str], edits: Vec<AppRowEdit>) -> Result<Vec<AppRowWrite>, AppRowRefusal> {
    let key: Vec<String> = key.iter().map(|name| (*name).to_owned()).collect();
    let changes: Vec<AppRowChange> = (0..).zip(edits).map(|(row, edit)| AppRowChange { row, edit }).collect();
    row_writes(&NEW, &orders(), columns, &key, &changes)
}

fn inserted(type_name: &str, typed: &str) -> (String, usize) {
    let insert = AppRowEdit::Insert {
        cells: vec![value(typed)],
    };
    let write = writes(&[column("C", type_name)], &[], vec![insert]).unwrap().remove(0);
    let sql = write
        .sql
        .strip_prefix("INSERT INTO \"SHOP\".\"ORDERS\" (\"C\") VALUES (")
        .and_then(|sql| sql.strip_suffix(')'))
        .unwrap()
        .to_owned();
    (sql, write.parameters.len())
}

#[test]
fn a_written_value_never_hangs_on_the_sessions_formats() {
    for (type_name, typed, written) in [
        ("NUMBER", "123.45", "123.45"),
        ("NUMBER(10,0)", "1.5", "1.5"),
        (
            "DATE",
            "2024-01-02 03:04:05",
            "TO_DATE('2024-01-02 03:04:05', 'SYYYY-MM-DD HH24:MI:SS')",
        ),
        (
            "TIMESTAMP(6)",
            "2024-01-02 03:04:05.5",
            "TIMESTAMP '2024-01-02 03:04:05.500'",
        ),
        (
            "TIMESTAMP(6) WITH TIME ZONE",
            "2024-01-02 03:04:05+02:00",
            "TIMESTAMP '2024-01-02 03:04:05 +02:00'",
        ),
        (
            "TIMESTAMP(6) WITH LOCAL TIME ZONE",
            "2024-01-02 03:04:05",
            "TO_TIMESTAMP_TZ('2024-01-02 03:04:05', 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')",
        ),
        (
            "TIMESTAMP(6) WITH TIME ZONE",
            "2024-01-02",
            "TO_TIMESTAMP_TZ('2024-01-02', 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')",
        ),
        ("BINARY_DOUBLE", "nan", "BINARY_DOUBLE_NAN"),
        ("VARCHAR2(20)", "00123", "'00123'"),
        ("NVARCHAR2(20)", "it's", "N'it''s'"),
        ("NVARCHAR2(20)", "Lào\\", "UNISTR('L\\00E0o\\\\')"),
        ("NVARCHAR2(20)", "😀", "UNISTR('\\D83D\\DE00')"),
        ("NCLOB", "é", "TO_NCLOB(UNISTR('\\00E9'))"),
        ("DATE", "not a date", "'not a date'"),
        ("DATE", "31-12-24", "'31-12-24'"),
        ("TIMESTAMP(6)", "1-2-2024 10:00", "'1-2-2024 10:00'"),
    ] {
        assert_eq!(
            inserted(type_name, typed),
            (written.to_owned(), 0),
            "{type_name} {typed}"
        );
    }
}

#[test]
fn text_past_a_literal_is_a_parameter_and_national_text_is_not() {
    let long = "a".repeat(5_000);

    assert_eq!(inserted("CLOB", &long), ("?".to_owned(), 1));
    assert_eq!(inserted("XMLTYPE", &long).0, "XMLTYPE(?)");
    let (sql, parameters) = inserted("NCLOB", &"é".repeat(5_000));
    assert_eq!((sql.matches("TO_NCLOB(UNISTR(").count(), parameters), (7, 0));
}

#[test]
fn a_row_goes_in_with_defaults_and_expressions_and_without_what_the_server_owns() {
    let owned = AppColumn {
        server_owned: true,
        ..column("ID", "NUMBER")
    };
    let columns = [
        owned.clone(),
        column("AT", "DATE"),
        column("NOTE", "VARCHAR2(9)"),
        column("RAW", "RAW(4)"),
    ];
    let cells = vec![
        value("1"),
        AppCellInput::Expression("SYSDATE".to_owned()),
        AppCellInput::Default,
        AppCellInput::Value(AppValue::Bytes(vec![1])),
    ];

    let write = writes(&columns, &["ID"], vec![AppRowEdit::Insert { cells }])
        .unwrap()
        .remove(0);

    assert_eq!(
        write.sql,
        "INSERT INTO \"SHOP\".\"ORDERS\" (\"AT\", \"NOTE\", \"RAW\") VALUES (SYSDATE, DEFAULT, ?)"
    );
    assert_eq!((write.parameters.len(), write.expected_rows), (1, None));
    let defaults = writes(
        &[owned],
        &["ID"],
        vec![AppRowEdit::Insert {
            cells: vec![value("1")],
        }],
    )
    .unwrap();
    assert_eq!(
        defaults[0].sql,
        "INSERT INTO \"SHOP\".\"ORDERS\" (\"ID\") VALUES (DEFAULT)"
    );
}

fn update(cell: AppCellInput, original: &[AppValue]) -> AppRowEdit {
    AppRowEdit::Update {
        cells: vec![("NAME".to_owned(), cell)],
        original: Some(original.to_vec()),
    }
}

#[test]
fn a_changed_row_is_found_by_its_key_or_by_all_it_held() {
    let columns = [column("ID", "NUMBER"), column("NAME", "VARCHAR2(9)")];
    let original = [text("7"), AppValue::Null];

    let keyed = writes(&columns, &["ID"], vec![update(value("b"), &original)]).unwrap();
    let keyless = writes(&columns, &[], vec![update(AppCellInput::Default, &original)]).unwrap();

    assert_eq!(
        keyed[0].sql,
        "UPDATE \"SHOP\".\"ORDERS\" SET \"NAME\" = 'b' WHERE \"ID\" = 7"
    );
    assert_eq!(
        keyless[0].sql,
        "UPDATE \"SHOP\".\"ORDERS\" SET \"NAME\" = DEFAULT WHERE (\"ID\" = 7 AND \"NAME\" IS NULL) AND ROWNUM = 1"
    );
    assert_eq!(keyless[0].expected_rows, Some(1));
}

#[test]
fn a_null_that_may_be_an_empty_value_finds_a_row_only_where_all_alike_are_the_same() {
    let delete = AppRowEdit::Delete {
        original: Some(vec![AppValue::Bytes(vec![7]), AppValue::Null]),
    };
    let found = |type_name: Option<&str>| {
        let body = AppColumn {
            type_name: type_name.map(str::to_owned),
            ..column("BODY", "")
        };
        let write = writes(&[column("ID", "RAW(4)"), body], &[], vec![delete.clone()])
            .unwrap()
            .remove(0);
        (write.sql, write.parameters.len())
    };
    let alike = "\"ID\" = ? AND (\"BODY\" IS NULL OR LENGTH(\"BODY\") = 0)";
    let guarded = format!(
        "DELETE FROM \"SHOP\".\"ORDERS\" WHERE ({alike} AND EXISTS (SELECT 1 FROM \"SHOP\".\"ORDERS\" WHERE {alike} \
         HAVING COUNT(DISTINCT CASE WHEN LENGTH(\"BODY\") = 0 THEN 1 ELSE 0 END) = 1)) AND ROWNUM = 1"
    );

    for type_name in [Some("CLOB"), Some("NCLOB"), Some("BLOB"), None] {
        assert_eq!(found(type_name), (guarded.clone(), 2), "{type_name:?}");
    }
    for type_name in ["VARCHAR2(9)", "BFILE", "XMLTYPE"] {
        let (sql, parameters) = found(Some(type_name));
        assert!(
            sql.ends_with("WHERE (\"ID\" = ? AND \"BODY\" IS NULL) AND ROWNUM = 1"),
            "{sql}"
        );
        assert_eq!(parameters, 1);
    }
}

#[test]
fn a_change_that_could_reach_the_wrong_row_is_refused() {
    let columns = [column("ID", "NUMBER"), column("NAME", "CLOB")];
    let original = [text("7"), text("a")];
    let owned = [AppColumn {
        server_owned: true,
        ..column("NAME", "NUMBER")
    }];
    let name = || "NAME".to_owned();

    assert_eq!(
        writes(&columns, &[], vec![update(value("b"), &original)]),
        Err(AppRowRefusal::NotComparable { row: 0, column: name() })
    );
    assert_eq!(
        writes(
            &columns,
            &["ID"],
            vec![update(value("b"), &[AppValue::Null, text("a")])]
        ),
        Err(AppRowRefusal::KeyNotLoaded { row: 0 })
    );
    assert_eq!(
        writes(&columns, &[], vec![AppRowEdit::Delete { original: None }]),
        Err(AppRowRefusal::NoIdentity { row: 0 })
    );
    assert_eq!(
        writes(&owned, &["NAME"], vec![update(value("1"), &[text("1")])]),
        Err(AppRowRefusal::ServerOwned { row: 0, column: name() })
    );
}

#[test]
fn deletes_share_a_statement_and_keep_their_place() {
    let columns = [column("ID", "NUMBER"), column("NAME", "VARCHAR2(9)")];
    let delete = |id: usize| AppRowEdit::Delete {
        original: Some(vec![text(&id.to_string()), AppValue::Null]),
    };
    let mut edits: Vec<_> = (0..1_001).map(delete).collect();
    edits.push(update(value("b"), &[text("9"), AppValue::Null]));
    edits.push(delete(5_000));

    let writes = writes(&columns, &["ID"], edits).unwrap();

    let rows: Vec<_> = writes
        .iter()
        .map(|write| (write.rows.len(), write.expected_rows))
        .collect();
    assert_eq!(rows, [(1_000, Some(1_000)), (1, Some(1)), (1, Some(1)), (1, Some(1))]);
    assert!(
        writes[0]
            .sql
            .starts_with("DELETE FROM \"SHOP\".\"ORDERS\" WHERE \"ID\" = 0 OR \"ID\" = 1 OR ")
    );
    assert!(writes[2].sql.starts_with("UPDATE "));
}

fn defined(type_name: &str) -> AppColumnDefinition {
    AppColumnDefinition {
        name: "C".to_owned(),
        type_name: type_name.to_owned(),
        nullable: true,
        identity: None,
        default_sql: None,
        default_on_null: None,
        generated_sql: None,
        comment: None,
    }
}

fn planned(dialect: &OracleDialect, change: &AppTableChange) -> Result<Vec<String>, AppChangeRefusal> {
    let plan = plan_table_change(dialect, &orders(), change)?;
    Ok(plan.sql().into_iter().map(str::to_owned).collect())
}

fn changed(from: AppColumnDefinition, to: AppColumnDefinition) -> Result<Vec<String>, AppChangeRefusal> {
    planned(&NEW, &AppTableChange::ChangeColumn { from, to })
}

#[test]
fn a_changed_column_says_only_what_changed() {
    let from = AppColumnDefinition {
        nullable: false,
        default_sql: Some("1".to_owned()),
        ..defined("NUMBER(5)")
    };
    let to = AppColumnDefinition {
        name: "D".to_owned(),
        type_name: "number(5)".to_owned(),
        default_sql: None,
        comment: Some("it's".to_owned()),
        ..from.clone()
    };

    assert_eq!(
        changed(from.clone(), to).unwrap(),
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" RENAME COLUMN \"C\" TO \"D\"",
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"D\" DEFAULT NULL)",
            "COMMENT ON COLUMN \"SHOP\".\"ORDERS\".\"D\" IS 'it''s'",
        ]
    );
    assert_eq!(
        changed(
            from.clone(),
            AppColumnDefinition {
                type_name: "NUMBER(9)".to_owned(),
                nullable: true,
                ..from.clone()
            }
        )
        .unwrap(),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"C\" NUMBER(9) NULL)"]
    );
    assert_eq!(changed(from.clone(), from).unwrap(), Vec::<String>::new());
}

#[test]
fn what_an_existing_column_cannot_become_is_refused() {
    let numbered = |identity| AppColumnDefinition {
        identity: Some(identity),
        ..defined("NUMBER")
    };
    let computed = AppColumnDefinition {
        generated_sql: Some("1+1".to_owned()),
        ..defined("NUMBER")
    };
    let refused = |result| {
        matches!(
            result,
            Err(AppChangeRefusal::Build(
                BuildDdlError::Refused { .. } | BuildDdlError::Unsupported(_)
            ))
        )
    };

    assert!(refused(changed(defined("NUMBER"), numbered(AppIdentity::Always))));
    assert!(refused(changed(
        numbered(AppIdentity::ByDefault),
        numbered(AppIdentity::Always)
    )));
    assert!(refused(changed(defined("NUMBER"), computed)));
    let added = AppTableChange::AddColumn(numbered(AppIdentity::Always));
    assert!(refused(planned(&OLD, &added)));
    assert_eq!(
        planned(&NEW, &added).unwrap(),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" ADD (\"C\" NUMBER GENERATED ALWAYS AS IDENTITY)"]
    );
    let typed = AppColumnDefinition {
        default_sql: Some("1) DROP (".to_owned()),
        ..defined("NUMBER")
    };
    assert_eq!(
        planned(&NEW, &AppTableChange::AddColumn(typed)),
        Err(AppChangeRefusal::Blocked(SaveBlocker::UnparsedDefault("C".to_owned())))
    );
}

#[test]
fn a_default_takes_the_place_of_null_only_where_the_app_says_so() {
    let plain = AppColumnDefinition {
        default_sql: Some("1".to_owned()),
        ..defined("NUMBER")
    };
    let on_null = |on_null| AppColumnDefinition {
        nullable: false,
        default_on_null: Some(on_null),
        ..plain.clone()
    };
    let modify = |action: &str| format!("ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"C\" {action})");

    assert_eq!(
        planned(&NEW, &AppTableChange::AddColumn(on_null(AppDefaultOnNull::Insert))).unwrap(),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" ADD (\"C\" NUMBER DEFAULT ON NULL 1 NOT NULL)"]
    );
    assert_eq!(
        changed(plain.clone(), on_null(AppDefaultOnNull::InsertAndUpdate)).unwrap(),
        [modify("DEFAULT ON NULL FOR INSERT AND UPDATE 1 NOT NULL")]
    );
    let taken = changed(on_null(AppDefaultOnNull::Insert), plain.clone()).unwrap();
    assert_eq!(taken[0], modify("DEFAULT 1"));
    assert!(taken[1].contains("(\"C\" NULL)"), "{taken:?}");
    let declared = AppColumnDefinition {
        nullable: false,
        ..plain.clone()
    };
    let kept = changed(on_null(AppDefaultOnNull::Insert), declared).unwrap();
    assert!(kept[1].contains("(\"C\" NOT NULL)"), "{kept:?}");
}

#[test]
fn an_identity_goes_on_from_the_highest_number_and_a_plain_column_has_nothing_to_restart() {
    let numbered = AppColumnDefinition {
        identity: Some(AppIdentity::Always),
        ..defined("NUMBER")
    };
    let restarted = |columns: &[AppColumnDefinition]| {
        let plan = plan_identity_restart(&NEW, &orders(), columns).unwrap();
        plan.sql().into_iter().map(str::to_owned).collect::<Vec<_>>()
    };

    assert_eq!(
        restarted(&[defined("NUMBER"), numbered]),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"C\" GENERATED ALWAYS AS IDENTITY (START WITH LIMIT VALUE))"]
    );
    assert_eq!(restarted(&[defined("NUMBER")]), Vec::<String>::new());
}

fn index() -> IndexInfo {
    IndexInfo {
        schema: None,
        name: "BY_C".to_owned(),
        keys: vec![IndexKey::Column {
            name: "C".to_owned(),
            descending: false,
        }],
        unique: true,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    }
}

fn key(name: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: vec!["C".to_owned()],
        ref_schema: None,
        ref_table: "PEOPLE".to_owned(),
        ref_columns: vec!["ID".to_owned()],
        on_delete: Some(ReferentialAction::Cascade),
        on_update: None,
        details: ForeignKeyDetails::NONE,
    }
}

#[test]
fn a_new_table_has_its_key_its_indexes_and_its_comments_each_in_order() {
    let id = AppColumnDefinition {
        name: "ID".to_owned(),
        identity: Some(AppIdentity::ByDefault),
        ..defined("NUMBER")
    };
    let c = AppColumnDefinition {
        comment: Some("a person".to_owned()),
        default_sql: Some("0".to_owned()),
        ..defined("NUMBER")
    };
    let create = AppTableChange::Create {
        columns: vec![id, c],
        key: vec!["C".to_owned(), "ID".to_owned()],
        indexes: vec![index()],
        foreign_keys: vec![key("")],
    };

    assert_eq!(
        planned(&NEW, &create).unwrap(),
        [
            "CREATE TABLE \"SHOP\".\"ORDERS\" (\n  \"ID\" NUMBER GENERATED BY DEFAULT ON NULL AS IDENTITY,\n  \"C\" \
             NUMBER DEFAULT 0 NOT NULL,\n  PRIMARY KEY (\"C\", \"ID\"),\n  FOREIGN KEY (\"C\") REFERENCES \
             \"SHOP\".\"PEOPLE\" (\"ID\") ON DELETE CASCADE\n)",
            "CREATE UNIQUE INDEX \"SHOP\".\"BY_C\" ON \"SHOP\".\"ORDERS\" (\"C\")",
            "COMMENT ON COLUMN \"SHOP\".\"ORDERS\".\"C\" IS 'a person'",
        ]
    );
}

#[test]
fn each_edit_of_a_table_is_one_statement() {
    let alter = "ALTER TABLE \"SHOP\".\"ORDERS\"";
    for (change, sql) in [
        (
            AppTableChange::DropColumn("C".to_owned()),
            format!("{alter} DROP (\"C\")"),
        ),
        (
            AppTableChange::AddIndex(index()),
            "CREATE UNIQUE INDEX \"SHOP\".\"BY_C\" ON \"SHOP\".\"ORDERS\" (\"C\")".to_owned(),
        ),
        (
            AppTableChange::AddIndex(IndexInfo {
                constraint: Some("UNIQUE (\"C\")".to_owned()),
                ..index()
            }),
            format!("{alter} ADD CONSTRAINT \"BY_C\" UNIQUE (\"C\")"),
        ),
        (
            AppTableChange::DropIndex {
                name: "BY_C".to_owned(),
                schema: None,
                is_constraint: false,
            },
            "DROP INDEX \"SHOP\".\"BY_C\"".to_owned(),
        ),
        (
            AppTableChange::DropIndex {
                name: "BY_C".to_owned(),
                schema: Some("OTHER".to_owned()),
                is_constraint: false,
            },
            "DROP INDEX \"OTHER\".\"BY_C\"".to_owned(),
        ),
        (
            AppTableChange::DropIndex {
                name: "BY_C".to_owned(),
                schema: None,
                is_constraint: true,
            },
            format!("{alter} DROP CONSTRAINT \"BY_C\""),
        ),
        (
            AppTableChange::DropForeignKey("FK".to_owned()),
            format!("{alter} DROP CONSTRAINT \"FK\""),
        ),
        (
            AppTableChange::AddForeignKey(key("FK")),
            format!(
                "{alter} ADD CONSTRAINT \"FK\" FOREIGN KEY (\"C\") REFERENCES \"SHOP\".\"PEOPLE\" (\"ID\") ON DELETE CASCADE"
            ),
        ),
        (
            AppTableChange::Rename("OLD".to_owned()),
            format!("{alter} RENAME TO \"OLD\""),
        ),
        (
            AppTableChange::Drop {
                cascade: false,
                if_exists: false,
            },
            "DROP TABLE \"SHOP\".\"ORDERS\"".to_owned(),
        ),
        (
            AppTableChange::Truncate { cascade: false },
            "TRUNCATE TABLE \"SHOP\".\"ORDERS\"".to_owned(),
        ),
    ] {
        assert_eq!(planned(&NEW, &change).unwrap(), [sql], "{change:?}");
    }
}

#[test]
fn a_definition_is_copied_without_its_table() {
    let column = AppColumnDefinition {
        nullable: false,
        ..defined("VARCHAR2(9 CHAR)")
    };

    assert_eq!(
        column_definition_sql(&NEW, &column).unwrap(),
        "\"C\" VARCHAR2(9 CHAR) NOT NULL"
    );
    assert_eq!(
        foreign_key_definition_sql(&NEW, &key("FK")).unwrap(),
        "CONSTRAINT \"FK\" FOREIGN KEY (\"C\") REFERENCES \"PEOPLE\" (\"ID\") ON DELETE CASCADE"
    );
    let quoted = app_sql::AppParameter::untyped(text("it's")).literal(&NEW).unwrap();
    assert_eq!(quoted, "'it''s'");
}

#[test]
fn a_script_names_the_table_it_is_for() {
    let trigger = NEW.app_script(&AppScript::NewTrigger(orders())).unwrap();

    assert!(trigger.contains("BEFORE INSERT ON \"SHOP\".\"ORDERS\""), "{trigger}");
}
