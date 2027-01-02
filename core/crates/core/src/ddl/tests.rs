use super::*;
use crate::column::{
    CatalogType, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, SqlExpression,
    SqlTypeExpr, TextLength,
};
use crate::dialect::{SqlDialect, TestDialect};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, IndexKey, TableRef};
use crate::value::Value;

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

fn integer() -> ColumnType {
    catalog_type(
        "integer",
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W32,
            signed: true,
        }),
    )
}

fn text() -> ColumnType {
    catalog_type(
        "text",
        ColumnKind::Text {
            length: TextLength::Unbounded,
        },
    )
}

fn column(name: &str, column_type: ColumnType, primary_key: bool) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type,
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

fn index(name: &str, columns: &[&str]) -> IndexInfo {
    IndexInfo {
        schema: None,
        name: name.to_owned(),
        keys: columns
            .iter()
            .map(|column| IndexKey::Column {
                name: (*column).to_owned(),
                descending: false,
            })
            .collect(),
        unique: false,
        primary: false,
        predicate: None,
        definition: None,
        constraint: None,
    }
}

fn foreign_key(name: &str, column: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: vec![column.to_owned()],
        ref_schema: None,
        ref_table: "accounts".to_owned(),
        ref_columns: vec!["id".to_owned()],
        on_delete: Some(ReferentialAction::Cascade),
        on_update: None,
        details: crate::ddl::ForeignKeyDetails::default(),
    }
}

fn users() -> TableDefinition {
    TableDefinition {
        table: TableRef::new(Some("app".to_owned()), "users"),
        columns: vec![
            column("id", integer(), true),
            column("email", text(), false),
            column("account_id", integer(), false),
            column("legacy", text(), false),
        ],
        primary_key: Some(PrimaryKeyConstraint {
            name: Some("users_pkey".to_owned()),
            columns: vec!["id".to_owned()],
        }),
        indexes: vec![
            IndexInfo {
                primary: true,
                unique: true,
                ..index("users_pkey", &["id"])
            },
            index("by_email", &["email"]),
            index("by_legacy", &["legacy"]),
        ],
        foreign_keys: vec![foreign_key("users_account_fk", "account_id")],
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

fn draft_column<'a>(draft: &'a mut TableDraft, name: &str) -> &'a mut DraftColumn {
    draft
        .columns
        .iter_mut()
        .find(|column| column.name == name)
        .expect("the column is in the draft")
}

#[test]
fn diff_table_detects_each_change_kind() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    draft.table.name = "members".to_owned();
    draft.columns.retain(|column| column.name != "legacy");
    draft.indexes.retain(|index| index.name != "by_legacy");
    draft.foreign_keys.clear();
    draft_column(&mut draft, "email").name = "mail".to_owned();
    draft_column(&mut draft, "account_id").nullable = false;
    let mut added = DraftColumn::new("nickname", DraftType::Typed("varchar(40)".to_owned()));
    added.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
    draft.columns.push(added);
    draft.indexes.push(index("by_nickname", &["nickname"]));
    draft.foreign_keys.push(foreign_key("users_account_fk2", "account_id"));

    let changes = diff_table(&original, &draft);

    assert_eq!(changes.renamed_table.as_deref(), Some("members"));
    assert_eq!(
        changes
            .dropped_columns
            .iter()
            .map(ColumnDefinition::name)
            .collect::<Vec<_>>(),
        ["legacy"]
    );
    assert_eq!(
        changes.renamed_columns,
        [ColumnRename {
            from: "email".to_owned(),
            to: "mail".to_owned()
        }]
    );
    assert_eq!(changes.altered_columns.len(), 1);
    let alteration = &changes.altered_columns[0];
    assert_eq!(alteration.original.name(), "account_id");
    assert!(alteration.changed.nullability && !alteration.changed.column_type && !alteration.changed.default);
    assert_eq!(
        changes
            .added_columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["nickname"]
    );
    assert_eq!(
        changes
            .dropped_indexes
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["by_legacy"]
    );
    assert_eq!(
        changes
            .added_indexes
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["by_nickname"]
    );
    assert_eq!(changes.dropped_foreign_keys[0].name, "users_account_fk");
    assert_eq!(changes.added_foreign_keys[0].name, "users_account_fk2");
    assert_eq!(changes.primary_key, None, "the key did not move");
    assert_eq!(
        changes.target(&original.table),
        TableRef::new(Some("app".to_owned()), "members")
    );
}

#[test]
fn an_index_dropped_and_drafted_again_on_its_keys_is_replaced() {
    let mut original = users();
    original.indexes[1].definition = Some("CREATE INDEX by_email ON app.users USING gin (email)".to_owned());
    let mut draft = TableDraft::from_definition(&original);
    draft.indexes.retain(|index| index.name != "by_email");
    draft.indexes.push(index("by_email", &["email"]));

    let changes = diff_table(&original, &draft);

    let names = |indexes: &[IndexInfo]| indexes.iter().map(|index| index.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&changes.dropped_indexes), ["by_email"]);
    assert_eq!(names(&changes.added_indexes), ["by_email"]);
}

#[test]
fn an_unedited_draft_changes_nothing() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    // Retyping the declaration is the same type.
    draft_column(&mut draft, "email").column_type = DraftType::Typed(" text ".to_owned());
    // An empty comment is no comment.
    draft_column(&mut draft, "legacy").comment = Some(String::new());

    let changes = diff_table(&original, &draft);

    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(changes.change_count(), 0);
}

#[test]
fn diff_rename_only_is_one_change() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    draft_column(&mut draft, "email").name = "mail".to_owned();

    let changes = diff_table(&original, &draft);

    assert_eq!(changes.change_count(), 1);
    assert!(changes.altered_columns.is_empty());
}

#[test]
fn change_count_matches_user_visible_edits() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    // A column renamed and retyped is two edits.
    let email = draft_column(&mut draft, "email");
    email.name = "mail".to_owned();
    email.column_type = DraftType::Typed("varchar(320)".to_owned());
    // Three attributes of one column are one edit.
    let legacy = draft_column(&mut draft, "legacy");
    legacy.nullable = false;
    legacy.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("now()"));
    legacy.comment = Some("kept for the import".to_owned());
    draft.indexes.retain(|index| index.name != "by_email");
    draft
        .columns
        .push(DraftColumn::new("nickname", DraftType::Typed("text".to_owned())));

    let changes = diff_table(&original, &draft);

    assert_eq!(changes.change_count(), 5, "{changes:#?}");
}

#[test]
fn diff_primary_key_change_detected() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    let id = draft_column(&mut draft, "id");
    id.name = "user_id".to_owned();
    let unchanged = diff_table(&original, &draft);
    assert_eq!(unchanged.primary_key, None, "a renamed key column is the same key");

    let account = draft_column(&mut draft, "account_id");
    account.primary_key = true;
    account.nullable = false;
    let changes = diff_table(&original, &draft);

    let change = changes.primary_key.expect("the key moved");
    assert_eq!(change.to, ["user_id", "account_id"]);
    assert_eq!(change.from.and_then(|key| key.name).as_deref(), Some("users_pkey"));
}

#[test]
fn renames_into_a_dropped_name_and_a_swap_run_one_at_a_time() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    draft.columns.retain(|column| column.name != "legacy");
    draft.indexes.retain(|index| index.name != "by_legacy");
    draft_column(&mut draft, "email").name = "legacy".to_owned();
    draft_column(&mut draft, "account_id").name = "id".to_owned();
    draft_column(&mut draft, "id").name = "account_id".to_owned();
    draft.columns.push(DraftColumn::new(
        "__tablepro_rename_1",
        DraftType::Typed("text".to_owned()),
    ));

    let changes = diff_table(&original, &draft);
    let steps: Vec<(String, String)> = changes
        .ordered_renames(&original)
        .into_iter()
        .map(|rename| (rename.from, rename.to))
        .collect();

    let step = |from: &str, to: &str| (from.to_owned(), to.to_owned());
    assert_eq!(
        steps,
        [
            step("email", "legacy"),
            step("id", "__tablepro_rename_2"),
            step("account_id", "id"),
            step("__tablepro_rename_2", "account_id"),
        ]
    );
}

#[test]
fn a_moved_key_is_dropped_by_its_name() {
    let mut table = users();
    let mut draft = TableDraft::from_definition(&table);
    draft_column(&mut draft, "account_id").primary_key = true;
    draft_column(&mut draft, "account_id").nullable = false;

    assert_eq!(
        diff_table(&table, &draft).dropped_primary_key_name(),
        Ok(Some("users_pkey"))
    );
    table.primary_key = Some(PrimaryKeyConstraint {
        name: None,
        columns: vec!["id".to_owned()],
    });
    assert_eq!(
        diff_table(&table, &draft).dropped_primary_key_name(),
        Err(BuildDdlError::Refused {
            column: "id".to_owned(),
            operation: DdlOperation::AlterPrimaryKey,
            reason: RefusalReason::UnreadableDefinition,
        })
    );
    assert_eq!(
        diff_table(&table, &TableDraft::from_definition(&table)).dropped_primary_key_name(),
        Ok(None)
    );
}

#[test]
fn table_draft_validate_reports_column_in_use() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    draft
        .columns
        .retain(|column| column.name != "email" && column.name != "account_id");

    assert_eq!(
        draft.validate(),
        Err(DraftProblem::ColumnInUse {
            column: "account_id".to_owned(),
            used_by: vec!["users_account_fk".to_owned()],
        })
    );

    draft.foreign_keys.clear();
    assert_eq!(
        draft.validate(),
        Err(DraftProblem::ColumnInUse {
            column: "email".to_owned(),
            used_by: vec!["by_email".to_owned()],
        })
    );

    // A rename carries the index along, so the old name still counts.
    let mut renamed = TableDraft::from_definition(&original);
    draft_column(&mut renamed, "email").name = "mail".to_owned();
    assert_eq!(renamed.validate(), Ok(()));
}

#[test]
fn table_draft_validate_reports_the_first_problem() {
    let mut draft = TableDraft::new(TableRef::unqualified(" "));
    assert_eq!(draft.validate(), Err(DraftProblem::EmptyTableName));
    draft.table.name = "t".to_owned();
    assert_eq!(draft.validate(), Err(DraftProblem::NoColumns));

    draft.columns = vec![
        DraftColumn::new("a", DraftType::Typed("int".to_owned())),
        DraftColumn::new("a", DraftType::Typed("int".to_owned())),
    ];
    assert_eq!(draft.validate(), Err(DraftProblem::DuplicateColumnName("a".to_owned())));

    draft.columns[1].name = String::new();
    assert_eq!(draft.validate(), Err(DraftProblem::EmptyColumnName));

    draft.columns[1].name = "b".to_owned();
    draft.columns[1].column_type = DraftType::Typed("  ".to_owned());
    assert_eq!(draft.validate(), Err(DraftProblem::EmptyColumnType("b".to_owned())));

    draft.columns[1].column_type = DraftType::Typed("int".to_owned());
    draft.columns[0].primary_key = true;
    assert_eq!(draft.validate(), Err(DraftProblem::NullablePrimaryKey("a".to_owned())));

    draft.columns[0].nullable = false;
    assert_eq!(draft.validate(), Ok(()));
}

#[test]
fn a_nullable_key_read_back_as_it_is_saves() {
    let mut table = users();
    // How SQLite reports an INTEGER PRIMARY KEY.
    table.columns[0].info.nullable = true;
    let mut draft = TableDraft::from_definition(&table);

    assert_eq!(draft.validate(), Ok(()));

    draft_column(&mut draft, "email").primary_key = true;
    assert_eq!(
        draft.validate(),
        Err(DraftProblem::NullablePrimaryKey("email".to_owned()))
    );
}

fn inbound(name: &str, referenced: &str) -> InboundForeignKey {
    InboundForeignKey {
        child_compares_alike: true,
        name: name.to_owned(),
        table: TableRef::new(Some("app".to_owned()), "orders"),
        columns: vec!["user_id".to_owned()],
        referenced_columns: vec![referenced.to_owned()],
    }
}

fn every_change() -> DdlCapabilities {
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

#[test]
fn a_referenced_primary_key_cannot_move_from_any_column() {
    let mut table = users();
    table.inbound_foreign_keys = vec![inbound("orders_user_fk", "id")];

    for column in &table.columns {
        let permissions = ColumnCapabilities::standard(&every_change(), &table, column);
        assert_eq!(
            permissions.alter_primary_key,
            Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec![
                "orders_user_fk".to_owned()
            ])),
            "{}",
            column.name()
        );
    }
    let free = ColumnCapabilities::standard(&every_change(), &users(), &users().columns[0]);
    assert_eq!(free.alter_primary_key, Permission::Allowed);
}

#[test]
fn a_column_whose_default_is_hidden_refuses_what_would_drop_it() {
    let mut table = users();
    table.columns[1].info.default = ColumnDefault::Unseen;

    let hidden = ColumnCapabilities::standard(&every_change(), &table, &table.columns[1]);
    let other = ColumnCapabilities::standard(&every_change(), &table, &table.columns[3]);

    for permission in [&hidden.alter_type, &hidden.alter_nullability, &hidden.alter_default] {
        assert_eq!(permission, &Permission::Refused(RefusalReason::UnseenDefault));
    }
    assert!(hidden.rename.is_allowed() && hidden.drop.is_allowed());
    assert_ne!(other.alter_type, Permission::Refused(RefusalReason::UnseenDefault));
}

#[test]
fn a_referenced_column_cannot_be_dropped() {
    let mut table = users();
    table.inbound_foreign_keys = vec![inbound("orders_mail_fk", "email"), inbound("audit_mail_fk", "email")];

    let email = ColumnCapabilities::standard(&every_change(), &table, &table.columns[1]);
    let legacy = ColumnCapabilities::standard(&every_change(), &table, &table.columns[3]);

    assert_eq!(
        email.drop,
        Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec![
            "orders_mail_fk".to_owned(),
            "audit_mail_fk".to_owned()
        ]))
    );
    assert_eq!(email.rename, Permission::Allowed);
    assert_eq!(legacy.drop, Permission::Allowed);
}

#[test]
fn generated_numbered_and_unmodeled_columns_refuse_a_restatement() {
    let table = users();
    let mut generated = column("total", integer(), false);
    generated.attributes.generated = Some(GeneratedColumn {
        expression: SqlExpression::from_catalog_text("a + b"),
        storage: GeneratedStorage::Stored,
    });
    let mut numbered = column("seq", integer(), false);
    numbered.attributes.identity = IdentityStyle::GeneratedByDefault;
    let mut versioned = column("note", text(), false);
    versioned.attributes.unmodeled = vec![UnmodeledAttribute::new("WITHOUT SYSTEM VERSIONING")];
    let mut capabilities = every_change();
    capabilities.alter_column_type = false;

    let generated = ColumnCapabilities::standard(&every_change(), &table, &generated);
    let numbered = ColumnCapabilities::standard(&every_change(), &table, &numbered);
    let versioned = ColumnCapabilities::standard(&every_change(), &table, &versioned);
    let unsupported = ColumnCapabilities::standard(&capabilities, &table, &table.columns[1]);

    assert_eq!(
        generated.alter_type,
        Permission::Refused(RefusalReason::GeneratedColumn)
    );
    assert_eq!(generated.rename, Permission::Allowed);
    assert_eq!(generated.alter_comment, Permission::Allowed);
    assert_eq!(
        numbered.alter_default,
        Permission::Refused(RefusalReason::IdentityColumn)
    );
    assert_eq!(numbered.alter_type, Permission::Allowed);
    assert_eq!(
        versioned.alter_nullability,
        Permission::Refused(RefusalReason::UnmodeledAttribute(
            "WITHOUT SYSTEM VERSIONING".to_owned()
        ))
    );
    assert_eq!(
        unsupported.alter_type,
        Permission::Refused(RefusalReason::EngineUnsupported)
    );
}

/// A dialect whose plans only report that they were reached, for the
/// checks every plan runs first.
#[derive(Debug)]
struct CheckingDdl {
    capabilities: DdlCapabilities,
    sql: TestDialect,
}

impl DdlDialect for CheckingDdl {
    fn capabilities(&self) -> &DdlCapabilities {
        &self.capabilities
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        &self.sql
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        &["integer"]
    }

    fn default_column_type(&self) -> &'static str {
        "text"
    }

    fn referential_actions(&self) -> &'static [ReferentialAction] {
        &[ReferentialAction::NoAction, ReferentialAction::SetNull]
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        draft.check_create(self)?;
        Ok(DdlPlan::from_sql(Vec::new()))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        changes.check(self, original)?;
        Ok(DdlPlan::from_sql(Vec::new()))
    }
}

fn checking(capabilities: DdlCapabilities) -> CheckingDdl {
    CheckingDdl {
        capabilities,
        sql: TestDialect::exact(),
    }
}

#[test]
fn a_plan_refuses_what_the_capabilities_refuse() {
    let mut table = users();
    table.inbound_foreign_keys = vec![inbound("orders_user_fk", "id")];
    let mut draft = TableDraft::from_definition(&table);
    draft.columns.retain(|column| column.name != "id");
    let mut no_drop = every_change();
    no_drop.drop_column = false;

    let refused = checking(every_change()).plan_alter_table(&table, &diff_table(&table, &draft));
    let unsupported = checking(no_drop).plan_alter_table(&table, &diff_table(&table, &draft));

    assert!(
        matches!(
            &refused,
            Err(BuildDdlError::Refused {
                column,
                operation: DdlOperation::DropColumn,
                reason: RefusalReason::ReferencedByForeignKeys(_),
            }) if column == "id"
        ),
        "{refused:?}"
    );
    assert_eq!(
        unsupported,
        Err(BuildDdlError::Refused {
            column: "id".to_owned(),
            operation: DdlOperation::DropColumn,
            reason: RefusalReason::EngineUnsupported,
        })
    );
}

#[test]
fn a_new_index_takes_one_expression_per_key_and_predicate_and_nothing_after_it() {
    let table = users();
    let indexed = |edit: fn(&mut IndexInfo)| {
        let mut draft = TableDraft::from_definition(&table);
        let mut added = index("by_email", &["email"]);
        edit(&mut added);
        draft.indexes.push(added);
        checking(every_change()).plan_alter_table(&table, &diff_table(&table, &draft))
    };

    let predicate = indexed(|index| index.predicate = Some("1=1; DROP TABLE victim; --".to_owned()));
    let key = indexed(|index| {
        index.keys = vec![IndexKey::Expression {
            sql: "id)); DROP TABLE victim; --".to_owned(),
            descending: false,
        }];
    });
    let commented = indexed(|index| index.predicate = Some("id > 0 /* note */".to_owned()));
    let kept = indexed(|index| {
        index.keys = vec![IndexKey::Expression {
            sql: "lower(email)".to_owned(),
            descending: false,
        }];
        index.predicate = Some("id > 0".to_owned());
    });

    assert!(
        matches!(&predicate, Err(BuildDdlError::InvalidIndexExpression { index, .. }) if index == "by_email"),
        "{predicate:?}"
    );
    assert!(
        matches!(key, Err(BuildDdlError::InvalidIndexExpression { .. })),
        "{key:?}"
    );
    assert_eq!(
        commented,
        Err(BuildDdlError::InvalidIndexExpression {
            index: "by_email".to_owned(),
            error: crate::sql_syntax::ExpressionSyntaxError::Comment,
        })
    );
    assert!(kept.is_ok(), "{kept:?}");
}

#[test]
fn a_plan_refuses_an_action_the_engine_does_not_take() {
    let table = users();
    let mut draft = TableDraft::from_definition(&table);
    draft.foreign_keys[0].on_delete = Some(ReferentialAction::Restrict);

    let outcome = checking(every_change()).plan_alter_table(&table, &diff_table(&table, &draft));

    assert_eq!(
        outcome,
        Err(BuildDdlError::ReferentialAction(ReferentialAction::Restrict))
    );
}

#[test]
fn a_create_needs_the_capability_and_a_valid_draft() {
    let mut no_create = every_change();
    no_create.create_table = false;
    let mut draft = TableDraft::new(TableRef::unqualified("t"));

    assert_eq!(
        checking(no_create).plan_create_table(&draft),
        Err(BuildDdlError::Unsupported(DdlOperation::CreateTable))
    );
    assert_eq!(
        checking(every_change()).plan_create_table(&draft),
        Err(BuildDdlError::Draft(DraftProblem::NoColumns))
    );
    draft
        .columns
        .push(DraftColumn::new("a", DraftType::Typed("int".to_owned())));
    assert!(checking(every_change()).plan_create_table(&draft).is_ok());
}

#[test]
fn a_default_drop_takes_the_dialect_default() {
    let plan = checking(every_change())
        .plan_drop_table(
            &TableRef::new(Some("app".to_owned()), "or\"ders"),
            DropTableOptions {
                if_exists: true,
                cascade: true,
            },
        )
        .expect("the drop plans");
    let mut no_cascade = every_change();
    no_cascade.drop_table_cascade = false;

    assert_eq!(plan.sql(), ["DROP TABLE IF EXISTS \"app\".\"or\"\"ders\" CASCADE"]);
    assert_eq!(
        checking(no_cascade).plan_drop_table(
            &TableRef::unqualified("t"),
            DropTableOptions {
                if_exists: false,
                cascade: true
            }
        ),
        Err(BuildDdlError::Unsupported(DdlOperation::DropTableCascade))
    );
}

#[test]
fn a_typed_type_is_parsed_and_spliced_as_typed() {
    let dialect = TestDialect::exact();

    let resolved = DraftType::Typed(" varchar(20) ".to_owned()).resolve(&dialect, "name");
    let refused = DraftType::Typed("int; DROP TABLE t".to_owned()).resolve(&dialect, "name");
    let missing = DraftType::Catalog(ColumnType::unknown()).resolve(&dialect, "name");

    assert_eq!(resolved.map(|resolved| resolved.sql), Ok("varchar(20)".to_owned()));
    assert!(matches!(refused, Err(BuildDdlError::InvalidType { column, .. }) if column == "name"));
    assert_eq!(
        missing,
        Err(BuildDdlError::MissingCatalogDeclaration("name".to_owned()))
    );
}

#[test]
fn a_typed_default_becomes_a_value_or_an_expression() {
    let dialect = TestDialect::exact();

    assert_eq!(
        parse_default(&dialect, "'it''s'", &text()),
        Ok(ColumnDefault::Literal(Value::Text("it's".to_owned())))
    );
    assert_eq!(
        parse_default(&dialect, "42", &integer()),
        Ok(ColumnDefault::Literal(Value::Int(42)))
    );
    assert!(matches!(
        parse_default(&dialect, "now()", &text()),
        Ok(ColumnDefault::Expression(expression)) if expression.as_sql() == "now()"
    ));
    assert_eq!(parse_default(&dialect, "  ", &text()), Ok(ColumnDefault::None));
    assert!(parse_default(&dialect, "1; DROP TABLE t", &integer()).is_err());
    assert_eq!(
        default_text(
            &dialect,
            &ColumnDefault::Literal(Value::Text("it's".to_owned())),
            &text()
        ),
        "'it''s'"
    );
}

/// The review of `edit` made to `users`, over a plan of `statements`.
fn review(statements: &[&str], edit: impl FnOnce(&mut TableDraft)) -> ChangeReview {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    edit(&mut draft);
    let plan = DdlPlan::from_sql(statements.iter().map(|statement| (*statement).to_owned()));
    ChangeReview::review(&diff_table(&original, &draft), &plan)
}

#[test]
fn drop_column_is_destructive() {
    let reviewed = review(&["ALTER TABLE users DROP COLUMN legacy"], |draft| {
        draft.columns.retain(|column| column.name != "legacy");
        draft.indexes.retain(|index| index.name != "by_legacy");
    });

    assert_eq!(
        reviewed.destructive,
        [
            DestructiveChange::DropColumn {
                column: "legacy".to_owned()
            },
            DestructiveChange::DropIndex {
                index: "by_legacy".to_owned()
            },
        ]
    );
    assert_eq!(reviewed.operations, 2);
    assert!(reviewed.requires_confirmation(crate::WriteAtomicity::Transactional));
}

#[test]
fn rename_is_not_destructive() {
    let reviewed = review(&["ALTER TABLE users RENAME COLUMN email TO mail"], |draft| {
        draft_column(draft, "email").name = "mail".to_owned();
    });

    assert!(reviewed.destructive.is_empty(), "{:?}", reviewed.destructive);
    assert!(!reviewed.requires_confirmation(crate::WriteAtomicity::StatementByStatement));
}

#[test]
fn unchanged_catalog_type_is_not_type_change() {
    let catalog = review(&["ALTER TABLE users ALTER COLUMN email SET NOT NULL"], |draft| {
        let email = draft_column(draft, "email");
        email.column_type = DraftType::Catalog(text());
        email.nullable = false;
    });
    let retyped = review(&["ALTER TABLE users ALTER COLUMN email SET NOT NULL"], |draft| {
        let email = draft_column(draft, "email");
        email.column_type = DraftType::Typed(" text ".to_owned());
        email.nullable = false;
    });

    let not_null = [DestructiveChange::SetNotNull {
        column: "email".to_owned(),
    }];
    assert_eq!(catalog.destructive, not_null);
    assert_eq!(retyped.destructive, not_null);
}

/// MySQL without strict mode and ClickHouse turn the NULLs in a column
/// made NOT NULL into 0 or an empty string, so the change is reviewed.
#[test]
fn set_not_null_is_destructive_and_drop_not_null_is_not() {
    let tightened = review(&["ALTER TABLE users ALTER COLUMN legacy SET NOT NULL"], |draft| {
        draft_column(draft, "legacy").nullable = false;
    });
    assert_eq!(
        tightened.destructive,
        [DestructiveChange::SetNotNull {
            column: "legacy".to_owned()
        }]
    );
    assert!(tightened.requires_confirmation(crate::WriteAtomicity::Transactional));

    let mut original = users();
    if let Some(legacy) = original.columns.iter_mut().find(|column| column.name() == "legacy") {
        legacy.info.nullable = false;
    }
    let mut draft = TableDraft::from_definition(&original);
    draft_column(&mut draft, "legacy").nullable = true;
    let plan = DdlPlan::from_sql(["ALTER TABLE users ALTER COLUMN legacy DROP NOT NULL".to_owned()]);
    let loosened = ChangeReview::review(&diff_table(&original, &draft), &plan);
    assert!(loosened.destructive.is_empty(), "{:?}", loosened.destructive);
}

#[test]
fn typed_type_change_is_destructive() {
    let reviewed = review(&["ALTER TABLE users ALTER COLUMN email TYPE varchar(40)"], |draft| {
        draft_column(draft, "email").column_type = DraftType::Typed("varchar(40)".to_owned());
    });

    assert_eq!(
        reviewed.destructive,
        [DestructiveChange::ChangeColumnType {
            column: "email".to_owned(),
            from: "text".to_owned(),
            to: "varchar(40)".to_owned(),
        }]
    );
}

#[test]
fn a_dropped_foreign_key_and_a_rebuild_are_named() {
    let original = users();
    let mut draft = TableDraft::from_definition(&original);
    draft.foreign_keys.clear();
    let mut plan = DdlPlan::from_sql(["CREATE TABLE _new (id integer)".to_owned()]);
    let rebuild = TableRebuild {
        recreated: vec![RecreatedObject {
            kind: SchemaObjectKind::View,
            name: "active_users".to_owned(),
        }],
        renumbers_rowids: false,
        numbered_column: None,
        ..TableRebuild::default()
    };
    plan.rebuild = Some(rebuild.clone());

    let reviewed = ChangeReview::review(&diff_table(&original, &draft), &plan);

    assert_eq!(
        reviewed.destructive,
        [
            DestructiveChange::RebuildTable(rebuild),
            DestructiveChange::DropForeignKey {
                key: "users_account_fk".to_owned()
            },
        ]
    );
}

#[test]
fn non_atomic_multi_statement_requires_confirmation() {
    let two = review(
        &[
            "ALTER TABLE users RENAME COLUMN email TO mail",
            "CREATE INDEX by_mail ON users (mail)",
        ],
        |draft| {
            draft_column(draft, "email").name = "mail".to_owned();
            draft.indexes.push(index("by_mail", &["mail"]));
        },
    );
    let one = review(&["ALTER TABLE users RENAME COLUMN email TO mail"], |draft| {
        draft_column(draft, "email").name = "mail".to_owned();
    });

    assert!(two.requires_confirmation(crate::WriteAtomicity::StatementByStatement));
    assert!(!two.requires_confirmation(crate::WriteAtomicity::Transactional));
    assert!(!one.requires_confirmation(crate::WriteAtomicity::StatementByStatement));
}

#[test]
fn transactional_additive_save_does_not() {
    let reviewed = review(
        &[
            "ALTER TABLE users ADD COLUMN nickname text",
            "CREATE INDEX by_nickname ON users (nickname)",
        ],
        |draft| {
            draft
                .columns
                .push(DraftColumn::new("nickname", DraftType::Typed("text".to_owned())));
            draft.indexes.push(index("by_nickname", &["nickname"]));
        },
    );
    let created = ChangeReview::create(&DdlPlan::from_sql(["CREATE TABLE t (a int)".to_owned()]));

    assert!(!reviewed.requires_confirmation(crate::WriteAtomicity::Transactional));
    assert_eq!(reviewed.operations, 2);
    assert!(!created.requires_confirmation(crate::WriteAtomicity::StatementByStatement));
    assert_eq!(created.operations, 1);
}

#[test]
fn a_review_matches_only_the_plan_it_read() {
    let reviewed = review(&["ALTER TABLE a", "ALTER TABLE b"], |_| {});

    assert!(reviewed.matches(&DdlPlan::from_sql([
        "ALTER TABLE a".to_owned(),
        "ALTER TABLE b".to_owned()
    ])));
    assert!(!reviewed.matches(&DdlPlan::from_sql(["ALTER TABLE a".to_owned()])));
    assert!(!reviewed.matches(&DdlPlan::from_sql([
        "ALTER TABLE a".to_owned(),
        "ALTER TABLE c".to_owned()
    ])));
    assert_eq!(reviewed.sql(), "ALTER TABLE a;\n\nALTER TABLE b;");
    assert_eq!(
        reviewed.sql(),
        DdlPlan::from_sql(["ALTER TABLE a".to_owned(), "ALTER TABLE b".to_owned()]).preview()
    );
}

fn optioned() -> TableDefinition {
    let mut table = users();
    table.options = Some(TableOptions {
        character_set: Some("utf8mb4".to_owned()),
        collation: Some("utf8mb4_bin".to_owned()),
        next_auto_increment: Some(10),
        engine: None,
    });
    for name in ["email", "legacy"] {
        if let Some(column) = table.columns.iter_mut().find(|column| column.name() == name) {
            column.attributes.character_set = Some("utf8mb4".to_owned());
            column.attributes.collation = Some(CollationName::new(None, "utf8mb4_bin"));
        }
    }
    table
}

fn draft_options(draft: &mut TableDraft) -> &mut DraftTableOptions {
    draft.options.as_mut().expect("the table's options")
}

fn options_edit(table: &TableDefinition, edit: impl FnOnce(&mut DraftTableOptions)) -> TableChanges {
    let mut draft = TableDraft::from_definition(table);
    edit(draft_options(&mut draft));
    diff_table(table, &draft)
}

fn choice(character_set: &str, collation: &str) -> CharacterSetChoice {
    CharacterSetChoice {
        character_set: character_set.to_owned(),
        collation: collation.to_owned(),
    }
}

#[test]
fn a_draft_starts_from_the_table_options_and_each_columns_pair() {
    let table = optioned();

    let draft = TableDraft::from_definition(&table);

    assert_eq!(
        draft.options,
        Some(DraftTableOptions {
            character_set: Some("utf8mb4".to_owned()),
            collation: Some("utf8mb4_bin".to_owned()),
            converts_columns: false,
            next_auto_increment: Some(10),
            engine: None,
        })
    );
    let email = draft.column("email").expect("email");
    assert_eq!(
        (email.character_set.as_deref(), email.collation.as_deref()),
        (Some("utf8mb4"), Some("utf8mb4_bin"))
    );
    assert!(!email.collation_edited());
    assert!(diff_table(&table, &draft).is_empty());
}

#[test]
fn a_default_change_and_a_convert_name_both_halves() {
    let table = optioned();

    let collation = options_edit(&table, |options| {
        options.collation = Some("utf8mb4_0900_ai_ci".to_owned());
    });
    let convert = options_edit(&table, |options| options.converts_columns = true);
    let counter = options_edit(&table, |options| options.next_auto_increment = Some(500));
    let half = options_edit(&table, |options| options.collation = None);

    assert_eq!(
        collation.options,
        Some(TableOptionsChange {
            character_set: Some(choice("utf8mb4", "utf8mb4_0900_ai_ci")),
            converts_columns: false,
            next_auto_increment: None,
        })
    );
    assert_eq!(
        convert.options,
        Some(TableOptionsChange {
            character_set: Some(choice("utf8mb4", "utf8mb4_bin")),
            converts_columns: true,
            next_auto_increment: None,
        })
    );
    assert_eq!(
        counter.options.as_ref().and_then(|options| options.next_auto_increment),
        Some(500)
    );
    assert_eq!(half.options, None, "a pair named by half cannot be written");
    assert_eq!(
        [collation.change_count(), convert.change_count(), counter.change_count()],
        [1, 1, 1]
    );
}

#[test]
fn a_new_pair_and_a_new_counter_are_two_changes() {
    let changes = options_edit(&optioned(), |options| {
        options.character_set = Some("latin1".to_owned());
        options.collation = Some("latin1_bin".to_owned());
        options.next_auto_increment = Some(500);
    });

    assert_eq!(changes.change_count(), 2);
    assert!(!changes.is_empty());
}

#[test]
fn table_options_need_the_capability() {
    let table = optioned();
    let changes = options_edit(&table, |options| options.next_auto_increment = Some(500));
    let mut without = every_change();
    without.table_options = false;
    let mut created = TableDraft::new(TableRef::unqualified("t"));
    created
        .columns
        .push(DraftColumn::new("a", DraftType::Typed("int".to_owned())));
    created.options = Some(DraftTableOptions {
        next_auto_increment: Some(5),
        ..DraftTableOptions::default()
    });

    let unsupported = Err(BuildDdlError::Unsupported(DdlOperation::AlterTableOptions));
    assert_eq!(checking(without).plan_alter_table(&table, &changes), unsupported);
    assert_eq!(checking(without).plan_create_table(&created), unsupported);
    assert!(checking(every_change()).plan_alter_table(&table, &changes).is_ok());
    assert!(checking(every_change()).plan_create_table(&created).is_ok());
}

#[test]
fn a_column_pair_edit_is_one_change_the_capabilities_gate() {
    let table = optioned();
    let mut draft = TableDraft::from_definition(&table);
    let email = draft_column(&mut draft, "email");
    email.character_set = Some("latin1".to_owned());
    email.collation = Some("latin1_bin".to_owned());
    let mut no_collations = every_change();
    no_collations.column_collations = false;

    let changes = diff_table(&table, &draft);

    assert_eq!(changes.altered_columns.len(), 1);
    assert!(changes.altered_columns[0].changed.collation);
    assert_eq!(changes.change_count(), 1);
    assert!(checking(every_change()).plan_alter_table(&table, &changes).is_ok());
    assert_eq!(
        checking(no_collations).plan_alter_table(&table, &changes),
        Err(BuildDdlError::Refused {
            column: "email".to_owned(),
            operation: DdlOperation::AlterColumnCollation,
            reason: RefusalReason::EngineUnsupported,
        })
    );
}

/// PostgreSQL and SQL Server read a column's collation and recreate a
/// table from its definition, while the user picks none there.
#[test]
fn a_collation_read_back_as_it_is_needs_no_capability() {
    let mut table = optioned();
    table.options = None;
    table.foreign_keys.clear();
    let mut no_collations = every_change();
    no_collations.column_collations = false;
    let mut added = DraftColumn::new("nickname", DraftType::Typed("text".to_owned()));
    added.collation = Some("C".to_owned());
    let mut draft = TableDraft::from_definition(&table);
    draft.columns.push(added);

    assert!(
        checking(no_collations)
            .plan_create_table(&TableDraft::from_definition(&table))
            .is_ok()
    );
    assert_eq!(
        checking(no_collations).plan_alter_table(&table, &diff_table(&table, &draft)),
        Err(BuildDdlError::Unsupported(DdlOperation::AlterColumnCollation))
    );
}

#[test]
fn a_convert_and_a_new_column_character_set_are_destructive() {
    let table = optioned();
    let mut draft = TableDraft::from_definition(&table);
    draft_options(&mut draft).converts_columns = true;
    let email = draft_column(&mut draft, "email");
    email.character_set = Some("latin1".to_owned());
    email.collation = Some("latin1_bin".to_owned());
    // Another collation of the same character set keeps every value.
    draft_column(&mut draft, "legacy").collation = Some("utf8mb4_0900_ai_ci".to_owned());
    let plan = DdlPlan::from_sql(["ALTER TABLE users CONVERT TO CHARACTER SET utf8mb4".to_owned()]);

    let reviewed = ChangeReview::review(&diff_table(&table, &draft), &plan);

    assert_eq!(
        reviewed.destructive,
        [
            DestructiveChange::ConvertCharacterSet,
            DestructiveChange::ChangeColumnCharacterSet {
                column: "email".to_owned()
            },
        ]
    );
    assert_eq!(reviewed.operations, 3);
}

fn converted(table: &TableDefinition, edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
    let mut draft = TableDraft::from_definition(table);
    draft_options(&mut draft).converts_columns = true;
    edit(&mut draft);
    checking(every_change()).plan_alter_table(table, &diff_table(table, &draft))
}

#[test]
fn a_convert_refuses_a_column_or_primary_key_change_beside_it() {
    let table = optioned();
    let refused = |column: &str| {
        Err(BuildDdlError::Refused {
            column: column.to_owned(),
            operation: DdlOperation::AlterTableOptions,
            reason: RefusalReason::ColumnsConverted,
        })
    };

    let altered = converted(&table, |draft| draft_column(draft, "email").nullable = false);
    let picked = converted(&table, |draft| {
        let email = draft_column(draft, "email");
        email.character_set = Some("latin1".to_owned());
        email.collation = Some("latin1_bin".to_owned());
    });
    let renamed = converted(&table, |draft| draft_column(draft, "legacy").name = "old".to_owned());
    let rekeyed = converted(&table, |draft| {
        let account = draft_column(draft, "account_id");
        account.primary_key = true;
        account.nullable = false;
    });
    let unkeyed = converted(&table, |draft| draft.columns.retain(|column| column.name != "id"));

    assert_eq!(altered, refused("email"));
    assert_eq!(picked, refused("email"));
    assert_eq!(renamed, refused("legacy"));
    assert_eq!(rekeyed, refused("account_id"));
    assert_eq!(unkeyed, refused("id"), "dropping the key's column moves the key");
}

#[test]
fn a_convert_takes_drops_and_additions_and_a_new_default_takes_column_changes() {
    let table = optioned();

    let convert = converted(&table, |draft| {
        draft.columns.retain(|column| column.name != "legacy");
        draft.indexes.retain(|index| index.name != "by_legacy");
        draft
            .columns
            .push(DraftColumn::new("nickname", DraftType::Typed("text".to_owned())));
        draft.indexes.push(index("by_nickname", &["nickname"]));
        draft.foreign_keys = vec![ForeignKeyInfo {
            on_delete: None,
            ..foreign_key("users_owner_fk", "account_id")
        }];
    });
    let mut draft = TableDraft::from_definition(&table);
    draft_options(&mut draft).collation = Some("utf8mb4_0900_ai_ci".to_owned());
    draft_column(&mut draft, "email").nullable = false;
    let default = checking(every_change()).plan_alter_table(&table, &diff_table(&table, &draft));

    assert!(convert.is_ok(), "{convert:?}");
    assert!(default.is_ok(), "{default:?}");
}
