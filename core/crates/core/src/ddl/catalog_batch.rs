use thiserror::Error;

use super::{
    BuildDdlError, DdlOperation, DdlPlan, DropTableOptions, DroppableObject, TruncateTableOptions, plan_drop_object,
    plan_truncate_table,
};
use crate::dialect::SqlDialect;
use crate::meta::TableRef;
use crate::write_batch::{WriteBatch, WriteKind};

/// Kind of table or object change that can wait for Save in a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatalogBatchKind {
    TruncateTable,
    DropTable,
    DropObject(DroppableObject),
}

impl CatalogBatchKind {
    /// Execution order among staged changes: truncates first, then views and
    /// foreign tables that can read a table, then tables, then sequences.
    pub fn rank(self) -> u8 {
        match self {
            Self::TruncateTable => 0,
            Self::DropObject(
                DroppableObject::View | DroppableObject::MaterializedView | DroppableObject::ForeignTable,
            ) => 1,
            Self::DropTable => 2,
            Self::DropObject(DroppableObject::Sequence) => 3,
        }
    }

    pub fn is_drop(self) -> bool {
        !matches!(self, Self::TruncateTable)
    }
}

/// A table or object change held until Save and run with others as one write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogBatchOp {
    TruncateTable {
        table: TableRef,
        options: TruncateTableOptions,
    },
    DropTable {
        table: TableRef,
        cascade: bool,
    },
    DropObject {
        object: DroppableObject,
        table: TableRef,
        cascade: bool,
    },
}

impl CatalogBatchOp {
    pub fn kind(&self) -> CatalogBatchKind {
        match self {
            Self::TruncateTable { .. } => CatalogBatchKind::TruncateTable,
            Self::DropTable { .. } => CatalogBatchKind::DropTable,
            Self::DropObject { object, .. } => CatalogBatchKind::DropObject(*object),
        }
    }

    pub fn batch_rank(&self) -> u8 {
        self.kind().rank()
    }

    pub fn is_drop(&self) -> bool {
        self.kind().is_drop()
    }

    pub fn target(&self) -> &TableRef {
        match self {
            Self::TruncateTable { table, .. } | Self::DropTable { table, .. } | Self::DropObject { table, .. } => table,
        }
    }

    /// `after_drop`: an earlier drop in the same write can take this object with it.
    pub fn plan(&self, dialect: &dyn SqlDialect, after_drop: bool) -> Result<DdlPlan, BuildDdlError> {
        match self {
            Self::TruncateTable { table, options } => plan_truncate_table(dialect, table, options),
            Self::DropTable { table, cascade } => {
                let options = DropTableOptions {
                    if_exists: after_drop,
                    cascade: *cascade,
                };
                dialect
                    .ddl()
                    .ok_or(BuildDdlError::Unsupported(DdlOperation::DropTable))?
                    .plan_drop_table(table, options)
            }
            Self::DropObject { object, table, cascade } => {
                let options = DropTableOptions {
                    if_exists: after_drop,
                    cascade: *cascade,
                };
                plan_drop_object(dialect, *object, table, options)
            }
        }
    }
}

/// Errors from planning a batch of staged catalog changes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CatalogBatchError {
    #[error("no change was given")]
    Empty,
    #[error("only emptying and dropping tables and objects run together, in one write")]
    NotBatchable,
    #[error(transparent)]
    Build(#[from] BuildDdlError),
}

/// An ordered, validated batch of catalog changes planned for one dialect.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogBatchPlan {
    /// Original index of each operation, in execution order.
    pub order: Vec<u32>,
    pub plans: Vec<DdlPlan>,
    pub target: TableRef,
}

impl CatalogBatchPlan {
    pub fn statements(&self) -> Vec<String> {
        self.plans.iter().flat_map(DdlPlan::sql).map(str::to_owned).collect()
    }

    pub fn preview(&self) -> String {
        super::ddl_plan::script(self.plans.iter().flat_map(DdlPlan::sql))
    }

    pub fn sizes(&self) -> Vec<usize> {
        self.plans.iter().map(DdlPlan::len).collect()
    }

    pub fn write_kind(&self) -> WriteKind {
        self.plans.first().map_or(WriteKind::SchemaChanges, |plan| plan.kind)
    }

    pub fn into_write_batch(self) -> WriteBatch {
        combine_write_batch(self.plans, self.target)
    }
}

/// Stable-sort items by `rank`, returning `(original_indices, ordered_items)`.
/// Returns `None` if any item cannot run in a batch.
pub fn order_catalog_batch<T>(items: Vec<T>, rank: impl Fn(&T) -> Option<u8>) -> Option<(Vec<u32>, Vec<T>)> {
    let mut ordered = items
        .into_iter()
        .zip(0_u32..)
        .map(|(item, given)| rank(&item).map(|r| (r, given, item)))
        .collect::<Option<Vec<_>>>()?;
    ordered.sort_by_key(|(r, _, _)| *r);
    Some(ordered.into_iter().map(|(_, given, item)| (given, item)).unzip())
}

/// Order and plan a non-empty list of staged catalog changes as one write batch.
pub fn plan_catalog_batch(
    operations: &[CatalogBatchOp],
    dialect: &dyn SqlDialect,
) -> Result<(Vec<u32>, Vec<CatalogBatchOp>, CatalogBatchPlan), CatalogBatchError> {
    if operations.is_empty() {
        return Err(CatalogBatchError::Empty);
    }
    let (order, ordered) =
        order_catalog_batch(operations.to_vec(), |op| Some(op.batch_rank())).ok_or(CatalogBatchError::NotBatchable)?;
    let plans = plan_catalog_ops(&ordered, dialect)?;
    if !one_write_holds(&plans) {
        return Err(CatalogBatchError::NotBatchable);
    }
    let target = ordered
        .first()
        .map(|op| op.target().clone())
        .ok_or(CatalogBatchError::Empty)?;
    let batch = CatalogBatchPlan {
        order: order.clone(),
        plans,
        target,
    };
    Ok((order, ordered, batch))
}

/// Plan already-ordered operations. A drop after another drop sets `IF EXISTS`
/// because PostgreSQL drops a table's owned sequence with the table, and CASCADE
/// drops dependents, so a later staged drop would otherwise fail the whole write.
pub fn plan_catalog_ops(
    operations: &[CatalogBatchOp],
    dialect: &dyn SqlDialect,
) -> Result<Vec<DdlPlan>, BuildDdlError> {
    let mut dropped = false;
    operations
        .iter()
        .map(|operation| {
            let drops = operation.is_drop();
            let plan = operation.plan(dialect, dropped && drops);
            dropped |= drops;
            plan
        })
        .collect()
}

/// One write wraps the plans only when they share how it is wrapped and what it does to foreign keys.
pub fn one_write_holds(plans: &[DdlPlan]) -> bool {
    plans
        .windows(2)
        .all(|pair| pair[0].kind == pair[1].kind && pair[0].foreign_keys == pair[1].foreign_keys)
}

/// Combine plans into one `WriteBatch`. Each plan keeps its own precondition on its own first statement.
pub fn combine_write_batch(plans: Vec<DdlPlan>, target: TableRef) -> WriteBatch {
    let kind = plans.first().map_or(WriteKind::SchemaChanges, |plan| plan.kind);
    let foreign_keys = plans.first().map(|plan| plan.foreign_keys.clone()).unwrap_or_default();
    let steps = plans.into_iter().flat_map(DdlPlan::into_steps).collect();
    WriteBatch::new(kind, target, steps, foreign_keys)
}

/// Count how many operations landed whole given the first `applied` statements.
pub fn landed_operations(sizes: &[usize], applied: usize) -> u32 {
    let mut sent = 0;
    let count = sizes
        .iter()
        .take_while(|size| {
            sent += **size;
            sent <= applied
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::{CatalogCapabilities, DdlCapabilities, DdlDialect, TableChanges, TableDefinition, TableDraft};
    use crate::dialect::TestDialect;
    use crate::foreign_key_mode::ForeignKeyMode;
    use crate::meta::TableRef;

    #[derive(Debug)]
    struct BatchDdl {
        capabilities: DdlCapabilities,
        catalog: CatalogCapabilities,
        sql: TestDialect,
    }

    impl DdlDialect for BatchDdl {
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

        fn plan_create_table(&self, _draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
            Ok(DdlPlan::from_sql(Vec::new()))
        }

        fn plan_alter_table(
            &self,
            _original: &TableDefinition,
            _changes: &TableChanges,
        ) -> Result<DdlPlan, BuildDdlError> {
            Ok(DdlPlan::from_sql(Vec::new()))
        }

        fn catalog_capabilities(&self) -> CatalogCapabilities {
            self.catalog
        }
    }

    impl SqlDialect for BatchDdl {
        fn capabilities(&self) -> crate::dialect::DialectCapabilities {
            self.sql.capabilities()
        }

        fn grammar(&self) -> crate::sql_syntax::SqlGrammar {
            self.sql.grammar()
        }

        fn quote_identifier(&self, name: &str) -> String {
            self.sql.quote_identifier(name)
        }

        fn placeholder(
            &self,
            ordinal: usize,
            value: crate::value::Value,
            target: crate::dialect::BindTarget<'_>,
        ) -> Result<crate::dialect::Placeholder, crate::dialect::BindError> {
            self.sql.placeholder(ordinal, value, target)
        }

        fn literal(
            &self,
            value: &crate::value::Value,
            column: &crate::column::ColumnType,
        ) -> Result<String, crate::dialect::LiteralError> {
            self.sql.literal(value, column)
        }

        fn escape_like_text(&self, text: &str) -> String {
            self.sql.escape_like_text(text)
        }

        fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
            self.sql.row_window(order_by, limit, offset)
        }

        fn row_value_after(
            &self,
            key_sql: &[String],
            markers: &[String],
            direction: crate::dialect::KeysetDirection,
        ) -> String {
            self.sql.row_value_after(key_sql, markers, direction)
        }

        fn engine_row_id(&self, id: crate::meta::EngineRowId) -> Option<String> {
            self.sql.engine_row_id(id)
        }

        fn engine_row_id_column(&self, part: crate::meta::EngineRowIdPart) -> Option<String> {
            self.sql.engine_row_id_column(part)
        }

        fn parse_type(&self, text: &str) -> Result<crate::column::ColumnType, crate::sql_syntax::TypeSyntaxError> {
            self.sql.parse_type(text)
        }

        fn parse_expression(
            &self,
            text: &str,
        ) -> Result<crate::column::SqlExpression, crate::sql_syntax::ExpressionSyntaxError> {
            self.sql.parse_expression(text)
        }

        fn history_recording(&self, sql: &str) -> crate::sql_syntax::HistoryRecording {
            self.sql.history_recording(sql)
        }

        fn ddl(&self) -> Option<&dyn DdlDialect> {
            Some(self)
        }
    }

    fn dialect() -> BatchDdl {
        BatchDdl {
            capabilities: DdlCapabilities::default(),
            catalog: CatalogCapabilities {
                truncate_table: true,
                drop_view: true,
                drop_materialized_view: true,
                drop_foreign_table: true,
                drop_sequence: true,
                ..CatalogCapabilities::default()
            },
            sql: TestDialect::exact(),
        }
    }

    fn table(name: &str) -> TableRef {
        TableRef::unqualified(name)
    }

    #[test]
    fn batch_orders_by_rank_and_keeps_given_order_within_each_rank() {
        let ops = vec![
            CatalogBatchOp::DropObject {
                object: DroppableObject::Sequence,
                table: table("seq_a"),
                cascade: false,
            },
            CatalogBatchOp::DropTable {
                table: table("tbl_a"),
                cascade: false,
            },
            CatalogBatchOp::DropObject {
                object: DroppableObject::View,
                table: table("view_a"),
                cascade: false,
            },
            CatalogBatchOp::TruncateTable {
                table: table("trunc_a"),
                options: TruncateTableOptions::default(),
            },
            CatalogBatchOp::DropTable {
                table: table("tbl_b"),
                cascade: false,
            },
            CatalogBatchOp::TruncateTable {
                table: table("trunc_b"),
                options: TruncateTableOptions::default(),
            },
            CatalogBatchOp::DropObject {
                object: DroppableObject::MaterializedView,
                table: table("mat_a"),
                cascade: false,
            },
            CatalogBatchOp::DropObject {
                object: DroppableObject::ForeignTable,
                table: table("ft_a"),
                cascade: false,
            },
        ];

        let (order, ordered, plan) = plan_catalog_batch(&ops, &dialect()).expect("a planned batch");

        assert_eq!(order, vec![3, 5, 2, 6, 7, 1, 4, 0]);
        let names: Vec<&str> = ordered.iter().map(|op| op.target().name.as_str()).collect();
        assert_eq!(
            names,
            [
                "trunc_a", "trunc_b", "view_a", "mat_a", "ft_a", "tbl_a", "tbl_b", "seq_a"
            ]
        );
        assert_eq!(plan.target, table("trunc_a"));
        assert_eq!(plan.sizes(), vec![1; 8]);
        assert_eq!(
            plan.statements(),
            [
                "TRUNCATE TABLE \"trunc_a\"",
                "TRUNCATE TABLE \"trunc_b\"",
                "DROP VIEW \"view_a\"",
                "DROP MATERIALIZED VIEW IF EXISTS \"mat_a\"",
                "DROP FOREIGN TABLE IF EXISTS \"ft_a\"",
                "DROP TABLE IF EXISTS \"tbl_a\"",
                "DROP TABLE IF EXISTS \"tbl_b\"",
                "DROP SEQUENCE IF EXISTS \"seq_a\"",
            ]
        );
    }

    #[test]
    fn empty_batch_is_refused() {
        assert_eq!(plan_catalog_batch(&[], &dialect()), Err(CatalogBatchError::Empty));
    }

    #[test]
    fn order_catalog_batch_refuses_unbatchable_items() {
        let items = vec![Some(2_u8), None, Some(0_u8)];
        assert_eq!(order_catalog_batch(items, |item| *item), None);
    }

    #[test]
    fn subsequent_drops_use_if_exists_even_after_a_truncate() {
        let ops = vec![
            CatalogBatchOp::TruncateTable {
                table: table("t1"),
                options: TruncateTableOptions::default(),
            },
            CatalogBatchOp::DropTable {
                table: table("t2"),
                cascade: false,
            },
            CatalogBatchOp::DropTable {
                table: table("t3"),
                cascade: false,
            },
        ];

        let plans = plan_catalog_ops(&ops, &dialect()).expect("plans");
        let sql: Vec<&str> = plans.iter().flat_map(DdlPlan::sql).collect();
        assert_eq!(
            sql,
            [
                "TRUNCATE TABLE \"t1\"",
                "DROP TABLE \"t2\"",
                "DROP TABLE IF EXISTS \"t3\"",
            ]
        );
    }

    #[test]
    fn one_write_holds_requires_matching_kind_and_foreign_key_mode() {
        let schema = DdlPlan::from_sql(["DROP TABLE t1".to_owned()]);
        let database = DdlPlan::for_databases(["DROP DATABASE d1".to_owned()]);
        let mut suspended = DdlPlan::from_sql(["DROP TABLE t2".to_owned()]);
        suspended.foreign_keys = ForeignKeyMode::SuspendedThenVerified { checks: Vec::new() };

        assert!(one_write_holds(&[schema.clone(), schema.clone()]));
        assert!(!one_write_holds(&[schema.clone(), database]));
        assert!(!one_write_holds(&[schema, suspended]));
    }

    #[test]
    fn landed_operations_counts_only_whole_operations() {
        assert_eq!(
            [0, 1, 2, 3, 4].map(|applied| landed_operations(&[1, 2, 1], applied)),
            [0, 1, 1, 2, 3]
        );
        assert_eq!(landed_operations(&[], 5), 0);
    }
}
