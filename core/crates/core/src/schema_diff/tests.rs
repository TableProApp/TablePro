use super::*;
use crate::column::{
    CatalogType, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, SqlExpression,
    SqlTypeExpr, TextLength,
};
use crate::ddl::{
    BuildDdlError, CollationName, ColumnAttributes, ColumnDefinition, DdlCapabilities, DdlDialect, DdlOperation,
    DdlPlan, DestructiveChange, DropTableOptions, GeneratedColumn, GeneratedStorage, IdentityStyle, InboundForeignKey,
    PrimaryKeyConstraint, ReferentialAction, TableChanges, TableDefinition, TableDraft, TableOptions, ddl_sql,
};
use crate::dialect::{
    BindError, BindTarget, DialectCapabilities, KeysetDirection, LiteralError, Placeholder, SqlDialect, TestDialect,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{EngineRowId, EngineRowIdPart, IndexInfo, IndexKey, TableRef};
use crate::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use crate::value::Value;
use crate::write_ledger::WriteAtomicity;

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

fn id_column() -> ColumnDefinition {
    column("id", int_type(), false, true)
}

fn side<'a>(schema: &'a str, tables: &'a [TableDefinition]) -> SchemaSide<'a> {
    SchemaSide {
        schema: Some(schema),
        tables,
        unreadable: &[],
    }
}

/// Both sides in `public`, on an engine like PostgreSQL.
fn diffed(source: &[TableDefinition], target: &[TableDefinition]) -> SchemaDiff {
    diffed_with(source, target, &SchemaDiffOptions::default())
}

fn diffed_with(source: &[TableDefinition], target: &[TableDefinition], options: &SchemaDiffOptions) -> SchemaDiff {
    diff_schemas(
        side("public", source),
        side("public", target),
        options,
        &StubDdlDialect::pg_like(),
    )
}

/// From `staging` to `live`, on an engine like PostgreSQL.
fn moved(source: &[TableDefinition], target: &[TableDefinition]) -> SchemaDiff {
    diff_schemas(
        side("staging", source),
        side("live", target),
        &SchemaDiffOptions::default(),
        &StubDdlDialect::pg_like(),
    )
}

fn planned(diff: &SchemaDiff) -> SchemaSyncPlan {
    plan_schema_sync(diff, &StubDdlDialect::pg_like())
}

fn sql(plan: &SchemaSyncPlan) -> Vec<&str> {
    plan.steps.iter().flat_map(|step| step.plan.sql()).collect()
}

fn steps(plan: &SchemaSyncPlan) -> Vec<(SyncAction, &str)> {
    plan.steps
        .iter()
        .map(|step| (step.action, step.table.name.as_str()))
        .collect()
}

fn destructive(plan: &SchemaSyncPlan) -> Vec<DestructiveChange> {
    plan.steps
        .iter()
        .flat_map(|step| step.review.destructive.clone())
        .collect()
}

fn users(columns: Vec<ColumnDefinition>) -> TableDefinition {
    table(Some("public"), "users", columns, Vec::new(), Vec::new())
}

fn child_of(name: &str, parent: &str, column_type: ColumnType) -> TableDefinition {
    table(
        Some("public"),
        name,
        vec![id_column(), column("parent_id", column_type, false, false)],
        Vec::new(),
        vec![fk(&format!("{name}_fk"), "parent_id", Some("public"), parent, "id")],
    )
}

fn plain(name: &str) -> TableDefinition {
    table(Some("public"), name, vec![id_column()], Vec::new(), Vec::new())
}

fn expression(sql: &str) -> SqlExpression {
    SqlExpression::from_catalog_text(sql)
}

#[test]
fn column_add_drop_and_alter_are_detected_and_planned() {
    let source = [users(vec![
        column("id", bigint_type(), false, true),
        column("email", text_type(), false, false),
        column("bio", text_type(), true, false),
    ])];
    let target = [users(vec![
        id_column(),
        column("email", text_type(), true, false),
        column("legacy", text_type(), true, false),
    ])];

    let diff = diffed(&source, &target);

    assert!(diff.has_changes());
    assert_eq!(diff.tables[0].status, TableDiffStatus::Differs);
    let plan = planned(&diff);
    assert_eq!(
        sql(&plan),
        [
            "ALTER TABLE \"public\".\"users\" DROP COLUMN \"legacy\"",
            "ALTER TABLE \"public\".\"users\" ALTER COLUMN \"id\" bigint",
            "ALTER TABLE \"public\".\"users\" ALTER COLUMN \"email\" text",
            "ALTER TABLE \"public\".\"users\" ADD COLUMN \"bio\" text",
        ]
    );
    assert_eq!(
        destructive(&plan),
        [
            DestructiveChange::DropColumn {
                column: "legacy".to_owned()
            },
            DestructiveChange::ChangeColumnType {
                column: "id".to_owned(),
                from: "integer".to_owned(),
                to: "bigint".to_owned()
            },
            DestructiveChange::SetNotNull {
                column: "email".to_owned()
            },
        ]
    );
    assert!(plan.requires_confirmation(WriteAtomicity::Transactional));
}

#[test]
fn matching_schemas_produce_no_difference_and_an_empty_plan() {
    let schema = [table(
        Some("public"),
        "users",
        vec![id_column(), column("email", text_type(), false, false)],
        vec![index(
            "idx_users_email",
            &["email"],
            true,
            Some("CREATE UNIQUE INDEX idx_users_email ON public.users (email)"),
        )],
        vec![fk("users_self_fk", "id", Some("public"), "users", "id")],
    )];

    let diff = diffed(&schema, &schema);

    assert!(!diff.has_changes());
    assert_eq!(diff.with_status(TableDiffStatus::Identical).count(), 1);
    assert_eq!(diff.tables[0].notes, []);
    let plan = planned(&diff);
    assert_eq!(plan, SchemaSyncPlan::default());
    assert_eq!(plan.script(), "");
    assert!(!plan.requires_confirmation(WriteAtomicity::StatementByStatement));
}

#[test]
fn indexes_match_by_what_they_do_and_not_by_their_formatting() {
    let columns = || vec![id_column(), column("email", text_type(), false, false)];
    let partial = |name: &str, predicate: &str, definition: &str| {
        let mut partial = index(name, &["email"], true, Some(definition));
        partial.predicate = Some(predicate.to_owned());
        partial
    };
    let source = [table(
        Some("public"),
        "users",
        columns(),
        vec![
            index(
                "idx_same",
                &["id"],
                false,
                Some("CREATE INDEX idx_same ON public.users USING btree (id)"),
            ),
            partial(
                "idx_email_src",
                "deleted_at IS NULL",
                "CREATE UNIQUE INDEX idx_email_src ON public.users USING btree (email) WHERE deleted_at IS NULL",
            ),
            index("idx_new", &["id", "email"], false, None),
        ],
        Vec::new(),
    )];
    let target = [table(
        Some("public"),
        "users",
        columns(),
        vec![
            index(
                "idx_same",
                &["id"],
                false,
                Some("CREATE INDEX idx_same ON public.users (id)"),
            ),
            partial(
                "idx_email_tgt",
                "deleted_at   IS   NULL",
                "CREATE UNIQUE INDEX  idx_email_tgt  ON  public.users(email)  WHERE  deleted_at  IS  NULL",
            ),
            index("idx_old", &["email"], false, None),
        ],
        Vec::new(),
    )];
    let ddl = StubDdlDialect::mysql_like();

    let diff = diff_schemas(
        side("public", &source),
        side("public", &target),
        &SchemaDiffOptions::default(),
        &StubDdlDialect::pg_like(),
    );

    assert_eq!(
        diff.tables[0].notes,
        [SchemaDiffNote::IndexNameDiffers {
            source: "idx_email_src".to_owned(),
            target: "idx_email_tgt".to_owned(),
        }]
    );
    assert_eq!(
        sql(&plan_schema_sync(&diff, &ddl)),
        [
            "DROP INDEX `idx_old`",
            "CREATE INDEX `idx_new` ON `public`.`users` (`id`, `email`)",
        ]
    );
}

#[test]
fn an_index_of_another_kind_is_another_index_and_is_made_as_the_source_states_it() {
    let docs = |schema: &str, method: &str| {
        let definition = format!("CREATE INDEX docs_body ON {schema}.docs USING {method} (body)");
        table(
            Some(schema),
            "docs",
            vec![id_column(), column("body", text_type(), true, false)],
            vec![index("docs_body", &["body"], false, Some(&definition))],
            Vec::new(),
        )
    };

    let changed = planned(&moved(&[docs("staging", "gin")], &[docs("live", "btree")]));
    let created = planned(&moved(&[docs("staging", "gin")], &[]));

    let stated = "CREATE INDEX docs_body ON \"live\".\"docs\" USING gin (body)";
    assert_eq!(sql(&changed), ["DROP INDEX \"docs_body\"", stated]);
    assert_eq!(
        sql(&created),
        ["CREATE TABLE \"live\".\"docs\" (\"id\" integer, \"body\" text)", stated]
    );
}

#[test]
fn an_index_whose_statement_cannot_be_read_is_left_alone() {
    let docs = |indexes: Vec<IndexInfo>| table(Some("public"), "docs", vec![id_column()], indexes, Vec::new());
    let unread = || index("docs_odd", &["id"], false, Some("ODD INDEX docs_odd"));

    let kept = diffed(&[docs(vec![unread()])], &[docs(vec![unread()])]);
    let missing = diffed(&[docs(vec![unread()])], &[docs(Vec::new())]);

    for diff in [kept, missing] {
        let note = SchemaDiffNote::IndexUnreadable("docs_odd".to_owned());
        assert_eq!(diff.tables[0].notes, [note]);
        assert_eq!(planned(&diff), SchemaSyncPlan::default());
    }
}

#[test]
fn an_index_name_the_source_uses_for_another_index_is_freed_first() {
    let with = |indexes: Vec<IndexInfo>| {
        let columns = vec![
            id_column(),
            column("a", int_type(), true, false),
            column("b", int_type(), true, false),
        ];
        table(Some("public"), "users", columns, indexes, Vec::new())
    };
    let source = [with(vec![
        index("one", &["a"], false, None),
        index("two", &["b"], false, None),
    ])];
    let target = [with(vec![index("two", &["a"], false, None)])];

    let plan = planned(&diffed(&source, &target));

    assert_eq!(
        sql(&plan),
        [
            "DROP INDEX \"two\"",
            "CREATE INDEX \"one\" ON \"public\".\"users\" (\"a\")",
            "CREATE INDEX \"two\" ON \"public\".\"users\" (\"b\")",
        ]
    );
}

#[test]
fn what_the_source_schema_qualifies_moves_to_the_target_schema() {
    let orders = |schema: &str, keys: Vec<ForeignKeyInfo>| {
        table(
            Some(schema),
            "orders",
            vec![id_column(), column("user_id", int_type(), false, false)],
            Vec::new(),
            keys,
        )
    };
    let source = [orders(
        "staging",
        vec![
            fk("orders_user_src_fk", "user_id", Some("staging"), "users", "id"),
            fk("orders_org_fk", "user_id", None, "orgs", "id"),
        ],
    )];
    let target = [orders(
        "live",
        vec![fk("orders_user_live_fk", "user_id", Some("live"), "users", "id")],
    )];

    let diff = moved(&source, &target);

    assert_eq!(
        diff.tables[0].notes,
        [SchemaDiffNote::ForeignKeyNameDiffers {
            source: "orders_user_src_fk".to_owned(),
            target: "orders_user_live_fk".to_owned(),
        }]
    );
    assert_eq!(
        sql(&planned(&diff)),
        [
            "ALTER TABLE \"live\".\"orders\" ADD CONSTRAINT \"orders_org_fk\" FOREIGN KEY (\"user_id\") REFERENCES \
          \"live\".\"orgs\" (\"id\") ON DELETE CASCADE"
        ]
    );
}

#[test]
fn types_and_defaults_of_the_two_schemas_compare_alike() {
    let status = |schema: &str| {
        let mut status = column(
            "status",
            catalog_type(&format!("{schema}.status"), ColumnKind::Other),
            false,
            false,
        );
        status.info.default = ColumnDefault::Expression(expression(&format!("'new'::{schema}.status")));
        table(
            Some(schema),
            "orders",
            vec![id_column(), status],
            Vec::new(),
            Vec::new(),
        )
    };
    let bare = table(Some("live"), "orders", vec![id_column()], Vec::new(), Vec::new());

    assert_eq!(
        moved(&[status("staging")], &[status("live")]).tables[0].status,
        TableDiffStatus::Identical
    );
    assert_eq!(
        sql(&planned(&moved(&[status("staging")], &[bare]))),
        ["ALTER TABLE \"live\".\"orders\" ADD COLUMN \"status\" \"live\".status"]
    );
}

#[test]
fn a_name_in_another_case_is_the_same_table_and_column() {
    let source = [table(
        Some("public"),
        "Users",
        vec![
            column("ID", int_type(), false, true),
            column("Email", text_type(), true, false),
            column("Age", int_type(), true, false),
        ],
        vec![index("by_email", &["Email"], false, None)],
        Vec::new(),
    )];
    let target = [users(vec![id_column(), column("email", text_type(), true, false)])];
    let exact = SchemaDiffOptions {
        ignore_identifier_case: false,
        ..SchemaDiffOptions::default()
    };

    assert_eq!(
        sql(&planned(&diffed(&source, &target))),
        [
            "ALTER TABLE \"public\".\"users\" ADD COLUMN \"Age\" integer",
            "CREATE INDEX \"by_email\" ON \"public\".\"users\" (\"email\")",
        ]
    );
    let apart: Vec<TableDiffStatus> = diffed_with(&source, &target, &exact)
        .tables
        .iter()
        .map(|table| table.status)
        .collect();
    assert_eq!(apart, [TableDiffStatus::OnlyInSource, TableDiffStatus::OnlyInTarget]);
}

#[test]
fn a_difference_no_statement_removes_is_noted_and_not_called_identical() {
    let total = |storage: Option<GeneratedStorage>| {
        let mut total = column("total", int_type(), true, false);
        total.attributes.generated = storage.map(|storage| GeneratedColumn {
            expression: expression("id * 2"),
            storage,
        });
        users(vec![id_column(), total])
    };

    let diff = diffed(&[total(Some(GeneratedStorage::Stored))], &[total(None)]);

    assert_eq!(diff.tables[0].status, TableDiffStatus::Differs);
    assert_eq!(
        diff.tables[0].notes,
        [SchemaDiffNote::ColumnDiffers {
            column: "total".to_owned(),
            facet: ColumnFacet::Generated,
        }]
    );
    assert!(!diff.has_changes());
    assert_eq!(planned(&diff), SchemaSyncPlan::default());
}

#[test]
fn an_added_column_keeps_what_only_its_definition_says() {
    let mut total = column("total", int_type(), true, false);
    total.attributes.generated = Some(GeneratedColumn {
        expression: expression("id * 2"),
        storage: GeneratedStorage::Stored,
    });

    let diff = diffed(&[users(vec![id_column(), total.clone()])], &[users(vec![id_column()])]);

    let added = diff.tables[0].changes.as_ref().map(|changes| &changes.added_columns);
    assert_eq!(
        added.map(|columns| columns.iter().map(|column| column.original.clone()).collect()),
        Some(vec![Some(total)])
    );
}

#[test]
fn drift_counts_only_when_it_is_asked_for() {
    let with = |comment: &str, collation: &str, next: u64, reversed: bool| {
        let mut name = column("name", text_type(), true, false);
        name.info.comment = Some(comment.to_owned());
        name.attributes.collation = Some(CollationName::new(None, collation));
        let mut columns = vec![id_column(), name];
        if reversed {
            columns.reverse();
        }
        let mut table = users(columns);
        table.options = Some(TableOptions {
            character_set: None,
            collation: None,
            next_auto_increment: Some(next),
        });
        table
    };
    let (source, target) = ([with("a", "x", 9, true)], [with("b", "y", 5, false)]);
    let strict = SchemaDiffOptions {
        ignore_identifier_case: false,
        ignore_column_order: false,
        ignore_comments: false,
        ignore_collation: false,
        ignore_auto_increment_seed: false,
    };

    assert_eq!(diffed(&source, &target).tables[0].status, TableDiffStatus::Identical);
    let diff = diffed_with(&source, &target, &strict);
    let changes = diff.tables[0].changes.as_ref().expect("the differences count");
    let changed = changes.altered_columns[0].changed;
    assert!(changed.comment && changed.collation && !changed.column_type);
    assert_eq!(
        changes.options.as_ref().and_then(|options| options.next_auto_increment),
        Some(9)
    );
    assert_eq!(diff.tables[0].notes, [SchemaDiffNote::ColumnOrderDiffers]);
}

#[test]
fn a_new_table_starts_its_counter_over() {
    let mut source = plain("users");
    source.options = Some(TableOptions {
        next_auto_increment: Some(90_210),
        ..TableOptions::default()
    });

    let diff = diffed(&[source], &[]);

    let options = diff.tables[0].wanted.as_ref().and_then(|table| table.options.as_ref());
    assert_eq!(options.and_then(|options| options.next_auto_increment), None);
}

#[test]
fn a_serial_column_keeps_the_sequence_of_its_own_table() {
    let serial = |schema: &str, table_name: &str| {
        let mut id = id_column();
        id.info.is_auto_increment = true;
        id.info.default =
            ColumnDefault::Expression(expression(&format!("nextval('{schema}.{table_name}_seq'::regclass)")));
        id.attributes.identity = IdentityStyle::SequenceDefault;
        table(Some(schema), "users", vec![id], Vec::new(), Vec::new())
    };

    assert_eq!(
        moved(&[serial("staging", "users_id")], &[serial("live", "accounts_id")]).tables[0].status,
        TableDiffStatus::Identical
    );
}

#[test]
fn primary_key_order_is_a_difference_and_a_new_table_keeps_it() {
    let memberships = |key: [&str; 2]| {
        let mut memberships = table(
            Some("public"),
            "memberships",
            vec![
                column("org_id", int_type(), false, true),
                column("user_id", int_type(), false, true),
            ],
            Vec::new(),
            Vec::new(),
        );
        memberships.primary_key = Some(PrimaryKeyConstraint {
            name: Some("memberships_pkey".to_owned()),
            columns: key.map(str::to_owned).to_vec(),
        });
        memberships
    };
    let source = memberships(["user_id", "org_id"]);

    let diff = diffed(std::slice::from_ref(&source), &[memberships(["org_id", "user_id"])]);

    let change = diff.tables[0]
        .changes
        .as_ref()
        .and_then(|changes| changes.primary_key.as_ref())
        .expect("the key's order differs");
    assert_eq!(
        change.from.as_ref().map(|key| key.columns.clone()),
        Some(vec!["org_id".to_owned(), "user_id".to_owned()])
    );
    assert_eq!(change.to, ["user_id", "org_id"]);
    assert_eq!(
        TableDraft::from_definition(&source).primary_key(),
        ["user_id", "org_id"]
    );
}

#[test]
fn tables_are_dropped_children_first_and_created_parents_first_with_their_keys_last() {
    let source = [
        child_of("order_items", "orders", int_type()),
        child_of("orders", "customers", int_type()),
        child_of("customers", "customers", int_type()),
    ];
    let target = [plain("old_parent"), child_of("old_child", "old_parent", int_type())];

    let plan = planned(&diffed(&source, &target));

    assert_eq!(
        steps(&plan),
        [
            (SyncAction::Drop, "old_child"),
            (SyncAction::Drop, "old_parent"),
            (SyncAction::Create, "customers"),
            (SyncAction::Create, "orders"),
            (SyncAction::Create, "order_items"),
            (SyncAction::AddForeignKeys, "customers"),
            (SyncAction::AddForeignKeys, "order_items"),
            (SyncAction::AddForeignKeys, "orders"),
        ]
    );
    assert!(plan.requires_confirmation(WriteAtomicity::Transactional));
}

#[test]
fn tables_that_reference_each_other_are_created_and_dropped() {
    let pair = [
        child_of("alpha", "beta", int_type()),
        child_of("beta", "alpha", int_type()),
    ];

    let create = planned(&diffed(&pair, &[]));
    let drop = planned(&diffed(&[], &pair));

    assert_eq!(
        sql(&create),
        [
            "CREATE TABLE \"public\".\"alpha\" (\"id\" integer, \"parent_id\" integer)",
            "CREATE TABLE \"public\".\"beta\" (\"id\" integer, \"parent_id\" integer)",
            "ALTER TABLE \"public\".\"alpha\" ADD CONSTRAINT \"alpha_fk\" FOREIGN KEY (\"parent_id\") REFERENCES \
             \"public\".\"beta\" (\"id\") ON DELETE CASCADE",
            "ALTER TABLE \"public\".\"beta\" ADD CONSTRAINT \"beta_fk\" FOREIGN KEY (\"parent_id\") REFERENCES \
             \"public\".\"alpha\" (\"id\") ON DELETE CASCADE",
        ]
    );
    assert_eq!(
        sql(&drop),
        [
            "ALTER TABLE \"public\".\"alpha\" DROP CONSTRAINT \"alpha_fk\"",
            "ALTER TABLE \"public\".\"beta\" DROP CONSTRAINT \"beta_fk\"",
            "DROP TABLE \"public\".\"alpha\"",
            "DROP TABLE \"public\".\"beta\"",
        ]
    );
}

#[test]
fn a_key_is_dropped_before_its_table_is() {
    let orders = table(
        Some("public"),
        "orders",
        vec![id_column(), column("parent_id", int_type(), false, false)],
        Vec::new(),
        Vec::new(),
    );

    let plan = planned(&diffed(
        &[orders],
        &[child_of("orders", "customers", int_type()), plain("customers")],
    ));

    assert_eq!(
        sql(&plan),
        [
            "ALTER TABLE \"public\".\"orders\" DROP CONSTRAINT \"orders_fk\"",
            "DROP TABLE \"public\".\"customers\"",
        ]
    );
}

#[test]
fn a_key_is_made_again_around_a_new_type_of_its_columns() {
    let parent = |column_type: ColumnType| {
        let mut parent = table(
            Some("public"),
            "customers",
            vec![column("id", column_type, false, true)],
            Vec::new(),
            Vec::new(),
        );
        parent.inbound_foreign_keys = vec![InboundForeignKey {
            name: "orders_fk".to_owned(),
            table: TableRef::new(Some("public".to_owned()), "orders"),
            columns: vec!["parent_id".to_owned()],
            referenced_columns: vec!["id".to_owned()],
            child_compares_alike: true,
        }];
        parent
    };

    let plan = planned(&diffed(
        &[parent(bigint_type()), child_of("orders", "customers", bigint_type())],
        &[parent(int_type()), child_of("orders", "customers", int_type())],
    ));

    assert_eq!(
        steps(&plan),
        [
            (SyncAction::DropForeignKeys, "orders"),
            (SyncAction::Alter, "customers"),
            (SyncAction::Alter, "orders"),
            (SyncAction::AddForeignKeys, "orders"),
        ]
    );
}

#[test]
fn a_table_something_else_references_is_not_dropped() {
    let mut old = plain("old");
    old.inbound_foreign_keys = vec![InboundForeignKey {
        name: "audit_old_fk".to_owned(),
        table: TableRef::new(Some("audit".to_owned()), "log"),
        columns: vec!["old_id".to_owned()],
        referenced_columns: vec!["id".to_owned()],
        child_compares_alike: true,
    }];

    let plan = planned(&diffed(&[], &[old]));

    assert_eq!(plan.steps, []);
    assert_eq!(
        plan.refused,
        [RefusedTable {
            table: TableRef::new(Some("public".to_owned()), "old"),
            refusal: SyncRefusal::ReferencedBy(vec!["audit_old_fk".to_owned()]),
        }]
    );
}

#[test]
fn an_unreadable_table_is_neither_created_nor_dropped() {
    let one = |schema: &str, name: &str| [table(Some(schema), name, vec![id_column()], Vec::new(), Vec::new())];
    let (source, target) = (one("staging", "only.source"), one("live", "only_target"));

    let diff = diff_schemas(
        SchemaSide {
            unreadable: &[TableRef::new(Some("staging".to_owned()), "only_target")],
            ..side("staging", &source)
        },
        SchemaSide {
            unreadable: &[TableRef::unqualified("only.source")],
            ..side("live", &target)
        },
        &SchemaDiffOptions::default(),
        &StubDdlDialect::pg_like(),
    );

    assert_eq!(
        diff.tables.iter().map(|table| table.status).collect::<Vec<_>>(),
        [
            TableDiffStatus::Unreadable(UnreadableSide::Target),
            TableDiffStatus::Unreadable(UnreadableSide::Source),
        ]
    );
    assert_eq!(planned(&diff), SchemaSyncPlan::default());
}

#[test]
fn a_refused_table_gets_no_step_and_the_others_keep_theirs() {
    let ddl = StubDdlDialect::sqlite_like();
    let notes = |column_type: ColumnType| {
        table(
            None,
            "notes",
            vec![column("id", column_type, false, true)],
            Vec::new(),
            Vec::new(),
        )
    };
    let tags = table(None, "tags", vec![id_column()], Vec::new(), Vec::new());
    let (source, target) = ([notes(bigint_type()), tags], [notes(int_type())]);
    let side = |tables| SchemaSide {
        schema: None,
        tables,
        unreadable: &[],
    };

    let diff = diff_schemas(side(&source), side(&target), &SchemaDiffOptions::default(), &ddl);
    let plan = plan_schema_sync(&diff, &ddl);

    assert_eq!(sql(&plan), ["CREATE TABLE \"tags\" (\"id\" integer)"]);
    assert_eq!(plan.refused[0].table, TableRef::unqualified("notes"));
    assert!(matches!(
        &plan.refused[0].refusal,
        SyncRefusal::Build(BuildDdlError::Refused {
            operation: DdlOperation::AlterColumnType,
            ..
        })
    ));
}

#[test]
fn a_table_that_needs_a_refused_one_is_refused_with_it() {
    let mut broken = plain("customers");
    broken.columns[0].info.comment = Some("a comment this engine has no place for".to_owned());
    let mut ddl = StubDdlDialect::pg_like();
    ddl.capabilities.column_comments = false;
    let source = [broken, child_of("orders", "customers", int_type()), plain("tags")];

    let diff = diffed(&source, &[]);
    let plan = plan_schema_sync(&diff, &ddl);

    assert_eq!(steps(&plan), [(SyncAction::Create, "tags")]);
    assert_eq!(
        plan.refused.iter().map(|refused| &refused.refusal).collect::<Vec<_>>(),
        [
            &SyncRefusal::Build(BuildDdlError::Unsupported(DdlOperation::SetColumnComment)),
            &SyncRefusal::DependsOn(TableRef::new(Some("public".to_owned()), "customers")),
        ]
    );
}

#[test]
fn two_statements_need_agreement_where_the_first_cannot_be_undone() {
    let plan = planned(&diffed(&[plain("a"), plain("b")], &[]));

    assert!(!plan.requires_confirmation(WriteAtomicity::Transactional));
    assert!(plan.requires_confirmation(WriteAtomicity::StatementByStatement));
}
