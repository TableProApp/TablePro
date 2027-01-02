use tablepro_core::ForeignKeyInfo;
use tablepro_core::column::{ColumnDefault, ColumnInfo, SqlExpression};
use tablepro_core::ddl::{
    self as catalog, CollationName, ColumnAttributes, ColumnVisibility, DdlDialect, DraftColumn, DraftType,
    ForeignKeyDeferral, ForeignKeyDetails, ForeignKeyEnforcement, GeneratedColumn, GeneratedStorage, IdentitySeed,
    InboundForeignKey, PrimaryKeyConstraint, SchemaDraft, TruncateTableOptions, UnmodeledAttribute, diff_table,
};
use tablepro_core::meta::IndexKey;
use tablepro_core::value::Value;

use super::*;
use crate::catalog::column_type;

const DEFAULT_ON_NULL: &str = "DEFAULT ON NULL";

fn dialect() -> OracleDialect {
    OracleDialect::new(19)
}

pub(super) fn table(name: &str) -> TableRef {
    TableRef::new(Some("SHOP".to_owned()), name)
}

fn column(name: &str, declared: &str) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type: column_type(declared),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        },
        ColumnAttributes::default(),
    )
}

pub(super) fn numbered(name: &str, identity: IdentityStyle) -> ColumnDefinition {
    let mut column = column(name, "NUMBER(10)");
    column.info.nullable = false;
    column.info.is_auto_increment = true;
    column.attributes.identity = identity;
    column
}

fn computed(name: &str, expression: &str) -> ColumnDefinition {
    let mut column = column(name, "NUMBER");
    column.info.is_generated = true;
    column.attributes.generated = Some(GeneratedColumn {
        expression: SqlExpression::from_catalog_text(expression),
        storage: GeneratedStorage::Virtual,
    });
    column
}

pub(super) fn orders() -> TableDefinition {
    let mut id = column("ID", "NUMBER(10)");
    id.info.primary_key = true;
    id.info.nullable = false;
    let mut status = column("STATUS", "VARCHAR2(10 CHAR)");
    status.info.default = ColumnDefault::Literal(Value::Text("new".to_owned()));
    TableDefinition {
        table: table("ORDERS"),
        columns: vec![id, status, column("NOTE", "VARCHAR2(20 CHAR)")],
        primary_key: Some(PrimaryKeyConstraint {
            name: Some("ORDERS_PK".to_owned()),
            columns: vec!["ID".to_owned()],
        }),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

fn index(name: &str, keys: Vec<IndexKey>, unique: bool) -> IndexInfo {
    IndexInfo {
        schema: None,
        name: name.to_owned(),
        keys,
        unique,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    }
}

fn key(name: &str) -> IndexKey {
    IndexKey::Column {
        name: name.to_owned(),
        descending: false,
    }
}

fn unique_status() -> IndexInfo {
    IndexInfo {
        constraint: Some("UNIQUE (\"STATUS\")".to_owned()),
        ..index("ORDERS_UQ", vec![key("STATUS")], true)
    }
}

fn customer_key(details: ForeignKeyDetails) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: "ORDERS_FK".to_owned(),
        columns: vec!["NOTE".to_owned()],
        ref_schema: None,
        ref_table: "CUSTOMERS".to_owned(),
        ref_columns: vec!["ID".to_owned()],
        on_delete: Some(ReferentialAction::SetNull),
        on_update: None,
        details,
    }
}

fn typed(name: &str, declaration: &str) -> DraftColumn {
    DraftColumn::new(name, DraftType::Typed(declaration.to_owned()))
}

fn alter(original: &TableDefinition, edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
    let mut draft = TableDraft::from_definition(original);
    edit(&mut draft);
    dialect().plan_alter_table(original, &diff_table(original, &draft))
}

pub(super) fn sql(plan: Result<DdlPlan, BuildDdlError>) -> Vec<String> {
    plan.unwrap().sql().into_iter().map(str::to_owned).collect()
}

fn refusal(plan: Result<DdlPlan, BuildDdlError>) -> RefusalReason {
    match plan.unwrap_err() {
        BuildDdlError::Refused { reason, .. } => reason,
        error => panic!("{error}"),
    }
}

#[test]
fn a_new_table_is_one_statement_and_its_indexes_and_comments_follow() {
    let mut draft = TableDraft::new(table("NOTES"));
    let mut id = typed("ID", "NUMBER(19)");
    id.primary_key = true;
    id.nullable = false;
    id.auto_increment = true;
    let mut body = typed("BODY", "VARCHAR2(255 CHAR)");
    body.nullable = false;
    body.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
    body.comment = Some("what's said".to_owned());
    let mut made = typed("MADE", "DATE");
    made.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("SYSDATE"));
    draft.columns = vec![id, body, made];
    let lowered = IndexKey::Expression {
        sql: "LOWER(\"BODY\")".to_owned(),
        descending: true,
    };
    draft.indexes = vec![index("NOTES_BODY", vec![lowered, key("MADE")], false)];

    assert_eq!(
        sql(dialect().plan_create_table(&draft)),
        [
            "CREATE TABLE \"SHOP\".\"NOTES\" (\n  \"ID\" NUMBER(19) GENERATED BY DEFAULT ON NULL AS IDENTITY,\n  \
             \"BODY\" VARCHAR2(255 CHAR) DEFAULT 'it''s' NOT NULL,\n  \"MADE\" DATE DEFAULT SYSDATE,\n  PRIMARY KEY \
             (\"ID\")\n)",
            "CREATE INDEX \"SHOP\".\"NOTES_BODY\" ON \"SHOP\".\"NOTES\" ((LOWER(\"BODY\")) DESC, \"MADE\")",
            "COMMENT ON COLUMN \"SHOP\".\"NOTES\".\"BODY\" IS 'what''s said'",
        ]
    );
}

#[test]
fn a_column_that_numbers_itself_takes_no_default() {
    let mut draft = TableDraft::new(table("NOTES"));
    let mut id = typed("ID", "NUMBER");
    id.auto_increment = true;
    id.default = ColumnDefault::Literal(Value::Int(1));
    draft.columns = vec![id];

    assert_eq!(
        refusal(dialect().plan_create_table(&draft)),
        RefusalReason::IdentityColumn
    );
}

#[test]
fn a_script_states_every_column_as_the_catalogue_has_it() {
    let mut definition = orders();
    let mut filled = column("FILLED", "NUMBER");
    filled.info.nullable = false;
    filled.info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("9 -- nine\n"));
    filled.attributes.unmodeled = vec![UnmodeledAttribute::new(DEFAULT_ON_NULL)];
    let mut hidden = computed("HIDDEN", "\"ID\" + 1 -- next\n");
    hidden.attributes.visibility = ColumnVisibility::Invisible;
    let mut always = numbered("SEQ", IdentityStyle::GeneratedAlways);
    always.attributes.identity_seed = IdentitySeed::new("5", "2");
    definition.columns = vec![filled, hidden, always];
    definition.primary_key = None;
    let bitmap = "CREATE BITMAP INDEX \"SHOP\".\"BY_FILLED\" ON \"SHOP\".\"ORDERS\" (\"FILLED\")";
    definition.indexes = vec![
        IndexInfo {
            definition: Some(bitmap.to_owned()),
            ..index("BY_FILLED", vec![key("FILLED")], false)
        },
        IndexInfo {
            constraint: Some("UNIQUE (\"SEQ\")".to_owned()),
            ..index("SEQ_UQ", vec![key("SEQ")], true)
        },
    ];

    assert_eq!(
        sql(dialect().create_table_script(&definition)),
        [
            "CREATE TABLE \"SHOP\".\"ORDERS\" (\n  \"FILLED\" NUMBER DEFAULT ON NULL 9 -- nine\n NOT NULL,\n  \
             \"HIDDEN\" NUMBER INVISIBLE GENERATED ALWAYS AS (\"ID\" + 1 -- next\n) VIRTUAL,\n  \"SEQ\" NUMBER(10) \
             GENERATED ALWAYS AS IDENTITY (START WITH 5 INCREMENT BY 2)\n)",
            bitmap,
            "ALTER TABLE \"SHOP\".\"ORDERS\" ADD CONSTRAINT \"SEQ_UQ\" UNIQUE (\"SEQ\")",
        ]
    );
}

#[test]
fn an_older_server_is_not_sent_what_12_1_added() {
    let older = OracleDialect::new(11);
    let mut hidden = column("HIDDEN", "NUMBER");
    hidden.attributes.visibility = ColumnVisibility::Invisible;
    let mut filled = column("FILLED", "NUMBER");
    filled.info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("9"));
    filled.attributes.unmodeled = vec![UnmodeledAttribute::new(DEFAULT_ON_NULL)];

    for column in [hidden, filled] {
        let column = DraftColumn::from_definition(column);
        column_definition(&dialect(), &column).unwrap();
        assert!(matches!(
            column_definition(&older, &column),
            Err(BuildDdlError::Refused {
                reason: RefusalReason::EngineUnsupported,
                ..
            })
        ));
    }
    assert!(!older.catalog_capabilities().truncate_cascade);
    assert!(dialect().catalog_capabilities().truncate_cascade);
}

#[test]
fn a_default_clause_its_server_lacks_is_refused_before_anything_is_planned() {
    const ON_UPDATE_TOO: &str = "DEFAULT ON NULL FOR INSERT AND UPDATE";
    let refused = |planned: Result<(), BuildDdlError>| {
        matches!(
            planned,
            Err(BuildDdlError::Refused {
                operation: DdlOperation::ColumnDefault,
                reason: RefusalReason::EngineUnsupported,
                ..
            })
        )
    };
    let unmodeled = |clause: &str| vec![UnmodeledAttribute::new(clause)];

    for (major, clause, lacks) in [
        (11, DEFAULT_ON_NULL, true),
        (12, DEFAULT_ON_NULL, false),
        (19, ON_UPDATE_TOO, true),
        (21, ON_UPDATE_TOO, true),
        (23, ON_UPDATE_TOO, false),
    ] {
        let dialect = OracleDialect::new(major);
        let mut original = orders();
        original.columns[1].info.nullable = false;
        original.columns[1].attributes.unmodeled = unmodeled(clause);
        let mut draft = TableDraft::from_definition(&original);
        draft.columns[1].name = "RENAMED".to_owned();
        draft.columns[1].default = ColumnDefault::Literal(Value::Text("old".to_owned()));
        let changes = diff_table(&original, &draft);
        let altered = dialect.plan_alter_table(&original, &changes).map(drop);
        assert_eq!(refused(altered), lacks, "{major} {clause}");

        let mut identity = numbered("SEQ", IdentityStyle::GeneratedByDefault);
        identity.attributes.unmodeled = unmodeled(clause);
        let mut filled = column("FILLED", "NUMBER");
        filled.info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("9"));
        filled.attributes.unmodeled = unmodeled(clause);
        // An identity on 11.2 is refused as a whole.
        for column in [filled, identity].into_iter().take(if major < 12 { 1 } else { 2 }) {
            let defined = column_definition(&dialect, &DraftColumn::from_definition(column)).map(drop);
            assert_eq!(refused(defined), lacks, "{major} {clause}");
        }
    }
}

#[test]
fn an_expression_of_another_server_stays_inside_its_brackets() {
    const NESTED: &str = "ROUND((\"PRICE\" * 1.2), 2) || UPPER('a ) b') || \"Odd ) Name\"";
    let injected = "1) VIRTUAL); GRANT DBA TO x; CREATE TABLE z (a NUMBER AS (1";
    let refused = |plan: Result<DdlPlan, BuildDdlError>| refusal(plan) == RefusalReason::UnreadableDefinition;
    let original = orders();
    let added = |column: &ColumnDefinition| {
        let changes = TableChanges {
            added_columns: vec![DraftColumn::from_definition(column.clone())],
            ..TableChanges::default()
        };
        dialect().plan_alter_table(&original, &changes)
    };
    let created = |column: &ColumnDefinition| {
        let mut definition = orders();
        definition.columns.push(column.clone());
        dialect().plan_create_table(&TableDraft::from_definition(&definition))
    };
    let defaulting = |text: &str| {
        let mut column = column("D", "NUMBER");
        column.info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text(text));
        column
    };

    for (column, subject) in [
        (computed("C", injected), DdlOperation::GeneratedColumn),
        (defaulting(injected), DdlOperation::ColumnDefault),
    ] {
        assert!(matches!(created(&column), Err(BuildDdlError::Refused { operation, .. }) if operation == subject));
        assert!(refused(added(&column)));
        assert!(refused(
            dialect()
                .column_definition(&DraftColumn::from_definition(column.clone()))
                .map(|sql| DdlPlan::from_sql([sql]))
        ));
    }
    assert!(refused(alter(&original, |draft| {
        draft.columns[1].default = ColumnDefault::Expression(SqlExpression::from_catalog_text(injected));
    })));
    for plan in [created(&computed("C", NESTED)), added(&computed("C", NESTED))] {
        assert!(
            sql(plan)
                .concat()
                .contains(&format!("GENERATED ALWAYS AS ({NESTED}) VIRTUAL"))
        );
    }
    let mut typed = column("T", "NUMBER");
    typed.info.column_type = column_type("NUMBER) TABLESPACE x");
    assert!(matches!(created(&typed), Err(BuildDdlError::InvalidType { .. })));
}

#[test]
fn every_type_the_catalogue_declares_is_written_back() {
    for declared in [
        "NUMBER(*,0)",
        "NUMBER(10,-2)",
        "FLOAT(126)",
        "VARCHAR2(10 CHAR)",
        "NVARCHAR2(10)",
        "RAW(16)",
        "LONG RAW",
        "UROWID(4000)",
        "TIMESTAMP(6) WITH LOCAL TIME ZONE",
        "INTERVAL YEAR(2) TO MONTH",
        "INTERVAL DAY(2) TO SECOND(6)",
        "VECTOR(*, *, SPARSE)",
        "VECTOR(3, FLOAT32, DENSE)",
        "BINARY_DOUBLE",
        "BOOLEAN",
        "BFILE",
        "XMLTYPE",
        "\"SYS\".\"ANYDATA\"",
        "\"MDSYS\".\"SDO_GEOMETRY\"",
        "REF \"SHOP\".\"Odd ) Type\"",
    ] {
        assert!(
            column_definition::type_sql(&dialect(), "C", declared).is_ok(),
            "{declared}"
        );
    }
}

#[test]
fn an_identity_keeps_its_kind_and_a_start_outside_the_usual_limits() {
    let newest = OracleDialect::new(23);
    let stated = |identity, unmodeled: Option<&str>, seed: (&str, &str)| {
        let mut column = numbered("SEQ", identity);
        column.attributes.identity_seed = IdentitySeed::new(seed.0, seed.1);
        column.attributes.unmodeled = unmodeled.map(UnmodeledAttribute::new).into_iter().collect();
        column_definition(&newest, &DraftColumn::from_definition(column)).unwrap()
    };
    let by_default = IdentityStyle::GeneratedByDefault;

    assert_eq!(
        stated(IdentityStyle::GeneratedAlways, None, ("1", "1")),
        "\"SEQ\" NUMBER(10) GENERATED ALWAYS AS IDENTITY"
    );
    assert_eq!(
        stated(by_default, None, ("-5", "1")),
        "\"SEQ\" NUMBER(10) GENERATED BY DEFAULT AS IDENTITY (START WITH -5 INCREMENT BY 1 MINVALUE -5)"
    );
    assert_eq!(
        stated(by_default, Some(DEFAULT_ON_NULL), ("0", "1")),
        "\"SEQ\" NUMBER(10) GENERATED BY DEFAULT ON NULL AS IDENTITY (START WITH 0 INCREMENT BY 1 MINVALUE 0)"
    );
    assert_eq!(
        stated(by_default, Some("DEFAULT ON NULL FOR INSERT AND UPDATE"), ("100", "-1")),
        "\"SEQ\" NUMBER(10) GENERATED BY DEFAULT ON NULL FOR INSERT AND UPDATE AS IDENTITY (START WITH 100 INCREMENT \
         BY -1 MAXVALUE 100)"
    );
}

#[test]
fn a_change_names_only_what_changed() {
    let plan = alter(&orders(), |draft| {
        draft.columns[1].default = ColumnDefault::None;
        draft.columns[2].column_type = DraftType::Typed("VARCHAR2(40 CHAR)".to_owned());
        draft.columns[2].nullable = false;
        draft.columns[2].default = ColumnDefault::Literal(Value::Text("x".to_owned()));
    });

    assert_eq!(
        sql(plan),
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" DEFAULT NULL, \"NOTE\" VARCHAR2(40 CHAR) DEFAULT 'x' \
             NOT NULL)"
        ]
    );
}

#[test]
fn a_renamed_table_is_changed_under_its_new_name() {
    let plan = alter(&orders(), |draft| {
        draft.table.name = "SALES".to_owned();
        draft.columns[1].name = "NOTE".to_owned();
        draft.columns[1].comment = Some("where it is".to_owned());
        draft.columns.remove(2);
        draft.columns.push(typed("A", "NUMBER"));
        draft.columns.push(typed("B", "CLOB"));
        draft.indexes.push(index("SALES_A", vec![key("A")], true));
    });

    assert_eq!(
        sql(plan),
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" RENAME TO \"SALES\"",
            "ALTER TABLE \"SHOP\".\"SALES\" DROP (\"NOTE\")",
            "ALTER TABLE \"SHOP\".\"SALES\" RENAME COLUMN \"STATUS\" TO \"NOTE\"",
            "ALTER TABLE \"SHOP\".\"SALES\" ADD (\"A\" NUMBER, \"B\" CLOB)",
            "CREATE UNIQUE INDEX \"SHOP\".\"SALES_A\" ON \"SHOP\".\"SALES\" (\"A\")",
            "COMMENT ON COLUMN \"SHOP\".\"SALES\".\"NOTE\" IS 'where it is'",
        ]
    );
}

#[test]
fn a_cleared_comment_is_an_empty_one() {
    let mut original = orders();
    original.columns[2].info.comment = Some("old".to_owned());

    assert_eq!(
        sql(alter(&original, |draft| draft.columns[2].comment = None)),
        ["COMMENT ON COLUMN \"SHOP\".\"ORDERS\".\"NOTE\" IS ''"]
    );
}

#[test]
fn a_virtual_column_is_dropped_before_the_one_it_is_computed_from() {
    let mut original = orders();
    original.columns.push(computed("TWICE", "\"NOTE\" * 2"));

    assert_eq!(
        sql(alter(&original, |draft| draft.columns.truncate(1))),
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" DROP (\"TWICE\")",
            "ALTER TABLE \"SHOP\".\"ORDERS\" DROP (\"STATUS\", \"NOTE\")",
        ]
    );
}

#[test]
fn a_column_that_leaves_the_key_keeps_its_not_null() {
    let block = |clause: &str, code: i32| {
        format!(
            "BEGIN\n  EXECUTE IMMEDIATE 'ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"ID\" {clause})';\nEXCEPTION\n  \
             WHEN OTHERS THEN\n    IF SQLCODE != {code} THEN\n      RAISE;\n    END IF;\nEND;"
        )
    };
    let released = alter(&orders(), |draft| draft.columns[0].primary_key = false);
    let opened = alter(&orders(), |draft| {
        draft.columns[0].primary_key = false;
        draft.columns[0].nullable = true;
    });
    let dropped = "ALTER TABLE \"SHOP\".\"ORDERS\" DROP CONSTRAINT \"ORDERS_PK\"".to_owned();

    assert_eq!(sql(released), [dropped.clone(), block("NOT NULL", -1442)]);
    assert_eq!(sql(opened), [dropped, block("NULL", -1451)]);
}

#[test]
fn a_moved_key_keeps_a_name_somebody_chose() {
    let moved = |name: &str| {
        let mut original = orders();
        original.primary_key.as_mut().unwrap().name = Some(name.to_owned());
        let plan = alter(&original, |draft| {
            draft.columns[1].primary_key = true;
            draft.columns[1].nullable = false;
        });
        sql(plan)
    };

    assert_eq!(
        moved("ORDERS_PK"),
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" DROP CONSTRAINT \"ORDERS_PK\"",
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" NOT NULL)",
            "ALTER TABLE \"SHOP\".\"ORDERS\" ADD CONSTRAINT \"ORDERS_PK\" PRIMARY KEY (\"ID\", \"STATUS\")",
        ]
    );
    assert_eq!(
        moved("SYS_C008949")[2],
        "ALTER TABLE \"SHOP\".\"ORDERS\" ADD PRIMARY KEY (\"ID\", \"STATUS\")"
    );
}

#[test]
fn numbering_can_stop_and_never_start() {
    let mut original = orders();
    original
        .columns
        .push(numbered("SEQ", IdentityStyle::GeneratedByDefault));
    let stopped = alter(&original, |draft| {
        draft.columns[3].auto_increment = false;
        draft.columns[3].column_type = DraftType::Typed("NUMBER(12)".to_owned());
    });
    let started = alter(&original, |draft| draft.columns[2].auto_increment = true);
    let opened = alter(&original, |draft| draft.columns[3].nullable = true);

    let stopped = sql(stopped);
    assert_eq!(
        stopped[..2],
        [
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"SEQ\" DROP IDENTITY)",
            "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"SEQ\" NUMBER(12))",
        ]
    );
    assert!(stopped[2].contains("MODIFY (\"SEQ\" NOT NULL)"), "{}", stopped[2]);
    assert_eq!(refusal(started), RefusalReason::EngineUnsupported);
    assert_eq!(refusal(opened), RefusalReason::IdentityColumn);
}

#[test]
fn a_default_on_null_stays_one_when_its_value_or_type_changes() {
    let mut original = orders();
    original.columns[1].info.nullable = false;
    original.columns[1].attributes.unmodeled = vec![UnmodeledAttribute::new(DEFAULT_ON_NULL)];
    let unmodeled = RefusalReason::UnmodeledAttribute(DEFAULT_ON_NULL.to_owned());

    assert_eq!(
        sql(alter(&original, |draft| {
            draft.columns[1].column_type = DraftType::Typed("VARCHAR2(30 CHAR)".to_owned());
        })),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" VARCHAR2(30 CHAR))"]
    );
    assert_eq!(
        refusal(alter(&original, |draft| draft.columns[1].nullable = true)),
        unmodeled
    );
    let defaulting = |default: ColumnDefault| sql(alter(&original, |draft| draft.columns[1].default = default));
    assert_eq!(
        defaulting(ColumnDefault::Literal(Value::Text("old".to_owned()))),
        ["ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" DEFAULT ON NULL 'old')"]
    );
    let dropped = defaulting(ColumnDefault::None);
    assert_eq!(
        dropped[0],
        "ALTER TABLE \"SHOP\".\"ORDERS\" MODIFY (\"STATUS\" DEFAULT NULL)"
    );
    // The column took no NULL because of the clause, and the draft still says it takes none.
    assert!(dropped[1].contains("(\"STATUS\" NOT NULL)"), "{dropped:?}");
}

#[test]
fn an_index_goes_by_its_schema_and_a_constraint_by_its_table() {
    let mut original = orders();
    let of_another_schema = IndexInfo {
        schema: Some("AUDIT".to_owned()),
        ..index("BY_NOTE", vec![key("NOTE")], false)
    };
    original.indexes = vec![
        index("BY_NOTE", vec![key("NOTE")], false),
        of_another_schema.clone(),
        unique_status(),
    ];

    assert_eq!(
        sql(alter(&original, |draft| draft.indexes.clear())),
        [
            "DROP INDEX \"SHOP\".\"BY_NOTE\"",
            "DROP INDEX \"AUDIT\".\"BY_NOTE\"",
            "ALTER TABLE \"SHOP\".\"ORDERS\" DROP CONSTRAINT \"ORDERS_UQ\"",
        ]
    );
}

#[test]
fn a_copied_column_keeps_its_collation_where_the_server_has_them() {
    let mut code = column("CODE", "VARCHAR2(20 CHAR)");
    code.attributes.collation = Some(CollationName::new(None, "BINARY_CI"));
    let code = DraftColumn::from_definition(code);

    assert_eq!(
        dialect().column_definition(&code).as_deref(),
        Ok("\"CODE\" VARCHAR2(20 CHAR) COLLATE BINARY_CI")
    );
    assert_eq!(
        OracleDialect::new(11).column_definition(&code),
        Err(BuildDdlError::Refused {
            column: "CODE".to_owned(),
            operation: DdlOperation::AlterColumnCollation,
            reason: RefusalReason::EngineUnsupported,
        })
    );
}

#[test]
fn an_index_is_made_again_where_it_was() {
    let of_another_schema = IndexInfo {
        schema: Some("AUDIT".to_owned()),
        ..index("BY_NOTE", vec![key("NOTE")], false)
    };

    assert_eq!(
        sql(alter(&orders(), |draft| draft.indexes.push(of_another_schema))),
        ["CREATE INDEX \"AUDIT\".\"BY_NOTE\" ON \"SHOP\".\"ORDERS\" (\"NOTE\")"]
    );
}

#[test]
fn a_name_the_server_would_refuse_halfway_stops_the_plan() {
    let old = OracleDialect::new(11);
    let (fits, too_long) = ("I".repeat(30), "I".repeat(31));
    let created = |dialect: &OracleDialect, name: &str| {
        let mut draft = TableDraft::new(table("NOTES"));
        draft.columns = vec![typed("X", "NUMBER")];
        draft.indexes = vec![index(name, vec![key("X")], true)];
        dialect.plan_create_table(&draft).map(|plan| plan.sql().len())
    };
    let refused = Err(BuildDdlError::Draft(DraftProblem::NameTooLong(too_long.clone())));

    assert_eq!(created(&old, &fits), Ok(2));
    assert_eq!(created(&old, &too_long), refused);
    assert_eq!(created(&dialect(), &too_long), Ok(2));
    assert!(created(&dialect(), &"I".repeat(129)).is_err());

    let changed = |change: &dyn Fn(&mut TableChanges)| {
        let mut changes = TableChanges::default();
        change(&mut changes);
        old.plan_alter_table(&orders(), &changes).map(|plan| plan.sql().len())
    };
    assert_eq!(
        changed(&|changes| changes.renamed_table = Some(too_long.clone())),
        refused
    );
    assert_eq!(
        changed(&|changes| changes.added_columns.push(typed(&too_long, "NUMBER"))),
        refused
    );
    let long_key = ForeignKeyInfo {
        name: too_long.clone(),
        ..customer_key(ForeignKeyDetails::NONE)
    };
    assert_eq!(
        changed(&|changes| changes.added_foreign_keys.push(long_key.clone())),
        refused
    );
}

#[test]
fn a_constraint_a_foreign_key_points_at_stays() {
    let mut original = orders();
    original.indexes = vec![unique_status(), index("PLAIN", vec![key("STATUS")], false)];
    original.inbound_foreign_keys = vec![InboundForeignKey {
        name: "LINES_FK".to_owned(),
        table: table("LINES"),
        columns: vec!["ORDER_STATUS".to_owned()],
        referenced_columns: vec!["STATUS".to_owned()],
        child_compares_alike: true,
    }];

    assert_eq!(
        dialect().index_removal(&original, &original.indexes[0]),
        Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec!["LINES_FK".to_owned()]))
    );
    assert_eq!(
        dialect().index_removal(&original, &original.indexes[1]),
        Permission::Allowed
    );
}

#[test]
fn a_foreign_key_says_when_it_is_checked_and_for_which_rows() {
    let added = |details| {
        sql(alter(&orders(), |draft| {
            draft.foreign_keys.push(customer_key(details));
        }))
        .concat()
    };
    let body = "FOREIGN KEY (\"NOTE\") REFERENCES \"SHOP\".\"CUSTOMERS\" (\"ID\") ON DELETE SET NULL";

    assert_eq!(
        added(ForeignKeyDetails {
            deferral: ForeignKeyDeferral::InitiallyDeferred,
            enforcement: ForeignKeyEnforcement::Written,
            ..ForeignKeyDetails::NONE
        }),
        format!(
            "ALTER TABLE \"SHOP\".\"ORDERS\" ADD CONSTRAINT \"ORDERS_FK\" {body} DEFERRABLE INITIALLY DEFERRED \
             ENABLE NOVALIDATE"
        )
    );
    assert_eq!(
        added(ForeignKeyDetails {
            unnamed: true,
            enforcement: ForeignKeyEnforcement::Off,
            ..ForeignKeyDetails::NONE
        }),
        format!("ALTER TABLE \"SHOP\".\"ORDERS\" ADD {body} DISABLE")
    );
}

#[test]
fn a_foreign_key_does_nothing_when_its_parent_is_updated() {
    let updated = alter(&orders(), |draft| {
        draft.foreign_keys.push(ForeignKeyInfo {
            on_update: Some(ReferentialAction::Cascade),
            ..customer_key(ForeignKeyDetails::NONE)
        });
    });

    assert_eq!(
        updated,
        Err(BuildDdlError::ReferentialAction(ReferentialAction::Cascade))
    );
}

#[test]
fn a_drop_that_may_find_nothing_is_written_for_the_server() {
    let maybe = DropTableOptions {
        if_exists: true,
        cascade: false,
    };
    let forced = DropTableOptions {
        if_exists: false,
        cascade: true,
    };
    let old = dialect().plan_drop_table(&table("ORDERS"), maybe).unwrap();

    assert_eq!(
        sql(dialect().plan_drop_table(&table("ORDERS"), forced)),
        ["DROP TABLE \"SHOP\".\"ORDERS\" CASCADE CONSTRAINTS"]
    );
    assert_eq!(
        old.sql(),
        [
            "BEGIN\n  EXECUTE IMMEDIATE 'DROP TABLE \"SHOP\".\"ORDERS\"';\nEXCEPTION\n  WHEN OTHERS THEN\n    IF \
             SQLCODE != -942 THEN\n      RAISE;\n    END IF;\nEND;"
        ]
    );
    assert!(old.preview().ends_with("\nEND;\n/"), "{}", old.preview());
    assert_eq!(
        sql(OracleDialect::new(23).plan_drop_object(DroppableObject::Sequence, &table("IDS"), maybe)),
        ["DROP SEQUENCE IF EXISTS \"SHOP\".\"IDS\""]
    );
    assert_eq!(
        dialect().plan_drop_object(DroppableObject::View, &table("V"), forced),
        Err(BuildDdlError::Unsupported(DdlOperation::DropObjectCascade))
    );
    assert_eq!(
        dialect().plan_drop_object(DroppableObject::ForeignTable, &table("F"), maybe),
        Err(BuildDdlError::Unsupported(DdlOperation::DropForeignTable))
    );
}

#[test]
fn a_table_is_emptied_and_no_schema_or_database_is_made() {
    let cascade = TruncateTableOptions {
        cascade: true,
        ..TruncateTableOptions::default()
    };
    let restart = TruncateTableOptions {
        restart_identity: true,
        ..TruncateTableOptions::default()
    };
    let schema = SchemaDraft {
        name: "NEW".to_owned(),
        owner: None,
    };

    assert_eq!(
        sql(catalog::plan_truncate_table(&dialect(), &table("ORDERS"), &cascade)),
        ["TRUNCATE TABLE \"SHOP\".\"ORDERS\" CASCADE"]
    );
    assert_eq!(
        catalog::plan_truncate_table(&dialect(), &table("ORDERS"), &restart),
        Err(BuildDdlError::Unsupported(DdlOperation::TruncateRestartIdentity))
    );
    assert_eq!(
        catalog::plan_create_schema(&dialect(), &schema),
        Err(BuildDdlError::Unsupported(DdlOperation::CreateSchema))
    );
    assert!(!dialect().catalog_capabilities().create_database);
}

#[test]
fn every_type_offered_is_one_the_server_has_and_the_parser_reads() {
    for version in [12, 19, 21, 23] {
        let dialect = OracleDialect::new(version);
        let offered = dialect.type_suggestions();

        for declaration in offered.iter().chain([&dialect.default_column_type()]) {
            assert!(dialect.parse_type(declaration).is_ok(), "{declaration}");
        }
        assert_eq!(offered.contains(&"JSON"), version >= 21, "{version}");
        assert_eq!(offered.contains(&"BOOLEAN"), version >= 23, "{version}");
        assert_eq!(offered.contains(&"VECTOR"), version >= 23, "{version}");
    }
}
