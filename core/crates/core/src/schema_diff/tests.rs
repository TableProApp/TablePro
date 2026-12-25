use super::*;
use crate::column::{
    CatalogType, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, SqlExpression,
    SqlTypeExpr, TextLength,
};
use crate::ddl::{
    BuildDdlError, ColumnAttributes, ColumnDefinition, DdlCapabilities, DdlDialect, DdlOperation, DdlPlan,
    DestructiveChange, DropTableOptions, PrimaryKeyConstraint, ReferentialAction, TableChanges, TableDefinition,
    TableDraft, ddl_sql,
};
use crate::dialect::{
    BindError, BindTarget, DialectCapabilities, KeysetDirection, LiteralError, Placeholder, SqlDialect, TestDialect,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{EngineRowId, EngineRowIdPart, IndexInfo, IndexKey, TableRef};
use crate::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use crate::value::Value;

#[derive(Debug)]
struct StubSqlDialect {
    inner: TestDialect,
    backticks: bool,
}

impl StubSqlDialect {
    fn new(grammar: SqlGrammar, backticks: bool) -> Self {
        Self {
            inner: TestDialect::exact().parsing_as(grammar),
            backticks,
        }
    }
}

impl SqlDialect for StubSqlDialect {
    fn capabilities(&self) -> DialectCapabilities {
        self.inner.capabilities()
    }

    fn grammar(&self) -> SqlGrammar {
        self.inner.grammar()
    }

    fn quote_identifier(&self, name: &str) -> String {
        if self.backticks {
            format!("`{}`", name.replace('`', "``"))
        } else {
            self.inner.quote_identifier(name)
        }
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        self.inner.placeholder(ordinal, value, target)
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        self.inner.literal(value, column)
    }

    fn escape_like_text(&self, text: &str) -> String {
        self.inner.escape_like_text(text)
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        self.inner.row_window(order_by, limit, offset)
    }

    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        self.inner.row_value_after(key_sql, markers, direction)
    }

    fn engine_row_id(&self, id: EngineRowId) -> Option<String> {
        self.inner.engine_row_id(id)
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        self.inner.engine_row_id_column(part)
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        self.inner.parse_type(text)
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        self.inner.parse_expression(text)
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        self.inner.history_recording(sql)
    }
}

/// Stub `DdlDialect` used here because `tablepro-core` cannot depend on driver crates.
#[derive(Debug)]
struct StubDdlDialect {
    capabilities: DdlCapabilities,
    sql: StubSqlDialect,
}

impl StubDdlDialect {
    fn pg_like() -> Self {
        Self {
            capabilities: full_capabilities(),
            sql: StubSqlDialect::new(SqlGrammar::PostgreSql, false),
        }
    }

    fn mysql_like() -> Self {
        Self {
            capabilities: full_capabilities(),
            sql: StubSqlDialect::new(SqlGrammar::MySql, true),
        }
    }

    fn sqlite_like() -> Self {
        Self {
            capabilities: DdlCapabilities {
                create_table: true,
                add_column: true,
                create_index: true,
                drop_index: true,
                ..DdlCapabilities::default()
            },
            sql: StubSqlDialect::new(SqlGrammar::Sqlite, false),
        }
    }
}

impl DdlDialect for StubDdlDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        &self.capabilities
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        &self.sql
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        &["integer", "text"]
    }

    fn default_column_type(&self) -> &'static str {
        "text"
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        draft.check_create(self)?;
        let cols: Vec<String> = draft
            .columns
            .iter()
            .map(|col| format!("{} {}", self.sql.quote_identifier(&col.name), col.column_type.text()))
            .collect();
        let mut items = cols;
        for fk in &draft.foreign_keys {
            items.push(ddl_sql::foreign_key_sql(&self.sql, &draft.table, fk));
        }
        let mut stmts = vec![format!(
            "CREATE TABLE {} ({})",
            self.sql.qualify(&draft.table),
            items.join(", ")
        )];
        for index in draft.indexes.iter().filter(|index| !index.primary) {
            stmts.push(ddl_sql::create_index_sql(&self.sql, &draft.table, index));
        }
        Ok(DdlPlan::from_sql(stmts))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        changes.check(self, original)?;
        let table = self.sql.qualify(&original.table);
        let mut stmts = Vec::new();
        for fk in &changes.dropped_foreign_keys {
            stmts.push(format!(
                "ALTER TABLE {table} DROP CONSTRAINT {}",
                self.sql.quote_identifier(&fk.name)
            ));
        }
        for index in &changes.dropped_indexes {
            stmts.push(format!("DROP INDEX {}", self.sql.quote_identifier(&index.name)));
        }
        for column in &changes.dropped_columns {
            stmts.push(format!(
                "ALTER TABLE {table} DROP COLUMN {}",
                self.sql.quote_identifier(column.name())
            ));
        }
        for alteration in &changes.altered_columns {
            stmts.push(format!(
                "ALTER TABLE {table} ALTER COLUMN {} {}",
                self.sql.quote_identifier(alteration.original.name()),
                alteration.draft.column_type.text()
            ));
        }
        for column in &changes.added_columns {
            stmts.push(format!(
                "ALTER TABLE {table} ADD COLUMN {} {}",
                self.sql.quote_identifier(&column.name),
                column.column_type.text()
            ));
        }
        for index in &changes.added_indexes {
            stmts.push(ddl_sql::create_index_sql(&self.sql, &original.table, index));
        }
        for fk in &changes.added_foreign_keys {
            stmts.push(format!(
                "ALTER TABLE {table} ADD {}",
                ddl_sql::foreign_key_sql(&self.sql, &original.table, fk)
            ));
        }
        DdlPlan::for_changes(changes, stmts)
    }

    fn plan_drop_table(&self, table: &TableRef, options: DropTableOptions) -> Result<DdlPlan, BuildDdlError> {
        if options.cascade && !self.capabilities.drop_table_cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropTableCascade));
        }
        Ok(DdlPlan::from_sql([format!("DROP TABLE {}", self.sql.qualify(table))]))
    }
}

fn full_capabilities() -> DdlCapabilities {
    DdlCapabilities {
        create_table: true,
        rename_table: true,
        add_column: true,
        drop_column: true,
        rename_column: true,
        alter_column_type: true,
        alter_column_nullability: true,
        alter_column_default: true,
        alter_primary_key: true,
        alter_auto_increment: true,
        auto_increment_outside_primary_key: true,
        create_index: true,
        drop_index: true,
        expression_index_keys: true,
        descending_index_keys: true,
        partial_indexes: true,
        add_foreign_key: true,
        drop_foreign_key: true,
        column_comments: true,
        drop_table_cascade: true,
        column_defaults: true,
        required_columns: true,
        declared_column_order: true,
        column_collations: true,
        table_options: true,
    }
}

fn catalog_type(declaration: &str, kind: ColumnKind) -> ColumnType {
    ColumnType {
        name: declaration.to_owned(),
        kind,
        catalog: Some(CatalogType {
            declaration: SqlTypeExpr::from_catalog_text(declaration),
            cast_target: SqlTypeExpr::from_catalog_text(declaration),
        }),
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

fn int_type() -> ColumnType {
    catalog_type(
        "integer",
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W32,
            signed: true,
        }),
    )
}

fn text_type() -> ColumnType {
    catalog_type(
        "text",
        ColumnKind::Text {
            length: TextLength::Unbounded,
        },
    )
}

fn bigint_type() -> ColumnType {
    catalog_type(
        "bigint",
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }),
    )
}

fn column(name: &str, column_type: ColumnType, nullable: bool, primary_key: bool) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type,
            nullable,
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

fn index(name: &str, columns: &[&str], unique: bool, definition: Option<&str>) -> IndexInfo {
    IndexInfo {
        name: name.to_owned(),
        keys: columns
            .iter()
            .map(|col| IndexKey::Column {
                name: (*col).to_owned(),
                descending: false,
            })
            .collect(),
        unique,
        primary: false,
        predicate: None,
        definition: definition.map(str::to_owned),
    }
}

fn fk(name: &str, col: &str, ref_schema: Option<&str>, ref_table: &str, ref_col: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: vec![col.to_owned()],
        ref_schema: ref_schema.map(str::to_owned),
        ref_table: ref_table.to_owned(),
        ref_columns: vec![ref_col.to_owned()],
        on_delete: Some(ReferentialAction::Cascade),
        on_update: Some(ReferentialAction::NoAction),
    }
}

fn table(
    schema: Option<&str>,
    name: &str,
    columns: Vec<ColumnDefinition>,
    indexes: Vec<IndexInfo>,
    foreign_keys: Vec<ForeignKeyInfo>,
) -> TableDefinition {
    let pk_cols: Vec<String> = columns
        .iter()
        .filter(|col| col.info.primary_key)
        .map(|col| col.name().to_owned())
        .collect();
    let primary_key = (!pk_cols.is_empty()).then_some(PrimaryKeyConstraint {
        name: Some(format!("{name}_pkey")),
        columns: pk_cols,
    });
    TableDefinition {
        table: TableRef::new(schema.map(str::to_owned), name),
        columns,
        primary_key,
        indexes,
        foreign_keys,
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
    }
}

#[test]
fn column_add_drop_and_alter_are_detected_and_planned() {
    let src = vec![table(
        Some("public"),
        "users",
        vec![
            column("id", bigint_type(), false, true),
            column("email", text_type(), false, false),
            column("bio", text_type(), true, false),
        ],
        Vec::new(),
        Vec::new(),
    )];
    let tgt = vec![table(
        Some("public"),
        "users",
        vec![
            column("id", int_type(), false, true),
            column("email", text_type(), true, false),
            column("legacy", text_type(), true, false),
        ],
        Vec::new(),
        Vec::new(),
    )];

    let options = SchemaDiffOptions::new("public", "public");
    let diff = diff_schemas(&src, &tgt, &[], &[], &options);
    assert!(diff.has_changes());
    let users = &diff.tables[0];
    assert_eq!(users.status, TableDiffStatus::Differs);
    let changes = users.changes.as_ref().expect("changes present");
    assert_eq!(changes.added_columns.len(), 1);
    assert_eq!(changes.added_columns[0].name, "bio");
    assert_eq!(changes.dropped_columns.len(), 1);
    assert_eq!(changes.dropped_columns[0].name(), "legacy");
    assert_eq!(changes.altered_columns.len(), 2);
    assert!(
        changes
            .altered_columns
            .iter()
            .any(|a| a.original.name() == "id" && a.changed.column_type)
    );
    assert!(
        changes
            .altered_columns
            .iter()
            .any(|a| a.original.name() == "email" && a.changed.nullability)
    );

    let plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::pg_like(), "public");
    assert!(plan.requires_confirmation);
    assert!(!plan.has_refusals());
    assert!(plan.destructive.iter().any(|item| matches!(
        &item.change,
        DestructiveChange::DropColumn { column } if column == "legacy"
    )));
    assert!(plan.destructive.iter().any(|item| matches!(
        &item.change,
        DestructiveChange::ChangeColumnType { column, .. } if column == "id"
    )));
    assert!(plan.destructive.iter().any(|item| matches!(
        &item.change,
        DestructiveChange::SetNotNull { column } if column == "email"
    )));
    assert!(
        plan.sql
            .contains("ALTER TABLE \"public\".\"users\" DROP COLUMN \"legacy\";")
    );
    assert!(
        plan.sql
            .contains("ALTER TABLE \"public\".\"users\" ADD COLUMN \"bio\" text;")
    );
}

#[test]
fn indexes_match_structurally_and_ignore_definition_formatting() {
    let mut src_partial = index(
        "idx_email_src",
        &["email"],
        true,
        Some("CREATE UNIQUE INDEX idx_email_src ON public.users USING btree (email)"),
    );
    src_partial.predicate = Some("deleted_at IS NULL".to_owned());
    let mut tgt_partial = index(
        "idx_email_tgt",
        &["email"],
        true,
        Some("CREATE UNIQUE INDEX  idx_email_tgt  ON  public.users(email)  WHERE  deleted_at  IS  NULL"),
    );
    tgt_partial.predicate = Some("deleted_at   IS   NULL".to_owned());

    let src = vec![table(
        Some("public"),
        "users",
        vec![
            column("id", int_type(), false, true),
            column("email", text_type(), false, false),
        ],
        vec![
            index(
                "idx_same",
                &["id"],
                false,
                Some("CREATE INDEX idx_same ON public.users USING btree (id)"),
            ),
            src_partial,
            index("idx_new", &["id", "email"], false, None),
        ],
        Vec::new(),
    )];
    let tgt = vec![table(
        Some("public"),
        "users",
        vec![
            column("id", int_type(), false, true),
            column("email", text_type(), false, false),
        ],
        vec![
            index(
                "idx_same",
                &["id"],
                false,
                Some("CREATE INDEX idx_same ON public.users (id)"),
            ),
            tgt_partial,
            index("idx_old", &["email"], false, None),
        ],
        Vec::new(),
    )];

    let diff = diff_schemas(&src, &tgt, &[], &[], &SchemaDiffOptions::new("public", "public"));
    let users = &diff.tables[0];
    let changes = users.changes.as_ref().expect("index add/drop expected");
    assert_eq!(
        changes
            .added_indexes
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["idx_new"]
    );
    assert_eq!(
        changes
            .dropped_indexes
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["idx_old"]
    );
    assert_eq!(
        users.notes,
        vec!["Index idx_email_src matches idx_email_tgt on the target; names differ."]
    );

    let mysql_plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::mysql_like(), "public");
    assert!(mysql_plan.sql.contains("DROP INDEX `idx_old`;"));
    assert!(
        mysql_plan
            .sql
            .contains("CREATE INDEX `idx_new` ON `public`.`users` (`id`, `email`);")
    );
}

#[test]
fn cross_schema_foreign_keys_normalize_ref_schema() {
    let src = vec![table(
        Some("staging"),
        "orders",
        vec![
            column("id", int_type(), false, true),
            column("user_id", int_type(), false, false),
        ],
        Vec::new(),
        vec![
            fk("orders_user_src_fk", "user_id", Some("staging"), "users", "id"),
            fk("orders_org_fk", "user_id", None, "orgs", "id"),
        ],
    )];
    let tgt = vec![table(
        Some("production"),
        "orders",
        vec![
            column("id", int_type(), false, true),
            column("user_id", int_type(), false, false),
        ],
        Vec::new(),
        vec![fk("orders_user_prod_fk", "user_id", Some("production"), "users", "id")],
    )];

    let options = SchemaDiffOptions::new("staging", "production");
    let diff = diff_schemas(&src, &tgt, &[], &[], &options);
    let orders = &diff.tables[0];
    let changes = orders.changes.as_ref().expect("new org fk expected");
    assert!(changes.dropped_foreign_keys.is_empty());
    assert_eq!(changes.added_foreign_keys.len(), 1);
    assert_eq!(changes.added_foreign_keys[0].ref_schema.as_deref(), Some("production"));
    assert_eq!(
        orders.notes,
        vec!["Foreign key orders_user_src_fk matches orders_user_prod_fk on the target; names differ."]
    );

    let plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::pg_like(), "production");
    assert!(
        plan.sql
            .contains("REFERENCES \"production\".\"orgs\" (\"id\") ON DELETE CASCADE")
    );
    assert!(!plan.sql.contains("staging"));
}

#[test]
fn ordered_primary_key_difference_is_reported() {
    let mut src_table = table(
        Some("public"),
        "memberships",
        vec![
            column("org_id", int_type(), false, true),
            column("user_id", int_type(), false, true),
        ],
        Vec::new(),
        Vec::new(),
    );
    src_table.primary_key = Some(PrimaryKeyConstraint {
        name: Some("memberships_pkey".to_owned()),
        columns: vec!["user_id".to_owned(), "org_id".to_owned()],
    });
    let mut tgt_table = src_table.clone();
    tgt_table.primary_key = Some(PrimaryKeyConstraint {
        name: Some("memberships_pkey".to_owned()),
        columns: vec!["org_id".to_owned(), "user_id".to_owned()],
    });

    let diff = diff_schemas(
        &[src_table],
        &[tgt_table],
        &[],
        &[],
        &SchemaDiffOptions::new("public", "public"),
    );
    assert!(diff.has_changes());
    let pk = diff.tables[0]
        .changes
        .as_ref()
        .and_then(|changes| changes.primary_key.as_ref())
        .expect("reordered primary key should be reported");
    let expected_from = ["org_id", "user_id"];
    let actual_from = pk
        .from
        .as_ref()
        .map(|k| k.columns.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(actual_from.as_deref(), Some(expected_from.as_slice()));
    assert_eq!(pk.to, ["user_id", "org_id"]);
}

#[test]
fn fk_topological_ordering_creates_parents_first_and_drops_children_first() {
    let src = vec![
        table(
            Some("public"),
            "order_items",
            vec![
                column("id", int_type(), false, true),
                column("order_id", int_type(), false, false),
            ],
            Vec::new(),
            vec![fk("items_order_fk", "order_id", Some("public"), "orders", "id")],
        ),
        table(
            Some("public"),
            "orders",
            vec![
                column("id", int_type(), false, true),
                column("customer_id", int_type(), false, false),
            ],
            Vec::new(),
            vec![fk(
                "orders_customer_fk",
                "customer_id",
                Some("public"),
                "customers",
                "id",
            )],
        ),
        table(
            Some("public"),
            "customers",
            vec![
                column("id", int_type(), false, true),
                column("referrer_id", int_type(), true, false),
            ],
            Vec::new(),
            vec![fk(
                "customers_self_fk",
                "referrer_id",
                Some("public"),
                "customers",
                "id",
            )],
        ),
    ];
    let tgt = vec![
        table(
            Some("public"),
            "old_parent",
            vec![column("id", int_type(), false, true)],
            Vec::new(),
            Vec::new(),
        ),
        table(
            Some("public"),
            "old_child",
            vec![
                column("id", int_type(), false, true),
                column("parent_id", int_type(), false, false),
            ],
            Vec::new(),
            vec![fk("old_child_fk", "parent_id", Some("public"), "old_parent", "id")],
        ),
    ];

    let diff = diff_schemas(&src, &tgt, &[], &[], &SchemaDiffOptions::new("public", "public"));
    let plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::pg_like(), "public");
    let names: Vec<&str> = plan.steps.iter().map(TableSyncStep::table_name).collect();
    assert_eq!(names, ["old_child", "old_parent", "customers", "orders", "order_items"]);
    assert!(plan.requires_confirmation);
    assert!(plan.has_drops());
}

#[test]
fn fk_cycle_falls_back_deterministically_without_looping() {
    let src = vec![
        table(
            Some("public"),
            "beta",
            vec![
                column("id", int_type(), false, true),
                column("alpha_id", int_type(), false, false),
            ],
            Vec::new(),
            vec![fk("beta_alpha_fk", "alpha_id", Some("public"), "alpha", "id")],
        ),
        table(
            Some("public"),
            "alpha",
            vec![
                column("id", int_type(), false, true),
                column("beta_id", int_type(), false, false),
            ],
            Vec::new(),
            vec![fk("alpha_beta_fk", "beta_id", Some("public"), "beta", "id")],
        ),
        table(
            Some("public"),
            "root",
            vec![column("id", int_type(), false, true)],
            Vec::new(),
            Vec::new(),
        ),
    ];

    let diff = diff_schemas(&src, &[], &[], &[], &SchemaDiffOptions::new("public", "public"));
    let plan = plan_schema_sync(&diff, &src, &[], &StubDdlDialect::pg_like(), "public");
    let names: Vec<&str> = plan.steps.iter().map(TableSyncStep::table_name).collect();
    assert_eq!(names, ["root", "alpha", "beta"]);
    assert!(!plan.requires_confirmation);
}

#[test]
fn unreadable_counterpart_is_never_marked_create_or_drop() {
    let src = vec![table(
        Some("staging"),
        "secret_src",
        vec![column("id", int_type(), false, true)],
        Vec::new(),
        Vec::new(),
    )];
    let tgt = vec![table(
        Some("production"),
        "secret_tgt",
        vec![column("id", int_type(), false, true)],
        Vec::new(),
        Vec::new(),
    )];

    let diff = diff_schemas(
        &src,
        &tgt,
        &["staging.secret_tgt".to_owned()],
        &["secret_src".to_owned()],
        &SchemaDiffOptions::new("staging", "production"),
    );
    assert!(!diff.has_changes());
    assert!(diff.only_in_source().is_empty());
    assert!(diff.only_in_target().is_empty());
    assert_eq!(diff.unreadable().len(), 2);

    let plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::pg_like(), "production");
    assert!(plan.steps.is_empty());
    assert!(plan.sql.is_empty());
    assert!(!plan.requires_confirmation);
}

#[test]
fn engine_refusal_is_surfaced_without_dropping_other_steps() {
    let src = vec![
        table(
            None,
            "notes",
            vec![column("id", bigint_type(), false, true)],
            Vec::new(),
            Vec::new(),
        ),
        table(
            None,
            "tags",
            vec![column("id", int_type(), false, true)],
            Vec::new(),
            Vec::new(),
        ),
    ];
    let tgt = vec![table(
        None,
        "notes",
        vec![column("id", int_type(), false, true)],
        Vec::new(),
        Vec::new(),
    )];

    let diff = diff_schemas(&src, &tgt, &[], &[], &SchemaDiffOptions::default());
    let plan = plan_schema_sync(&diff, &src, &tgt, &StubDdlDialect::sqlite_like(), "");
    assert!(plan.has_refusals());
    assert!(matches!(
        &plan.steps[0],
        TableSyncStep::Create { table_name, .. } if table_name == "tags"
    ));
    assert!(matches!(
        &plan.steps[1],
        TableSyncStep::Refused {
            table_name,
            action: TableSyncAction::Alter,
            error: BuildDdlError::Refused { operation: DdlOperation::AlterColumnType, .. },
        } if table_name == "notes"
    ));
    assert!(plan.sql.contains("CREATE TABLE \"tags\""));
}

#[test]
fn matching_schemas_produce_zero_diff_and_empty_plan() {
    let schema = vec![table(
        Some("public"),
        "users",
        vec![
            column("id", int_type(), false, true),
            column("email", text_type(), false, false),
        ],
        vec![index(
            "idx_users_email",
            &["email"],
            true,
            Some("CREATE UNIQUE INDEX idx_users_email ON public.users (email)"),
        )],
        vec![fk("users_self_fk", "id", Some("public"), "users", "id")],
    )];

    let diff = diff_schemas(&schema, &schema, &[], &[], &SchemaDiffOptions::new("public", "public"));
    assert!(!diff.has_changes());
    assert_eq!(diff.identical().len(), 1);
    assert!(diff.differing().is_empty());
    assert!(diff.tables[0].notes.is_empty());

    let plan = plan_schema_sync(&diff, &schema, &schema, &StubDdlDialect::pg_like(), "public");
    assert!(plan.steps.is_empty());
    assert!(plan.sql.is_empty());
    assert!(plan.destructive.is_empty());
    assert!(!plan.requires_confirmation);
}
