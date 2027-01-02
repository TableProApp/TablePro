use tablepro_core::column::{ColumnInfo, SqlExpression};
use tablepro_core::ddl::{
    self as catalog, ColumnAttributes, ColumnDefinition, DatabaseDraft, DdlOperation, DraftType, DropDatabaseOptions,
    DropSchemaOptions, GeneratedColumn, IdentityStyle, InboundForeignKey, Permission, PrimaryKeyConstraint,
    RecreatedObject, ReferentialAction, RefusalReason, SchemaDraft, SchemaObjectSource, ScriptGuard, TableRebuild,
    TableSource, diff_table,
};
use tablepro_core::meta::IndexKey;
use tablepro_core::value::Value;
use tablepro_core::{ForeignKeyCheck, ForeignKeyMode};

use super::*;
use crate::catalog::SqliteVersion;

fn dialect() -> SqliteDialect {
    SqliteDialect::new(SqliteVersion::new(3, 46, 0))
}

fn typed(name: &str, declaration: &str) -> DraftColumn {
    DraftColumn::new(name, DraftType::Typed(declaration.to_owned()))
}

fn column(name: &str, declaration: &str, primary_key: bool) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type: dialect().parse_type(declaration).expect("a SQLite type"),
            nullable: !primary_key,
            primary_key,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        },
        ColumnAttributes::default(),
    )
}

/// `INTEGER PRIMARY KEY`, the rowid itself, as the catalogue reads it.
fn rowid_alias(name: &str) -> ColumnDefinition {
    let mut column = column(name, "INTEGER", true);
    column.info.nullable = true;
    column.info.is_auto_increment = true;
    column.attributes.identity = IdentityStyle::SqliteRowidAlias;
    column
}

fn not_null(mut column: ColumnDefinition) -> ColumnDefinition {
    column.info.nullable = false;
    column
}

fn table(name: &str, columns: Vec<ColumnDefinition>, create: &str) -> TableDefinition {
    let key: Vec<String> = columns
        .iter()
        .filter(|column| column.info.primary_key)
        .map(|column| column.name().to_owned())
        .collect();
    TableDefinition {
        table: TableRef::unqualified(name),
        columns,
        primary_key: (!key.is_empty()).then_some(PrimaryKeyConstraint {
            name: None,
            columns: key,
        }),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: Some(TableSource {
            create_statement: create.to_owned(),
            dependents: Vec::new(),
        }),
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

fn object(kind: SchemaObjectKind, name: &str, owner: &str, sql: &str) -> SchemaObjectSource {
    SchemaObjectSource {
        kind,
        name: name.to_owned(),
        table: owner.to_owned(),
        sql: sql.to_owned(),
    }
}

fn index(name: &str, column: &str) -> IndexInfo {
    IndexInfo {
        schema: None,
        name: name.to_owned(),
        keys: vec![IndexKey::Column {
            name: column.to_owned(),
            descending: false,
        }],
        unique: false,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    }
}

fn foreign_key(name: &str, column: &str, parent: &str, parent_column: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: vec![column.to_owned()],
        ref_schema: None,
        ref_table: parent.to_owned(),
        ref_columns: vec![parent_column.to_owned()],
        on_delete: Some(ReferentialAction::NoAction),
        on_update: Some(ReferentialAction::NoAction),
        details: tablepro_core::ddl::ForeignKeyDetails::default(),
    }
}

fn inbound(name: &str, child: &str, column: &str, parent_column: &str) -> InboundForeignKey {
    InboundForeignKey {
        child_compares_alike: true,
        name: name.to_owned(),
        table: TableRef::unqualified(child),
        columns: vec![column.to_owned()],
        referenced_columns: vec![parent_column.to_owned()],
    }
}

fn users() -> TableDefinition {
    TableDefinition {
        source: None,
        ..table(
            "users",
            vec![column("id", "INTEGER", true), column("email", "TEXT", false)],
            "",
        )
    }
}

/// A table with each kind of dependent: its own index and trigger, a
/// view on it, a trigger on another table that writes to it, and a
/// table whose foreign key points at it.
fn orders() -> TableDefinition {
    let mut total = column("total", "REAL", false);
    total.info.default = ColumnDefault::Literal(Value::Int(0));
    let mut orders = table(
        "orders",
        vec![
            rowid_alias("id"),
            not_null(column("customer", "INTEGER", false)),
            total,
            column("note", "TEXT", false),
        ],
        "CREATE TABLE orders (\n  id INTEGER PRIMARY KEY,\n  customer INTEGER NOT NULL REFERENCES customers (id),\n  \
         total REAL DEFAULT 0 CHECK (total >= 0),\n  note TEXT COLLATE NOCASE\n)",
    );
    orders.indexes = vec![index("orders_by_customer", "customer")];
    orders.foreign_keys = vec![foreign_key("fk_orders_0", "customer", "customers", "id")];
    orders.inbound_foreign_keys = vec![inbound("fk_lines_0", "lines", "order_id", "id")];
    if let Some(source) = orders.source.as_mut() {
        source.dependents = vec![
            object(
                SchemaObjectKind::Index,
                "orders_by_customer",
                "orders",
                "CREATE INDEX orders_by_customer ON orders (customer)",
            ),
            object(
                SchemaObjectKind::Trigger,
                "orders_stamp",
                "orders",
                "CREATE TRIGGER orders_stamp AFTER INSERT ON orders BEGIN UPDATE orders SET note = 'new' WHERE id = \
                 new.id; END",
            ),
            object(
                SchemaObjectKind::View,
                "big_orders",
                "big_orders",
                "CREATE VIEW big_orders AS SELECT id, total FROM orders WHERE total > 100",
            ),
            object(
                SchemaObjectKind::Trigger,
                "customers_cleanup",
                "customers",
                "CREATE TRIGGER customers_cleanup AFTER DELETE ON customers BEGIN DELETE FROM orders WHERE customer = \
                 old.id; END",
            ),
        ];
    }
    orders
}

fn alter(original: &TableDefinition, edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
    let mut draft = TableDraft::from_definition(original);
    edit(&mut draft);
    dialect().plan_alter_table(original, &diff_table(original, &draft))
}

fn sql(plan: Result<DdlPlan, BuildDdlError>) -> Vec<String> {
    plan.expect("the change plans")
        .sql()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn checks(plan: &Result<DdlPlan, BuildDdlError>) -> Vec<ForeignKeyCheck> {
    match plan.as_ref().map(|plan| &plan.foreign_keys) {
        Ok(ForeignKeyMode::SuspendedThenVerified { checks }) => checks.clone(),
        other => panic!("not a rebuild: {other:?}"),
    }
}

fn retype(draft: &mut TableDraft, name: &str, declaration: &str) {
    if let Some(column) = draft.columns.iter_mut().find(|column| column.name == name) {
        column.column_type = DraftType::Typed(declaration.to_owned());
    }
}

fn refusal(plan: &Result<DdlPlan, BuildDdlError>) -> Option<(&str, DdlOperation, &RefusalReason)> {
    match plan {
        Err(BuildDdlError::Refused {
            column,
            operation,
            reason,
        }) => Some((column.as_str(), *operation, reason)),
        _ => None,
    }
}

#[test]
fn plan_create_table_simple() {
    let mut draft = TableDraft::new(TableRef::unqualified("notes"));
    let mut id = typed("id", "INTEGER");
    id.primary_key = true;
    id.nullable = false;
    id.auto_increment = true;
    let mut body = typed("body", "TEXT");
    body.nullable = false;
    body.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
    let mut created = typed("created_at", "TEXT");
    created.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("CURRENT_TIMESTAMP"));
    let mut token = typed("token", "TEXT");
    token.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("lower(hex(randomblob(4)))"));
    draft.columns = vec![id, body, created, token];

    assert_eq!(
        sql(dialect().plan_create_table(&draft)),
        [
            "CREATE TABLE \"notes\" (\n  \"id\" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,\n  \"body\" TEXT NOT \
             NULL DEFAULT 'it''s',\n  \"created_at\" TEXT DEFAULT CURRENT_TIMESTAMP,\n  \"token\" TEXT DEFAULT \
             (lower(hex(randomblob(4))))\n)"
        ]
    );
}

#[test]
fn plan_create_table_composite_key_index_and_foreign_key() {
    let mut draft = TableDraft::new(TableRef::new(Some("main".to_owned()), "lines"));
    let mut order = typed("order_id", "INTEGER");
    order.primary_key = true;
    order.nullable = false;
    let mut line = typed("line", "INTEGER");
    line.primary_key = true;
    line.nullable = false;
    draft.columns = vec![order, line, typed("sku", "TEXT")];
    draft.indexes = vec![IndexInfo {
        schema: None,
        name: "by_sku".to_owned(),
        keys: vec![IndexKey::Column {
            name: "sku".to_owned(),
            descending: false,
        }],
        unique: true,
        primary: false,
        predicate: Some("sku IS NOT NULL".to_owned()),
        definition: None,
        constraint: None,
    }];
    draft.foreign_keys = vec![ForeignKeyInfo {
        on_delete: Some(ReferentialAction::Cascade),
        on_update: None,
        ..foreign_key("lines_order_fk", "order_id", "orders", "id")
    }];

    assert_eq!(
        sql(dialect().plan_create_table(&draft)),
        [
            "CREATE TABLE \"main\".\"lines\" (\n  \"order_id\" INTEGER NOT NULL,\n  \"line\" INTEGER NOT NULL,\n  \
             \"sku\" TEXT,\n  PRIMARY KEY (\"order_id\", \"line\"),\n  CONSTRAINT \"lines_order_fk\" FOREIGN KEY \
             (\"order_id\") REFERENCES \"orders\" (\"id\") ON DELETE CASCADE\n)",
            "CREATE UNIQUE INDEX \"main\".\"by_sku\" ON \"lines\" (\"sku\") WHERE sku IS NOT NULL",
        ]
    );
}

#[test]
fn create_table_inlines_foreign_keys_without_pragma() {
    let mut draft = TableDraft::new(TableRef::new(Some("main".to_owned()), "lines"));
    draft.columns = vec![typed("order_id", "INTEGER")];
    draft.foreign_keys = vec![ForeignKeyInfo {
        ref_schema: Some("main".to_owned()),
        on_delete: Some(ReferentialAction::SetNull),
        ..foreign_key("lines_order", "order_id", "orders", "id")
    }];

    let plan = dialect().plan_create_table(&draft).expect("the table plans");

    assert_eq!(
        plan.sql(),
        [
            "CREATE TABLE \"main\".\"lines\" (\n  \"order_id\" INTEGER,\n  CONSTRAINT \"lines_order\" FOREIGN KEY \
          (\"order_id\") REFERENCES \"orders\" (\"id\") ON DELETE SET NULL\n)"
        ]
    );
    assert!(plan.foreign_keys.is_enforced());
    assert!(plan.sql().iter().all(|statement| !statement.contains("PRAGMA")));
}

#[test]
fn native_rename_and_add_column_skip_rebuild() {
    let notes = table(
        "notes",
        vec![column("title", "TEXT", false), column("body", "TEXT", false)],
        "CREATE TABLE notes (title TEXT, body TEXT)",
    );

    let plan = alter(&notes, |draft| {
        draft.table.name = "memos".to_owned();
        draft.columns[1].name = "content".to_owned();
        let mut tag = typed("tag", "TEXT");
        tag.nullable = false;
        tag.default = ColumnDefault::Literal(Value::Text("none".to_owned()));
        draft.columns.push(tag);
    });

    assert!(plan.as_ref().is_ok_and(|plan| plan.foreign_keys.is_enforced()));
    assert_eq!(
        sql(plan),
        [
            "ALTER TABLE \"notes\" RENAME TO \"memos\"",
            "ALTER TABLE \"memos\" RENAME COLUMN \"body\" TO \"content\"",
            "ALTER TABLE \"memos\" ADD COLUMN \"tag\" TEXT NOT NULL DEFAULT 'none'",
        ]
    );
}

#[test]
fn type_change_builds_rebuild_with_rowid_copy() {
    let notes = table(
        "notes",
        vec![column("title", "TEXT", false), column("body", "TEXT", false)],
        "CREATE TABLE notes (title TEXT, body TEXT)",
    );

    let plan = alter(&notes, |draft| retype(draft, "body", "BLOB"));

    assert_eq!(
        checks(&plan),
        [ForeignKeyCheck::same_table(TableRef::unqualified("notes"))]
    );
    assert_eq!(
        sql(plan),
        [
            "CREATE TABLE \"_tablepro_rebuild_notes\" (title TEXT, body BLOB)",
            "INSERT OR ABORT INTO \"_tablepro_rebuild_notes\" (rowid, \"title\", \"body\") SELECT rowid, \
             \"title\", \"body\" FROM \"notes\"",
            "DROP TABLE \"notes\"",
            "ALTER TABLE \"_tablepro_rebuild_notes\" RENAME TO \"notes\"",
        ]
    );
}

#[test]
fn plan_alter_table_rebuilds_for_nullability_type_and_default() {
    let notes = table(
        "notes",
        vec![column("title", "TEXT", false), not_null(column("body", "TEXT", false))],
        "CREATE TABLE notes (title TEXT DEFAULT 'x' NOT NULL, body TEXT NOT NULL ON CONFLICT REPLACE)",
    );
    let mut notes = notes;
    notes.columns[0].info.default = ColumnDefault::Literal(Value::Text("x".to_owned()));
    notes.columns[0].info.nullable = false;

    let plan = alter(&notes, |draft| {
        draft.columns[0].default = ColumnDefault::Expression(SqlExpression::from_catalog_text("upper('y')"));
        draft.columns[0].nullable = true;
        draft.columns[1].nullable = true;
        retype(draft, "body", "VARCHAR(20)");
    });

    assert_eq!(
        sql(plan)[0],
        "CREATE TABLE \"_tablepro_rebuild_notes\" (title TEXT DEFAULT (upper('y')), body VARCHAR(20))"
    );
}

#[test]
fn rebuild_preserves_dependents_and_checks_children() {
    let orders = orders();

    let plan = alter(&orders, |draft| retype(draft, "total", "NUMERIC"));

    assert_eq!(
        checks(&plan),
        [
            ForeignKeyCheck::same_table(TableRef::unqualified("orders")),
            ForeignKeyCheck::same_table(TableRef::unqualified("lines")),
        ]
    );
    assert_eq!(
        sql(plan),
        [
            "DROP TRIGGER \"customers_cleanup\"",
            "DROP VIEW \"big_orders\"",
            "CREATE TABLE \"_tablepro_rebuild_orders\" (\n  id INTEGER PRIMARY KEY,\n  customer INTEGER NOT NULL \
             REFERENCES customers (id),\n  total NUMERIC DEFAULT 0 CHECK (total >= 0),\n  note TEXT COLLATE \
             NOCASE\n)",
            "INSERT OR ABORT INTO \"_tablepro_rebuild_orders\" (\"id\", \"customer\", \"total\", \"note\") \
             SELECT \"id\", \"customer\", \"total\", \"note\" FROM \"orders\"",
            "DROP TABLE \"orders\"",
            "ALTER TABLE \"_tablepro_rebuild_orders\" RENAME TO \"orders\"",
            "CREATE INDEX orders_by_customer ON orders (customer)",
            "CREATE TRIGGER orders_stamp AFTER INSERT ON orders BEGIN UPDATE orders SET note = 'new' WHERE id = \
             new.id; END",
            "CREATE VIEW big_orders AS SELECT id, total FROM orders WHERE total > 100",
            "CREATE TRIGGER customers_cleanup AFTER DELETE ON customers BEGIN DELETE FROM orders WHERE customer = \
             old.id; END",
        ]
    );
}

#[test]
fn rebuild_checks_cover_table_and_inbound_children() {
    let mut orders = orders();
    orders.inbound_foreign_keys = vec![
        inbound("fk_lines_0", "lines", "order_id", "id"),
        inbound("fk_lines_1", "Lines", "first_order_id", "id"),
        inbound("fk_refunds_0", "refunds", "order_id", "id"),
        inbound("fk_orders_1", "orders", "parent_id", "id"),
    ];

    let plan = alter(&orders, |draft| {
        draft.table.name = "purchases".to_owned();
        retype(draft, "total", "NUMERIC");
    });

    assert_eq!(
        checks(&plan),
        [
            ForeignKeyCheck::new(
                Some(TableRef::unqualified("orders")),
                TableRef::unqualified("purchases")
            ),
            ForeignKeyCheck::same_table(TableRef::unqualified("lines")),
            ForeignKeyCheck::same_table(TableRef::unqualified("refunds")),
        ]
    );
}

#[test]
fn rebuild_keeps_check_collate_generated_verbatim() {
    let mut generated = column("c", "INT", false);
    generated.info.is_generated = true;
    generated.attributes.generated = Some(GeneratedColumn {
        expression: SqlExpression::from_catalog_text("a * 2"),
        storage: GeneratedStorage::Stored,
    });
    let table = table(
        "m",
        vec![
            column("a", "INT", false),
            not_null(column("b", "TEXT", false)),
            generated,
        ],
        "CREATE TABLE m (a INT CHECK (a > 0) COLLATE BINARY, b TEXT COLLATE NOCASE NOT NULL, c INT GENERATED ALWAYS \
         AS (a * 2) STORED, CHECK (b <> ''))",
    );
    let permissions = dialect().column_capabilities(&table, &table.columns[2]);

    let plan = alter(&table, |draft| {
        retype(draft, "a", "BIGINT");
        draft.columns[1].nullable = true;
        retype(draft, "c", "REAL");
    });

    assert!(permissions.alter_type.is_allowed() && permissions.alter_nullability.is_allowed());
    assert_eq!(
        permissions.alter_default,
        Permission::Refused(RefusalReason::GeneratedColumn)
    );
    assert_eq!(
        sql(plan)[..2],
        [
            "CREATE TABLE \"_tablepro_rebuild_m\" (a BIGINT CHECK (a > 0) COLLATE BINARY, b TEXT COLLATE NOCASE, c \
             REAL GENERATED ALWAYS AS (a * 2) STORED, CHECK (b <> ''))",
            "INSERT OR ABORT INTO \"_tablepro_rebuild_m\" (rowid, \"a\", \"b\") SELECT rowid, \"a\", \"b\" FROM \"m\"",
        ]
    );
}

#[test]
fn rebuild_orders_views_before_renames() {
    let orders = orders();

    let statements = sql(alter(&orders, |draft| {
        draft.table.name = "purchases".to_owned();
        draft.columns[3].name = "remark".to_owned();
        retype(draft, "total", "NUMERIC");
        draft.indexes.push(index("purchases_by_remark", "remark"));
    }));

    let position = |prefix: &str| {
        statements
            .iter()
            .position(|statement| statement.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix} in {statements:#?}"))
    };
    assert!(position("CREATE VIEW big_orders") < position("ALTER TABLE \"orders\" RENAME COLUMN"));
    assert_eq!(
        statements[position("ALTER TABLE \"orders\" RENAME COLUMN")..],
        [
            "ALTER TABLE \"orders\" RENAME COLUMN \"note\" TO \"remark\"",
            "ALTER TABLE \"orders\" RENAME TO \"purchases\"",
            "CREATE INDEX \"purchases_by_remark\" ON \"purchases\" (\"remark\")",
        ]
    );
}

#[test]
fn rebuild_renames_use_temporary_names_on_collision() {
    let people = table(
        "people",
        vec![
            rowid_alias("id"),
            column("email", "TEXT", false),
            column("name", "TEXT", false),
        ],
        "CREATE TABLE people (id INTEGER PRIMARY KEY, email TEXT, name TEXT)",
    );

    let added = sql(alter(&people, |draft| {
        draft.columns[1].name = "mail".to_owned();
        retype(draft, "mail", "BLOB");
        draft.columns.push(typed("email", "TEXT"));
    }));
    let swapped = sql(alter(&people, |draft| {
        draft.columns[1].name = "name".to_owned();
        draft.columns[2].name = "email".to_owned();
        retype(draft, "name", "BLOB");
    }));

    assert_eq!(
        added[0],
        "CREATE TABLE \"_tablepro_rebuild_people\" (id INTEGER PRIMARY KEY, email BLOB, name TEXT, \
         \"__tablepro_added_1\" TEXT)"
    );
    assert_eq!(
        added[4..],
        [
            "ALTER TABLE \"people\" RENAME COLUMN \"email\" TO \"mail\"",
            "ALTER TABLE \"people\" RENAME COLUMN \"__tablepro_added_1\" TO \"email\"",
        ]
    );
    assert_eq!(
        swapped[4..],
        [
            "ALTER TABLE \"people\" RENAME COLUMN \"email\" TO \"__tablepro_rename_1\"",
            "ALTER TABLE \"people\" RENAME COLUMN \"name\" TO \"email\"",
            "ALTER TABLE \"people\" RENAME COLUMN \"__tablepro_rename_1\" TO \"name\"",
        ]
    );
}

#[test]
fn dropping_a_foreign_key_removes_it_from_the_text() {
    let mut lines = table(
        "lines",
        vec![
            not_null(column("order_id", "INTEGER", false)),
            column("sku", "TEXT", false),
        ],
        "CREATE TABLE lines (order_id INTEGER CONSTRAINT to_order REFERENCES orders (id) ON DELETE CASCADE NOT NULL, \
         sku TEXT, FOREIGN KEY (sku) REFERENCES products (sku))",
    );
    // The catalogue numbers keys from the last one declared.
    lines.foreign_keys = vec![
        foreign_key("fk_lines_0", "sku", "products", "sku"),
        ForeignKeyInfo {
            on_delete: Some(ReferentialAction::Cascade),
            ..foreign_key("fk_lines_1", "order_id", "orders", "id")
        },
    ];

    let inline = sql(alter(&lines, |draft| {
        draft.foreign_keys.remove(1);
    }));
    let constraint = sql(alter(&lines, |draft| {
        draft.foreign_keys.remove(0);
    }));

    assert_eq!(
        inline[0],
        "CREATE TABLE \"_tablepro_rebuild_lines\" (order_id INTEGER NOT NULL, sku TEXT, FOREIGN KEY (sku) REFERENCES \
         products (sku))"
    );
    assert_eq!(
        constraint[0],
        "CREATE TABLE \"_tablepro_rebuild_lines\" (order_id INTEGER CONSTRAINT to_order REFERENCES orders (id) ON \
         DELETE CASCADE NOT NULL, sku TEXT)"
    );
}

#[test]
fn adding_a_foreign_key_appends_a_table_constraint() {
    let lines = table(
        "lines",
        vec![column("order_id", "INTEGER", false), column("sku", "TEXT", false)],
        "CREATE TABLE lines (\n  order_id INTEGER,\n  sku TEXT\n)",
    );

    let plan = alter(&lines, |draft| {
        draft.foreign_keys.push(ForeignKeyInfo {
            on_update: Some(ReferentialAction::Cascade),
            ..foreign_key("lines_order", "order_id", "orders", "id")
        });
    });

    assert_eq!(
        sql(plan)[0],
        "CREATE TABLE \"_tablepro_rebuild_lines\" (\n  order_id INTEGER,\n  sku TEXT,\n  CONSTRAINT \"lines_order\" \
         FOREIGN KEY (\"order_id\") REFERENCES \"orders\" (\"id\") ON UPDATE CASCADE\n)"
    );
}

#[test]
fn primary_key_change_writes_the_key_again() {
    let tags = table(
        "tags",
        vec![column("id", "INTEGER", false), not_null(column("name", "TEXT", false))],
        "CREATE TABLE tags (id INTEGER, name TEXT NOT NULL)",
    );

    let numbered = sql(alter(&tags, |draft| {
        draft.columns[0].primary_key = true;
        draft.columns[0].nullable = false;
        draft.columns[0].auto_increment = true;
    }));
    let composite = sql(alter(&tags, |draft| {
        for column in &mut draft.columns {
            column.primary_key = true;
            column.nullable = false;
        }
    }));
    let text_key = alter(&tags, |draft| {
        draft.columns[1].primary_key = true;
        draft.columns[1].auto_increment = true;
    });

    assert_eq!(
        numbered[..2],
        [
            "CREATE TABLE \"_tablepro_rebuild_tags\" (id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, name TEXT NOT \
             NULL)",
            "INSERT OR ABORT INTO \"_tablepro_rebuild_tags\" (\"id\", \"name\") SELECT \"id\", \"name\" FROM \"tags\"",
        ]
    );
    assert_eq!(
        composite[0],
        "CREATE TABLE \"_tablepro_rebuild_tags\" (id INTEGER NOT NULL, name TEXT NOT NULL, PRIMARY KEY (\"id\", \
         \"name\"))"
    );
    assert_eq!(
        refusal(&text_key),
        Some(("name", DdlOperation::AlterAutoIncrement, &RefusalReason::NotAnInteger))
    );
}

#[test]
fn autoincrement_carries_the_sequence_through_the_rebuild() {
    let mut id = rowid_alias("id");
    id.info.nullable = true;
    let counters = table(
        "counters",
        vec![id, column("n", "INT", false)],
        "CREATE TABLE counters (id INTEGER PRIMARY KEY AUTOINCREMENT, n INT)",
    );

    let statements = sql(alter(&counters, |draft| retype(draft, "n", "TEXT")));

    assert_eq!(
        statements[2..4],
        [
            "DELETE FROM \"sqlite_sequence\" WHERE name = '_tablepro_rebuild_counters'",
            "INSERT INTO \"sqlite_sequence\" (name, seq) SELECT '_tablepro_rebuild_counters', seq FROM \
             \"sqlite_sequence\" WHERE name = 'counters' COLLATE NOCASE",
        ]
    );
}

#[test]
fn a_rebuild_that_drops_a_column_has_sqlite_check_what_it_makes_again() {
    let mut orders = orders();
    let drop_total = |draft: &mut TableDraft| {
        draft.columns.retain(|column| column.name != "total");
        retype(draft, "note", "BLOB");
    };

    let dropped = sql(alter(&orders, drop_total));
    let retyped = sql(alter(&orders, |draft| retype(draft, "note", "BLOB")));
    orders.table = TableRef::new(Some("aux".to_owned()), "orders");
    orders.inbound_foreign_keys.clear();
    let attached = sql(alter(&orders, drop_total));

    assert_eq!(
        dropped[dropped.len() - 5..],
        [
            "CREATE VIEW big_orders AS SELECT id, total FROM orders WHERE total > 100",
            "CREATE TRIGGER customers_cleanup AFTER DELETE ON customers BEGIN DELETE FROM orders WHERE customer = \
             old.id; END",
            "CREATE TABLE \"_tablepro_rebuild_orders\" (x)",
            "ALTER TABLE \"_tablepro_rebuild_orders\" RENAME TO \"_tablepro_check_orders\"",
            "DROP TABLE \"_tablepro_check_orders\"",
        ]
    );
    assert_eq!(
        attached[attached.len() - 3..],
        [
            "CREATE TABLE \"aux\".\"_tablepro_rebuild_orders\" (x)",
            "ALTER TABLE \"aux\".\"_tablepro_rebuild_orders\" RENAME TO \"_tablepro_check_orders\"",
            "DROP TABLE \"aux\".\"_tablepro_check_orders\"",
        ]
    );
    assert!(!retyped.iter().any(|statement| statement.contains("_tablepro_check_")));
}

/// Only what SQLite resolves to the column uses it: not the END of a
/// trigger body, a string, a comment, or another table's column.
#[test]
fn a_word_in_a_trigger_or_view_does_not_hold_a_dropped_column() {
    let mut events = table(
        "events",
        vec![
            rowid_alias("id"),
            column("end", "TEXT", false),
            column("note", "TEXT", false),
        ],
        "CREATE TABLE events (id INTEGER PRIMARY KEY, \"end\" TEXT UNIQUE, note TEXT UNIQUE)",
    );
    if let Some(source) = events.source.as_mut() {
        source.dependents = vec![
            object(
                SchemaObjectKind::Trigger,
                "events_log",
                "events",
                "CREATE TRIGGER events_log AFTER INSERT ON events BEGIN INSERT INTO log (note) VALUES ('end' /* \
                 end */); UPDATE log SET note = CASE WHEN new.id > 0 THEN 1 END; END",
            ),
            object(
                SchemaObjectKind::View,
                "logged",
                "logged",
                "CREATE VIEW logged AS SELECT events.id, log.note FROM events JOIN log USING (id) -- end",
            ),
        ];
    }
    let drop = |name: &'static str| move |draft: &mut TableDraft| draft.columns.retain(|column| column.name != name);

    let end = alter(&events, drop("end"));
    let note = alter(&events, drop("note"));

    assert!(end.is_ok(), "{end:?}");
    assert!(note.is_ok(), "{note:?}");
}

/// An UPDATE OF list names the columns of the trigger's own table.
#[test]
fn a_trigger_watching_a_dropped_column_holds_it() {
    let mut events = table(
        "events",
        vec![rowid_alias("id"), column("note", "TEXT", false)],
        "CREATE TABLE events (id INTEGER PRIMARY KEY, note TEXT UNIQUE)",
    );
    let watch = |name: &str, table: &str| {
        object(
            SchemaObjectKind::Trigger,
            name,
            table,
            &format!("CREATE TRIGGER {name} AFTER UPDATE OF note ON {table} BEGIN DELETE FROM events; END"),
        )
    };
    if let Some(source) = events.source.as_mut() {
        source.dependents = vec![watch("log_watch", "log")];
    }
    let drop_note = |draft: &mut TableDraft| draft.columns.retain(|column| column.name != "note");
    let elsewhere = alter(&events, drop_note);
    if let Some(source) = events.source.as_mut() {
        source.dependents.push(watch("events_watch", "events"));
    }

    let own = alter(&events, drop_note);

    assert!(elsewhere.is_ok(), "{elsewhere:?}");
    assert_eq!(
        refusal(&own),
        Some((
            "note",
            DdlOperation::DropColumn,
            &RefusalReason::ColumnInUse(vec!["events_watch".to_owned()])
        ))
    );
}

#[test]
fn a_unique_column_drops_with_its_constraint() {
    let codes = table(
        "codes",
        vec![
            column("id", "INTEGER", false),
            column("code", "TEXT", false),
            column("label", "TEXT", false),
        ],
        "CREATE TABLE codes (id INTEGER, code TEXT UNIQUE, label TEXT, UNIQUE (label))",
    );

    let own = sql(alter(&codes, |draft| {
        draft.columns.retain(|column| column.name != "code")
    }));
    let alone = sql(alter(&codes, |draft| {
        draft.columns.retain(|column| column.name != "label")
    }));
    let plain = sql(alter(&codes, |draft| {
        draft.columns.retain(|column| column.name != "id")
    }));

    assert_eq!(
        own[0],
        "CREATE TABLE \"_tablepro_rebuild_codes\" (id INTEGER, label TEXT, UNIQUE (label))"
    );
    assert_eq!(
        alone[0],
        "CREATE TABLE \"_tablepro_rebuild_codes\" (id INTEGER, code TEXT UNIQUE)"
    );
    assert_eq!(plain, ["ALTER TABLE \"codes\" DROP COLUMN \"id\""]);
}

#[test]
fn a_required_column_without_a_default_rebuilds() {
    let notes = table(
        "notes",
        vec![column("title", "TEXT", false)],
        "CREATE TABLE notes (title TEXT)",
    );
    let add = |draft: &mut TableDraft| {
        let mut required = typed("nickname", "TEXT");
        required.nullable = false;
        draft.columns.push(required);
    };

    let rebuilt = sql(alter(&notes, add));
    let unread = alter(&users(), add);

    assert_eq!(
        rebuilt[0],
        "CREATE TABLE \"_tablepro_rebuild_notes\" (title TEXT, \"nickname\" TEXT NOT NULL)"
    );
    assert_eq!(
        refusal(&unread),
        Some((
            "nickname",
            DdlOperation::AddColumn,
            &RefusalReason::UnreadableDefinition
        ))
    );
}

#[test]
fn unreadable_source_refuses_rebuild_only_operations() {
    let virtual_table = table(
        "docs",
        vec![column("body", "TEXT", false)],
        "CREATE VIRTUAL TABLE docs USING fts5(body)",
    );
    let unreadable = Permission::Refused(RefusalReason::UnreadableDefinition);

    for table in [users(), virtual_table] {
        let permissions = dialect().column_capabilities(&table, &table.columns[table.columns.len() - 1]);
        assert_eq!(permissions.alter_type, unreadable, "{}", table.table.name);
        assert_eq!(permissions.alter_nullability, unreadable);
        assert_eq!(permissions.alter_default, unreadable);
        assert_eq!(permissions.alter_primary_key, unreadable);
        assert!(permissions.rename.is_allowed() && permissions.drop.is_allowed());
    }
    let plan = alter(&users(), |draft| retype(draft, "email", "BLOB"));
    assert_eq!(
        refusal(&plan),
        Some((
            "email",
            DdlOperation::AlterColumnType,
            &RefusalReason::UnreadableDefinition
        ))
    );
    let renamed = alter(&users(), |draft| draft.columns[1].name = "mail".to_owned());
    assert_eq!(
        sql(renamed),
        ["ALTER TABLE \"users\" RENAME COLUMN \"email\" TO \"mail\""]
    );
}

#[test]
fn a_dependent_carrying_a_second_statement_is_not_replayed() {
    let mut orders = orders();
    if let Some(view) = orders
        .source
        .as_mut()
        .and_then(|source| source.dependents.iter_mut().find(|object| object.name == "big_orders"))
    {
        view.sql = "CREATE VIEW big_orders AS SELECT id FROM orders; DELETE FROM orders".to_owned();
    }

    let plan = alter(&orders, |draft| retype(draft, "total", "NUMERIC"));

    assert_eq!(plan, Err(BuildDdlError::UnreplayableDependent("big_orders".to_owned())));
}

#[test]
fn an_attached_schema_rebuilds_in_place() {
    let mut orders = orders();
    orders.table = TableRef::new(Some("aux".to_owned()), "orders");
    orders.inbound_foreign_keys.clear();

    let statements = sql(alter(&orders, |draft| retype(draft, "total", "NUMERIC")));

    assert_eq!(statements[0], "DROP TRIGGER \"aux\".\"customers_cleanup\"");
    assert_eq!(
        statements[2].split(" (").next(),
        Some("CREATE TABLE \"aux\".\"_tablepro_rebuild_orders\"")
    );
    assert_eq!(
        statements[4..7],
        [
            "DROP TABLE \"aux\".\"orders\"",
            "ALTER TABLE \"aux\".\"_tablepro_rebuild_orders\" RENAME TO \"orders\"",
            "CREATE INDEX \"aux\".orders_by_customer ON orders (customer)",
        ]
    );
    assert_eq!(
        statements[8],
        "CREATE VIEW \"aux\".big_orders AS SELECT id, total FROM orders WHERE total > 100"
    );
}

#[test]
fn a_swap_steps_aside_through_a_temporary_name() {
    let mut table = users();
    table.columns.push(column("name", "TEXT", false));

    let plan = alter(&table, |draft| {
        draft.columns[1].name = "Name".to_owned();
        draft.columns[2].name = "email".to_owned();
    });

    assert_eq!(
        sql(plan),
        [
            "ALTER TABLE \"users\" RENAME COLUMN \"email\" TO \"__tablepro_rename_1\"",
            "ALTER TABLE \"users\" RENAME COLUMN \"name\" TO \"email\"",
            "ALTER TABLE \"users\" RENAME COLUMN \"__tablepro_rename_1\" TO \"Name\"",
        ]
    );
}

/// `ALTER TABLE ... ADD COLUMN` refuses a stored generated column.
#[test]
fn a_stored_generated_column_is_added_by_a_rebuild() {
    let table = table("t", vec![rowid_alias("id")], "CREATE TABLE t (id INTEGER PRIMARY KEY)");
    let added = |storage: catalog::GeneratedStorage| {
        let mut definition = column("double", "INTEGER", false);
        definition.attributes.generated = Some(GeneratedColumn {
            expression: SqlExpression::from_catalog_text("id * 2"),
            storage,
        });
        let changes = catalog::TableChanges {
            added_columns: vec![DraftColumn::from_definition(definition)],
            ..Default::default()
        };
        dialect().plan_alter_table(&table, &changes).expect("the change plans")
    };

    assert!(added(catalog::GeneratedStorage::Stored).rebuild.is_some());
    assert!(added(catalog::GeneratedStorage::Virtual).rebuild.is_none());
}

#[test]
fn an_indexed_column_drop_drops_the_index_first() {
    let mut table = users();
    table.indexes = vec![index("by_email", "email")];

    let plan = alter(&table, |draft| {
        draft.indexes.clear();
        draft.columns.retain(|column| column.name != "email");
    });

    assert_eq!(
        sql(plan),
        ["DROP INDEX \"by_email\"", "ALTER TABLE \"users\" DROP COLUMN \"email\""]
    );
}

#[test]
fn primary_key_referenced_by_foreign_key_is_refused() {
    let mut table = users();
    // SQLite reports a reference to the primary key with a NULL
    // target, which the catalogue resolves to the key's columns.
    table.inbound_foreign_keys = vec![inbound("fk_orders_0", "orders", "user_id", "id")];

    let permissions = dialect().column_capabilities(&table, &table.columns[1]);
    let id = dialect().column_capabilities(&table, &table.columns[0]);

    assert_eq!(
        permissions.alter_primary_key,
        Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec!["fk_orders_0".to_owned()]))
    );
    assert_eq!(
        id.drop,
        Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec!["fk_orders_0".to_owned()]))
    );
}

#[test]
fn drop_of_referenced_column_is_refused() {
    let mut table = users();
    table.inbound_foreign_keys = vec![inbound("fk_orders_0", "orders", "user_email", "email")];

    let plan = alter(&table, |draft| draft.columns.retain(|column| column.name != "email"));

    assert!(
        matches!(
            plan,
            Err(BuildDdlError::Refused {
                operation: DdlOperation::DropColumn,
                reason: RefusalReason::ReferencedByForeignKeys(_),
                ..
            })
        ),
        "{plan:?}"
    );
}

#[test]
fn the_script_replays_the_stored_table_and_its_own_dependents() {
    let mut table = users();
    table.source = Some(TableSource {
        create_statement: "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT)".to_owned(),
        dependents: vec![
            object(
                SchemaObjectKind::Index,
                "by_email",
                "Users",
                "CREATE INDEX by_email ON users (email)",
            ),
            object(
                SchemaObjectKind::Index,
                "by_total",
                "orders",
                "CREATE INDEX by_total ON orders (total)",
            ),
            object(
                SchemaObjectKind::Trigger,
                "stamp",
                "users",
                "CREATE TRIGGER stamp AFTER INSERT ON users BEGIN SELECT 1; END",
            ),
            object(SchemaObjectKind::View, "v", "v", "CREATE VIEW v AS SELECT * FROM users"),
        ],
    });

    assert_eq!(
        sql(dialect().create_table_script(&table)),
        [
            "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT)",
            "CREATE INDEX by_email ON users (email)",
            "CREATE TRIGGER stamp AFTER INSERT ON users BEGIN SELECT 1; END",
        ]
    );
}

#[test]
fn foreign_keys_rebuild_and_comments_stay_refused() {
    let dialect = dialect();
    let capabilities = DdlDialect::capabilities(&dialect);

    assert!(capabilities.add_foreign_key && capabilities.drop_foreign_key);
    assert!(capabilities.alter_column_type && capabilities.alter_primary_key);
    assert!(!capabilities.column_comments);
    assert!(capabilities.partial_indexes && capabilities.expression_index_keys);
}

#[test]
fn a_rebuild_counts_what_changed_since_its_read_and_a_native_plan_does_not() {
    let orders = orders();

    let rebuild = alter(&orders, |draft| retype(draft, "total", "NUMERIC")).expect("the rebuild plans");
    let native = alter(&orders, |draft| draft.columns[3].name = "memo".to_owned()).expect("the rename plans");

    let Some(precondition) = &rebuild.precondition else {
        panic!("a rebuild without a precondition");
    };
    assert_eq!(precondition.rows, 0);
    let probe = precondition.probe.sql();
    for read in [
        "('table', '', 'CREATE TABLE orders (\n  id INTEGER PRIMARY KEY,",
        "('index', 'orders_by_customer', 'CREATE INDEX orders_by_customer ON orders (customer)')",
        "('view', 'big_orders',",
        "('trigger', 'customers_cleanup',",
        "('lines', 'order_id')",
        "name IN ('big_orders', 'customers_cleanup')",
    ] {
        assert!(probe.contains(read), "{read} is not in {probe}");
    }
    assert!(rebuild.into_steps()[0].guard.probe().is_some());
    assert_eq!(native.precondition, None);
}

#[test]
fn a_constraint_removed_after_a_line_comment_keeps_the_comment_on_its_line() {
    let kept = table(
        "kept",
        vec![
            rowid_alias("id"),
            not_null(column("a", "TEXT", false)),
            column("b", "TEXT", false),
        ],
        "CREATE TABLE kept (id INTEGER PRIMARY KEY, a TEXT -- note\n NOT NULL, b TEXT)",
    );

    let statements = sql(alter(&kept, |draft| {
        draft.columns[1].nullable = true;
        draft.columns[1].default = ColumnDefault::Literal(Value::Text("dflt".to_owned()));
    }));

    assert_eq!(
        statements[0],
        "CREATE TABLE \"_tablepro_rebuild_kept\" (id INTEGER PRIMARY KEY, a TEXT -- note\n DEFAULT 'dflt', b TEXT)"
    );
}

#[test]
fn numbering_stays_on_while_the_column_is_the_rowid() {
    let counters = table(
        "counters",
        vec![rowid_alias("id"), column("n", "INT", false)],
        "CREATE TABLE counters (id INTEGER PRIMARY KEY AUTOINCREMENT, n INT)",
    );

    let off = alter(&counters, |draft| draft.columns[0].auto_increment = false);
    let retyped_off = sql(alter(&counters, |draft| {
        retype(draft, "id", "BIGINT");
        draft.columns[0].auto_increment = false;
    }));
    let retyped = alter(&counters, |draft| retype(draft, "id", "BIGINT"));

    assert_eq!(
        refusal(&off),
        Some(("id", DdlOperation::AlterAutoIncrement, &RefusalReason::AlwaysNumbered))
    );
    assert_eq!(
        retyped_off[0],
        "CREATE TABLE \"_tablepro_rebuild_counters\" (id BIGINT, n INT, PRIMARY KEY (\"id\"))"
    );
    assert!(
        retyped_off
            .iter()
            .all(|statement| !statement.contains("sqlite_sequence"))
    );
    assert_eq!(
        refusal(&retyped),
        Some(("id", DdlOperation::AlterColumnType, &RefusalReason::NotAnInteger))
    );
}

#[test]
fn a_descending_integer_key_keeps_its_rows_rowids() {
    let descending = table(
        "t",
        vec![column("id", "INTEGER", true), column("v", "TEXT", false)],
        "CREATE TABLE t (id INTEGER PRIMARY KEY DESC, v TEXT)",
    );
    let table_key = table(
        "t",
        vec![column("id", "INTEGER", true), column("v", "TEXT", false)],
        "CREATE TABLE t (id INTEGER, v TEXT, PRIMARY KEY (id DESC))",
    );

    let kept = sql(alter(&descending, |draft| retype(draft, "v", "BLOB")));
    let alias = sql(alter(&table_key, |draft| retype(draft, "v", "BLOB")));

    assert_eq!(
        kept[1],
        "INSERT OR ABORT INTO \"_tablepro_rebuild_t\" (rowid, \"id\", \"v\") SELECT rowid, \"id\", \"v\" FROM \"t\""
    );
    assert_eq!(
        alias[1],
        "INSERT OR ABORT INTO \"_tablepro_rebuild_t\" (\"id\", \"v\") SELECT \"id\", \"v\" FROM \"t\""
    );
}

#[test]
fn a_column_that_becomes_the_rowid_renumbers_the_rows() {
    let loose = table(
        "kept",
        vec![
            not_null(column("id", "INTEGER", false)),
            column("parent", "INTEGER", false),
        ],
        "CREATE TABLE kept (id INTEGER NOT NULL, parent INTEGER)",
    );

    let keyed = alter(&loose, |draft| draft.columns[0].primary_key = true);
    let retyped = alter(&orders(), |draft| retype(draft, "total", "NUMERIC"));
    let copied = alter(&loose, |draft| retype(draft, "parent", "TEXT"));

    assert_eq!(
        checks(&keyed)[0],
        ForeignKeyCheck::same_table(TableRef::unqualified("kept")).renumbered()
    );
    assert!(!checks(&retyped)[0].rowids_renumbered);
    assert!(!checks(&copied)[0].rowids_renumbered);
}

#[test]
fn a_trigger_elsewhere_naming_its_own_row_does_not_hold_a_dropped_column() {
    let mut kept = table(
        "kept",
        vec![
            rowid_alias("id"),
            column("status", "TEXT", false),
            column("note", "TEXT", false),
        ],
        "CREATE TABLE kept (id INTEGER PRIMARY KEY, status TEXT UNIQUE, note TEXT)",
    );
    let own_row = object(
        SchemaObjectKind::Trigger,
        "others_sync",
        "others",
        "CREATE TRIGGER others_sync AFTER UPDATE ON others WHEN new.status = 'done' BEGIN UPDATE kept SET note = \
         OLD.\"STATUS\" WHERE id = new.id; END",
    );
    let writes = object(
        SchemaObjectKind::Trigger,
        "others_copy",
        "others",
        "CREATE TRIGGER others_copy AFTER INSERT ON others BEGIN UPDATE kept SET status = new.status; END",
    );
    let drop_status = |draft: &mut TableDraft| draft.columns.retain(|column| column.name != "status");
    if let Some(source) = kept.source.as_mut() {
        source.dependents = vec![own_row.clone()];
    }
    let allowed = sql(alter(&kept, drop_status));
    if let Some(source) = kept.source.as_mut() {
        source.dependents = vec![own_row, writes];
    }

    let refused = alter(&kept, drop_status);

    assert_eq!(
        allowed[1],
        "CREATE TABLE \"_tablepro_rebuild_kept\" (id INTEGER PRIMARY KEY, note TEXT)"
    );
    assert_eq!(
        refusal(&refused),
        Some((
            "status",
            DdlOperation::DropColumn,
            &RefusalReason::ColumnInUse(vec!["others_copy".to_owned()])
        ))
    );
}

/// SQLite's own DROP COLUMN keeps a trigger that lists the column, to
/// fail when it fires.
#[test]
fn a_native_drop_of_a_column_a_trigger_lists_is_refused() {
    let mut kept = table(
        "kept",
        vec![
            rowid_alias("id"),
            column("status", "TEXT", false),
            column("note", "TEXT", false),
        ],
        "CREATE TABLE kept (id INTEGER PRIMARY KEY, status TEXT, note TEXT)",
    );
    let drop_status = |draft: &mut TableDraft| draft.columns.retain(|column| column.name != "status");
    let set_dependents = |kept: &mut TableDefinition, dependents: Vec<SchemaObjectSource>| {
        if let Some(source) = kept.source.as_mut() {
            source.dependents = dependents;
        }
    };
    let others_own = object(
        SchemaObjectKind::Trigger,
        "others_own",
        "others",
        "CREATE TRIGGER others_own AFTER UPDATE OF status ON others BEGIN UPDATE kept SET note = new.status; END",
    );
    set_dependents(&mut kept, vec![others_own.clone()]);
    let allowed = sql(alter(&kept, drop_status));
    let listers = [
        (
            "others_set",
            "others",
            "AFTER INSERT ON others BEGIN UPDATE kept SET status = new.status; END",
        ),
        (
            "others_add",
            "others",
            "AFTER INSERT ON others BEGIN INSERT INTO kept (status) VALUES (new.status); END",
        ),
        (
            "kept_watch",
            "kept",
            "AFTER UPDATE OF status ON kept BEGIN SELECT 1; END",
        ),
    ];

    for (name, owner, body) in listers {
        let lister = object(
            SchemaObjectKind::Trigger,
            name,
            owner,
            &format!("CREATE TRIGGER {name} {body}"),
        );
        set_dependents(&mut kept, vec![others_own.clone(), lister]);

        assert_eq!(
            refusal(&alter(&kept, drop_status)),
            Some((
                "status",
                DdlOperation::DropColumn,
                &RefusalReason::ColumnInUse(vec![name.to_owned()])
            )),
            "{name}"
        );
    }
    assert_eq!(allowed, ["ALTER TABLE \"kept\" DROP COLUMN \"status\""]);
}

/// A trigger elsewhere inserting into the table without a column list
/// holds every column of it, in the native plan and in the rebuild.
#[test]
fn a_trigger_inserting_by_position_refuses_an_add_or_a_drop() {
    let mut orders = orders();
    if let Some(source) = orders.source.as_mut() {
        source.dependents.push(object(
            SchemaObjectKind::Trigger,
            "customers_copy",
            "customers",
            "CREATE TRIGGER customers_copy AFTER INSERT ON customers BEGIN INSERT INTO orders SELECT NULL, new.id, \
             0, ''; END",
        ));
    }
    let refused = |column: &str, operation| {
        Some((
            column.to_owned(),
            operation,
            RefusalReason::InsertedByPosition(vec!["customers_copy".to_owned()]),
        ))
    };
    let owned = |plan: Result<DdlPlan, BuildDdlError>| {
        refusal(&plan).map(|(column, operation, reason)| (column.to_owned(), operation, reason.clone()))
    };

    let native_drop = alter(&orders, |draft| draft.columns.retain(|column| column.name != "note"));
    let rebuild_drop = alter(&orders, |draft| {
        draft.columns.retain(|column| column.name != "note");
        retype(draft, "total", "NUMERIC");
    });
    let added = alter(&orders, |draft| draft.columns.push(typed("extra", "TEXT")));
    let retyped = alter(&orders, |draft| retype(draft, "total", "NUMERIC"));

    assert_eq!(owned(native_drop), refused("note", DdlOperation::DropColumn));
    assert_eq!(owned(rebuild_drop), refused("note", DdlOperation::DropColumn));
    assert_eq!(owned(added), refused("extra", DdlOperation::AddColumn));
    assert!(retyped.is_ok(), "{retyped:?}");
}

#[test]
fn an_unreadable_table_offers_no_foreign_key_or_key_change() {
    let virtual_table = table(
        "docs",
        vec![column("body", "TEXT", false)],
        "CREATE VIRTUAL TABLE docs USING fts5(body)",
    );
    let dialect = dialect();

    let unreadable = dialect.table_capabilities(&virtual_table);
    let readable = dialect.table_capabilities(&orders());

    assert!(!unreadable.add_foreign_key && !unreadable.drop_foreign_key && !unreadable.alter_primary_key);
    assert!(unreadable.add_column && unreadable.create_index && unreadable.rename_column);
    assert_eq!(readable, *DdlDialect::capabilities(&dialect));
}

#[test]
fn the_cached_read_is_checked_against_each_table_asked_about() {
    let notes = table(
        "notes",
        vec![column("title", "TEXT", false)],
        "CREATE TABLE notes (title TEXT)",
    );
    let mut renamed = notes.clone();
    renamed.columns[0].info.name = "heading".to_owned();
    let mut rewritten = notes.clone();
    if let Some(source) = rewritten.source.as_mut() {
        source.create_statement = "CREATE TABLE notes (title TEXT".to_owned();
    }
    let dialect = dialect();
    let alter_type = |table: &TableDefinition| dialect.column_capabilities(table, &table.columns[0]).alter_type;
    let unreadable = Permission::Refused(RefusalReason::UnreadableDefinition);

    assert_eq!(alter_type(&notes), Permission::Allowed);
    assert_eq!(
        alter_type(&renamed),
        unreadable,
        "the same text checked against other columns"
    );
    assert_eq!(alter_type(&rewritten), unreadable, "other text read again");
    assert_eq!(alter_type(&notes), Permission::Allowed);
}

#[test]
fn every_type_suggestion_parses() {
    let dialect = dialect();

    for suggestion in dialect.type_suggestions() {
        assert!(dialect.parse_type(suggestion).is_ok(), "{suggestion}");
    }
    assert!(dialect.parse_type(dialect.default_column_type()).is_ok());
}

#[test]
fn a_rebuild_names_what_it_drops_and_makes_again() {
    let orders = orders();
    let loose = table(
        "kept",
        vec![
            not_null(column("id", "INTEGER", false)),
            column("parent", "INTEGER", false),
        ],
        "CREATE TABLE kept (id INTEGER NOT NULL, parent INTEGER)",
    );
    let recreated = |kind, name: &str| RecreatedObject {
        kind,
        name: name.to_owned(),
    };

    let retyped = alter(&orders, |draft| {
        retype(draft, "total", "NUMERIC");
        draft.indexes.clear();
    })
    .expect("the rebuild plans");
    let keyed = alter(&loose, |draft| draft.columns[0].primary_key = true).expect("the rebuild plans");
    let native = alter(&orders, |draft| draft.columns[3].name = "memo".to_owned()).expect("the rename plans");

    let script = retyped.rebuild.clone().expect("a rebuild").script;
    assert_eq!(
        retyped.rebuild,
        Some(TableRebuild {
            recreated: vec![
                recreated(SchemaObjectKind::Trigger, "orders_stamp"),
                recreated(SchemaObjectKind::View, "big_orders"),
                recreated(SchemaObjectKind::Trigger, "customers_cleanup"),
            ],
            renumbers_rowids: false,
            numbered_column: None,
            script,
        })
    );
    assert!(keyed.rebuild.is_some_and(|rebuild| rebuild.renumbers_rowids));
    assert_eq!(native.rebuild, None);
}

#[test]
fn a_truncate_is_a_delete_of_every_row() {
    let qualified = TableRef::new(Some("main".to_owned()), "or\"ders");

    let plan = dialect()
        .plan_truncate_table(&qualified, &TruncateTableOptions::default())
        .expect("a plan");
    let bare = dialect()
        .plan_truncate_table(&TableRef::unqualified("orders"), &TruncateTableOptions::default())
        .expect("a plan");

    assert_eq!(plan.sql(), ["DELETE FROM \"main\".\"or\"\"ders\""]);
    assert_eq!(bare.sql(), ["DELETE FROM \"orders\""]);
    assert_eq!(plan.foreign_keys, ForeignKeyMode::Enforced);
    let Some(precondition) = &plan.precondition else {
        panic!("a truncate without the inbound keys probe");
    };
    assert_eq!(precondition.rows, 0);
    let probe = precondition.probe.sql();
    for read in [
        "FROM \"main\".\"sqlite_schema\" m, pragma_foreign_key_list(m.name, 'main') f",
        "f.\"table\" = 'or\"ders' COLLATE NOCASE",
        "m.name <> 'or\"ders' COLLATE NOCASE",
    ] {
        assert!(probe.contains(read), "{read} is not in {probe}");
    }
    assert!(plan.clone().into_steps()[0].guard.probe().is_some());
    let restart = TruncateTableOptions {
        restart_identity: true,
        ..TruncateTableOptions::default()
    };
    assert_eq!(
        dialect().plan_truncate_table(&qualified, &restart),
        Err(BuildDdlError::Unsupported(DdlOperation::TruncateRestartIdentity))
    );
    let cascade = TruncateTableOptions {
        cascade: true,
        ..TruncateTableOptions::default()
    };
    assert_eq!(
        dialect().plan_truncate_table(&qualified, &cascade),
        Err(BuildDdlError::Unsupported(DdlOperation::TruncateTableCascade))
    );
}

/// The sidebar offers what the capabilities say, so each one has to
/// plan, with every option it offers, and nothing else may.
#[test]
fn every_offered_catalog_operation_plans_and_no_other() {
    let dialect = dialect();
    let offered = catalog::catalog_capabilities(&dialect);
    let table = TableRef::new(Some("main".to_owned()), "orders");
    let truncate = TruncateTableOptions {
        cascade: offered.truncate_cascade,
        restart_identity: offered.truncate_restart_identity,
        cluster: None,
    };
    let schema = SchemaDraft {
        name: "sales".to_owned(),
        owner: None,
    };

    assert!(offered.truncate_table && offered.truncate_refused_when_referenced);
    assert!(catalog::plan_truncate_table(&dialect, &table, &truncate).is_ok());
    assert!(!offered.create_schema && !offered.drop_schema);
    assert!(!offered.create_database && !offered.drop_database);
    assert_eq!(
        catalog::plan_create_schema(&dialect, &schema),
        Err(BuildDdlError::Unsupported(DdlOperation::CreateSchema))
    );
    assert_eq!(
        catalog::plan_drop_schema(&dialect, "sales", DropSchemaOptions::default()),
        Err(BuildDdlError::Unsupported(DdlOperation::DropSchema))
    );
    assert_eq!(
        catalog::plan_create_database(&dialect, &DatabaseDraft::named("sales")),
        Err(BuildDdlError::Unsupported(DdlOperation::CreateDatabase))
    );
    assert_eq!(
        catalog::plan_drop_database(&dialect, "sales", &DropDatabaseOptions::default()),
        Err(BuildDdlError::Unsupported(DdlOperation::DropDatabase))
    );
}

/// D1 refuses a count that reads the keys of its own tables.
#[test]
fn a_drop_or_a_truncate_on_d1_counts_the_keys_of_the_users_tables() {
    let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));
    let orders = TableRef::unqualified("orders");
    let probes = |dialect: &SqliteDialect| {
        [
            dialect.plan_drop_table(&orders, DropTableOptions::default()),
            dialect.plan_truncate_table(&orders, &TruncateTableOptions::default()),
        ]
        .map(|plan| plan.unwrap().precondition.unwrap().probe.sql().to_owned())
    };

    let left_out = " AND m.name NOT LIKE '!_cf!_%' ESCAPE '!'";
    assert!(probes(&d1).iter().all(|probe| probe.contains(left_out)));
    assert!(probes(&dialect()).iter().all(|probe| !probe.contains("_cf")));
}

#[test]
fn d1_offers_and_plans_no_rebuild() {
    let (orders, d1) = (orders(), SqliteDialect::d1(SqliteVersion::new(3, 46, 0)));
    let mut retyped = TableDraft::from_definition(&orders);
    retype(&mut retyped, "note", "BLOB");
    let mut renamed = TableDraft::from_definition(&orders);
    renamed.columns[3].name = "memo".to_owned();
    let plan = |draft: &TableDraft| d1.plan_alter_table(&orders, &diff_table(&orders, draft));

    assert_eq!(
        refusal(&plan(&retyped)),
        Some(("note", DdlOperation::AlterColumnType, &RefusalReason::EngineUnsupported))
    );
    assert!(plan(&renamed).is_ok_and(|plan| plan.rebuild.is_none()));
    assert_eq!(
        d1.column_capabilities(&orders, &orders.columns[3]).alter_type,
        Permission::Refused(RefusalReason::EngineUnsupported)
    );
    assert!(!d1.table_capabilities(&orders).add_foreign_key);
    assert_eq!(d1.script_guard(), ScriptGuard::StatementsAlone);
}
