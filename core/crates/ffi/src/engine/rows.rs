use tablepro_core::app_sql::{
    self, AppCellInput, AppColumn, AppRowChange, AppRowEdit, AppRowRefusal, AppRowWrite, AppValue,
};

use super::session::EngineSession;
use super::value::EngineValue;
use crate::catalog::TableName;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineColumn {
    pub name: String,
    // As the catalog spells it. Without one a value is written and compared as text.
    pub type_name: Option<String>,
    // An identity or a computed column, which takes no value.
    #[uniffi(default = false)]
    pub server_owned: bool,
    // False where the app shows less of a value than the column holds, so it can't be compared with it, in a key either.
    #[uniffi(default = true)]
    pub finds_row: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineCell {
    Value { value: EngineValue },
    Default,
    // An expression the app has checked, such as SYSDATE.
    Expression { sql: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineCellEdit {
    pub column: String,
    pub cell: EngineCell,
}

// `row` is the app's own number for the change, which the write and the refusal give back. `original` is the row as it
// was read, one value to a column.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineRowChange {
    Insert {
        row: i64,
        cells: Vec<EngineCell>,
    },
    Update {
        row: i64,
        cells: Vec<EngineCellEdit>,
        original: Option<Vec<EngineValue>>,
    },
    Delete {
        row: i64,
        original: Option<Vec<EngineValue>>,
    },
}

// One statement for `run`, with a `?` for each parameter.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineRowWrite {
    pub sql: String,
    pub parameters: Vec<EngineValue>,
    pub rows: Vec<i64>,
    // How many rows it has to change. Another number means a row was changed or deleted since it was read.
    pub expected_rows: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum EngineRowRefusal {
    #[error("the server fills in {column}")]
    ServerOwned { row: i64, column: String },
    #[error("the row's key was not read")]
    KeyNotLoaded { row: i64 },
    #[error("nothing tells the row from another")]
    NoIdentity { row: i64 },
    // The app shows less of this column than it holds, or the table has no key and the column's type has no `=`.
    #[error("{column} cannot be compared to find the row")]
    NotComparable { row: i64, column: String },
    #[error("{column} takes no value written as this one is")]
    Unwritable { row: i64, column: String },
    #[error("there is no insert that names no value")]
    NoValues { row: i64 },
}

#[uniffi::export]
impl EngineSession {
    // The statements in the order to run them. Deletes that follow each other share one. With no `key` a row is found
    // by all it held, and one row alone changes where several are alike.
    pub fn row_writes(
        &self,
        table: TableName,
        columns: Vec<EngineColumn>,
        key: Vec<String>,
        changes: Vec<EngineRowChange>,
    ) -> Result<Vec<EngineRowWrite>, EngineRowRefusal> {
        let columns: Vec<AppColumn> = columns
            .into_iter()
            .map(|column| AppColumn {
                name: column.name,
                type_name: column.type_name,
                server_owned: column.server_owned,
                finds_row: column.finds_row,
            })
            .collect();
        let changes: Vec<AppRowChange> = changes.into_iter().map(Into::into).collect();
        let dialect = self.shared.connection.dialect();
        let writes = app_sql::row_writes(&*dialect, &table.into(), &columns, &key, &changes)?;
        Ok(writes.into_iter().map(Into::into).collect())
    }
}

impl From<EngineCell> for AppCellInput {
    fn from(cell: EngineCell) -> Self {
        match cell {
            EngineCell::Value { value } => Self::Value(value.into()),
            EngineCell::Default => Self::Default,
            EngineCell::Expression { sql } => Self::Expression(sql),
        }
    }
}

impl From<EngineRowChange> for AppRowChange {
    fn from(change: EngineRowChange) -> Self {
        let values = |original: Option<Vec<EngineValue>>| {
            original.map(|values| values.into_iter().map(AppValue::from).collect::<Vec<_>>())
        };
        match change {
            EngineRowChange::Insert { row, cells } => Self {
                row,
                edit: AppRowEdit::Insert {
                    cells: cells.into_iter().map(Into::into).collect(),
                },
            },
            EngineRowChange::Update { row, cells, original } => Self {
                row,
                edit: AppRowEdit::Update {
                    cells: cells.into_iter().map(|edit| (edit.column, edit.cell.into())).collect(),
                    original: values(original),
                },
            },
            EngineRowChange::Delete { row, original } => Self {
                row,
                edit: AppRowEdit::Delete {
                    original: values(original),
                },
            },
        }
    }
}

impl From<AppRowWrite> for EngineRowWrite {
    fn from(write: AppRowWrite) -> Self {
        Self {
            sql: write.sql,
            parameters: write.parameters.into_iter().map(Into::into).collect(),
            rows: write.rows,
            expected_rows: write.expected_rows,
        }
    }
}

impl From<AppRowRefusal> for EngineRowRefusal {
    fn from(refusal: AppRowRefusal) -> Self {
        match refusal {
            AppRowRefusal::ServerOwned { row, column } => Self::ServerOwned { row, column },
            AppRowRefusal::KeyNotLoaded { row } => Self::KeyNotLoaded { row },
            AppRowRefusal::NoIdentity { row } => Self::NoIdentity { row },
            AppRowRefusal::NotComparable { row, column } => Self::NotComparable { row, column },
            AppRowRefusal::Unwritable { row, column } => Self::Unwritable { row, column },
            AppRowRefusal::NoValues { row } => Self::NoValues { row },
        }
    }
}
