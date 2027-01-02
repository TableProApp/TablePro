use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType};
use tablepro_core::ddl::{
    BuildDdlError, ChangeReview, ChangedAttributes, ColumnAttributes, ColumnDefinition, DdlPlan, DraftColumn,
};
use tablepro_core::meta::TableRef;
use tablepro_core::schema_diff::{ColumnFacet, SchemaDiffNote, SchemaDiffOptions, TableDiffStatus, UnreadableSide};

use super::*;

#[test]
fn options_default_ignores_environment_drift() {
    let arg = SchemaDiffOptionsArg::default();
    let core: SchemaDiffOptions = arg.into();
    assert_eq!(core, SchemaDiffOptions::default());
    assert!(core.ignore_identifier_case);
    assert!(core.ignore_column_order);
    assert!(core.ignore_comments);
    assert!(core.ignore_collation);
    assert!(core.ignore_auto_increment_seed);
}

#[test]
fn statuses_and_notes_map_losslessly() {
    assert_eq!(
        status_tag(TableDiffStatus::Unreadable(UnreadableSide::Both)),
        TableDiffStatusTag::Unreadable {
            side: UnreadableSideTag::Both
        }
    );
    assert_eq!(
        status_tag(TableDiffStatus::OnlyInSource),
        TableDiffStatusTag::OnlyInSource
    );
    assert_eq!(
        note_tag(&SchemaDiffNote::ColumnDiffers {
            column: "price".to_owned(),
            facet: ColumnFacet::Check,
        }),
        SchemaDiffNoteTag::ColumnDiffers {
            column: "price".to_owned(),
            facet: ColumnFacetTag::Check,
        }
    );
    assert_eq!(
        note_tag(&SchemaDiffNote::PrimaryKeyOptionsDiffer),
        SchemaDiffNoteTag::PrimaryKeyOptionsDiffer
    );
}

#[test]
fn error_mapping_preserves_stable_codes() {
    let unsupported = schema_diff_error(SchemaDiffError::UnsupportedEngine("Redis".to_owned()));
    assert_eq!(unsupported.code(), "schema_diff.unsupported_engine");

    let mismatch = schema_diff_error(SchemaDiffError::EngineMismatch {
        source_engine: "PostgreSQL".to_owned(),
        target_engine: "CockroachDB".to_owned(),
    });
    assert_eq!(mismatch.code(), "schema_diff.engine_mismatch");
}

#[test]
fn a_failed_read_says_whose_it_is_ahead_of_its_own_codes() {
    use tablepro_session::OperationError;

    let sides = [
        (SchemaDiffError::Source(OperationError::Closed), "schema_diff.source"),
        (SchemaDiffError::Target(OperationError::Closed), "schema_diff.target"),
    ];
    for (error, side) in sides {
        let CoreError::Failed { info } = schema_diff_error(error) else {
            panic!("a closed session is a failure");
        };
        assert_eq!(info.codes[0], side);
        assert_eq!(info.code, OperationError::Closed.code());
    }
    let cancelled = schema_diff_error(SchemaDiffError::Source(OperationError::Cancelled));
    assert!(matches!(cancelled, CoreError::Cancelled));
}

#[test]
fn empty_comparison_reports_no_changes() {
    let comparison = SchemaComparison {
        diff: tablepro_core::schema_diff::SchemaDiff::default(),
        plan: tablepro_core::schema_diff::SchemaSyncPlan::default(),
        script: String::new(),
        step_scripts: Vec::new(),
        script_undoes_itself: false,
    };
    let result = SchemaComparisonResult::from_comparison(comparison, tablepro_core::WriteAtomicity::Transactional);
    assert!(!result.has_changes);
    assert!(!result.requires_confirmation);
    assert!(result.tables.is_empty());
    assert!(result.steps.is_empty());
    assert!(result.refused.is_empty());
    assert!(result.script.is_empty());
}

fn definition(name: &str, type_name: &str) -> ColumnDefinition {
    ColumnDefinition::new(
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType::untyped_text(type_name),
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

#[test]
fn each_change_of_a_table_is_named() {
    let original = definition("price", "integer");
    let mut draft = DraftColumn::from_definition(original.clone());
    draft.column_type = DraftType::Typed("numeric(10, 2)".to_owned());
    let changes = TableChanges {
        dropped_columns: vec![definition("legacy", "text")],
        added_columns: vec![DraftColumn::new("email", DraftType::Typed("text".to_owned()))],
        altered_columns: vec![ColumnAlteration {
            original,
            draft,
            changed: ChangedAttributes {
                column_type: true,
                nullability: true,
                primary_key: true,
                ..ChangedAttributes::default()
            },
        }],
        ..TableChanges::default()
    };

    assert_eq!(
        change_tags(&changes),
        [
            TableChangeTag::ColumnDropped {
                column: "legacy".to_owned()
            },
            TableChangeTag::ColumnAdded {
                column: "email".to_owned(),
                type_text: "text".to_owned()
            },
            TableChangeTag::ColumnTypeChanged {
                column: "price".to_owned(),
                from: "integer".to_owned(),
                to: "numeric(10, 2)".to_owned()
            },
            TableChangeTag::ColumnChanged {
                column: "price".to_owned(),
                attribute: ColumnAttributeTag::Nullability
            },
        ]
    );
}

#[test]
fn a_step_says_which_table_goes() {
    let table = TableRef::new(Some("public".to_owned()), "old");
    let plan = DdlPlan::from_sql(["DROP TABLE public.old".to_owned()]);
    let step = SyncStep {
        review: ChangeReview::drop_table(&table, &plan),
        action: SyncAction::Drop,
        table,
        plan,
    };

    let info = SyncStepInfo::new(&step, "-- DROP TABLE public.old;".to_owned());

    assert_eq!(info.action, SyncActionTag::Drop);
    assert_eq!(info.script, "-- DROP TABLE public.old;");
    assert_eq!(
        info.destructive,
        [DestructiveChangeTag::DropTable {
            table: "old".to_owned()
        }]
    );
}

#[test]
fn a_refusal_keeps_its_reason() {
    let table = TableRef::new(None, "orders");
    let tag = |refusal| {
        RefusedTableInfo::from(RefusedTable {
            table: table.clone(),
            refusal,
        })
        .refusal
    };

    assert_eq!(
        tag(SyncRefusal::ReferencedBy(vec!["fk_items".to_owned()])),
        SyncRefusalTag::ReferencedBy {
            keys: vec!["fk_items".to_owned()]
        }
    );
    assert_eq!(
        tag(SyncRefusal::DependsOn(TableRef::new(None, "customers"))),
        SyncRefusalTag::DependsOn {
            table: TableRef::new(None, "customers").into()
        }
    );
    assert_eq!(tag(SyncRefusal::Partitioned), SyncRefusalTag::Partitioned);
    assert!(matches!(
        tag(SyncRefusal::Build(BuildDdlError::Unsupported(
            DdlOperation::SetColumnComment
        ))),
        SyncRefusalTag::Build { .. }
    ));
}
