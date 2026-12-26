use std::sync::Arc;

use tablepro_core::Value;
use tablepro_core::column::{ColumnOrigin, ColumnType, ResultColumn};

use crate::catalog::storage_class_type;

/// The columns of a result, some without a type yet: SQLite names none
/// for an expression, and the value its first row holds is all there is
/// to say.
#[derive(Debug, Clone, Default)]
pub struct PendingColumns(Vec<PendingColumn>);

#[derive(Debug, Clone)]
struct PendingColumn {
    name: String,
    column_type: Option<ColumnType>,
    origin: Option<ColumnOrigin>,
}

impl PendingColumns {
    pub fn new(columns: impl IntoIterator<Item = (String, Option<ColumnType>)>) -> Self {
        Self(
            columns
                .into_iter()
                .map(|(name, column_type)| PendingColumn {
                    name,
                    column_type,
                    origin: None,
                })
                .collect(),
        )
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn is_resolved(&self) -> bool {
        self.0.iter().all(|column| column.column_type.is_some())
    }

    /// One origin for each column, in their order.
    pub fn set_origins(&mut self, origins: Vec<Option<ColumnOrigin>>) {
        for (column, origin) in self.0.iter_mut().zip(origins) {
            column.origin = origin;
        }
    }

    /// Give each column still without a type the type of the value the
    /// first row holds there.
    pub fn resolve(&mut self, row: &[Value]) {
        for (column, value) in self.0.iter_mut().zip(row) {
            if column.column_type.is_none() && !value.is_null() {
                column.column_type = Some(storage_class_type(value));
            }
        }
    }

    pub fn finish(self) -> Vec<ResultColumn> {
        self.0
            .into_iter()
            .map(|column| {
                let column_type = column.column_type.unwrap_or_else(|| storage_class_type(&Value::Null));
                ResultColumn::new(column.name, column_type).with_origin(column.origin)
            })
            .collect()
    }

    pub fn shared(&self) -> Arc<[ResultColumn]> {
        self.clone().finish().into()
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::ColumnKind;

    use super::*;

    #[test]
    fn an_expression_takes_the_type_of_its_first_value() {
        let mut columns = PendingColumns::new([("total".to_owned(), None), ("note".to_owned(), None)]);
        assert!(!columns.is_resolved());

        columns.resolve(&[Value::Float64(1.5), Value::Null]);
        let finished = columns.finish();

        assert!(matches!(finished[0].column_type.kind, ColumnKind::Float(_)));
        assert_eq!(finished[1].column_type.kind, ColumnKind::Other, "a NULL says nothing");
    }
}
