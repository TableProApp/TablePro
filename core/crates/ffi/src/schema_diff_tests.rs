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
fn empty_comparison_reports_no_changes() {
    let comparison = SchemaComparison {
        diff: tablepro_core::schema_diff::SchemaDiff::default(),
        plan: tablepro_core::schema_diff::SchemaSyncPlan::default(),
    };
    let result = SchemaComparisonResult::from_comparison(comparison, tablepro_core::WriteAtomicity::Transactional);
    assert!(!result.has_changes);
    assert!(!result.requires_confirmation);
    assert!(result.tables.is_empty());
    assert!(result.steps.is_empty());
    assert!(result.refused.is_empty());
    assert!(result.script.is_empty());
}
