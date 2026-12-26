use super::parameter::{column, typed_text};
use super::{AppRowRefusal, AppValue};
use crate::column::{ColumnInfo, ColumnType};
use crate::dialect::{BindTarget, SqlDialect};
use crate::filter::FilterOp;
use crate::meta::TableRef;
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppColumn {
    pub name: String,
    pub type_name: Option<String>,
    // An identity or a computed column, which takes no value.
    pub server_owned: bool,
    // False where the app shows less of the value than the column holds.
    pub finds_row: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCellInput {
    Value(AppValue),
    Default,
    Expression(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRowChange {
    pub row: i64,
    pub edit: AppRowEdit,
}

// `original` is the row as it was read, one value to a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRowEdit {
    Insert {
        cells: Vec<AppCellInput>,
    },
    Update {
        cells: Vec<(String, AppCellInput)>,
        original: Option<Vec<AppValue>>,
    },
    Delete {
        original: Option<Vec<AppValue>>,
    },
}

// One statement, with a `?` for each parameter: bytes, and text too long for a literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRowWrite {
    pub sql: String,
    pub parameters: Vec<AppValue>,
    pub rows: Vec<i64>,
    // None for an insert, which has no row to miss.
    pub expected_rows: Option<u64>,
}

// A statement with tens of thousands of values takes the server half a minute, one with this many a tenth of a second.
const VALUES_PER_DELETE: usize = 1_000;
const LONGEST_LITERAL: usize = 4_000;

pub fn row_writes(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[AppColumn],
    key: &[String],
    changes: &[AppRowChange],
) -> Result<Vec<AppRowWrite>, AppRowRefusal> {
    let writer = Writer {
        dialect,
        table: dialect.qualify(table),
        columns,
        key,
    };
    let mut writes = Vec::new();
    let mut deletes = Vec::new();
    for change in changes {
        match &change.edit {
            AppRowEdit::Insert { cells } => {
                writes.extend(writer.deletes(&std::mem::take(&mut deletes))?);
                writes.push(writer.insert(change.row, cells)?);
            }
            AppRowEdit::Update { cells, .. } if cells.is_empty() => {}
            AppRowEdit::Update { cells, original } => {
                writes.extend(writer.deletes(&std::mem::take(&mut deletes))?);
                writes.push(writer.update(change.row, cells, original.as_deref())?);
            }
            AppRowEdit::Delete { original } => deletes.push((change.row, original.as_deref())),
        }
    }
    writes.extend(writer.deletes(&deletes)?);
    Ok(writes)
}

struct Writer<'a> {
    dialect: &'a dyn SqlDialect,
    table: String,
    columns: &'a [AppColumn],
    key: &'a [String],
}

type DeletedRow<'a> = (i64, Option<&'a [AppValue]>);

impl Writer<'_> {
    fn insert(&self, row: i64, cells: &[AppCellInput]) -> Result<AppRowWrite, AppRowRefusal> {
        let mut parameters = Vec::new();
        let mut names = Vec::new();
        let mut values = Vec::new();
        for (column, cell) in self.columns.iter().zip(cells) {
            if column.server_owned {
                continue;
            }
            names.push(self.dialect.quote_identifier(&column.name));
            values.push(self.input(row, &column.name, cell, &mut parameters)?);
        }
        let sql = match self.columns.first() {
            Some(first) if names.is_empty() => self
                .dialect
                .insert_defaults_into(&self.table, &self.dialect.quote_identifier(&first.name))
                .ok_or(AppRowRefusal::NoValues { row })?,
            Some(_) => {
                let values = format!("({})", values.join(", "));
                self.dialect.insert_statement(&self.table, &names.join(", "), &values)
            }
            None => return Err(AppRowRefusal::NoValues { row }),
        };
        Ok(AppRowWrite {
            sql,
            parameters,
            rows: vec![row],
            expected_rows: None,
        })
    }

    fn update(
        &self,
        row: i64,
        cells: &[(String, AppCellInput)],
        original: Option<&[AppValue]>,
    ) -> Result<AppRowWrite, AppRowRefusal> {
        let mut parameters = Vec::new();
        let mut set = Vec::with_capacity(cells.len());
        for (name, cell) in cells {
            if self.column(name).is_some_and(|column| column.server_owned) {
                return Err(AppRowRefusal::ServerOwned {
                    row,
                    column: name.clone(),
                });
            }
            let value = self.input(row, name, cell, &mut parameters)?;
            set.push(format!("{} = {value}", self.dialect.quote_identifier(name)));
        }
        let predicate = self.one_row(row, original, &mut parameters)?;
        Ok(AppRowWrite {
            sql: self.dialect.update_statement(&self.table, &set.join(", "), &predicate),
            parameters,
            rows: vec![row],
            expected_rows: Some(1),
        })
    }

    fn deletes(&self, rows: &[DeletedRow<'_>]) -> Result<Vec<AppRowWrite>, AppRowRefusal> {
        let per_statement = match self.key.len() {
            0 => 1,
            columns => (VALUES_PER_DELETE / columns).max(1),
        };
        rows.chunks(per_statement)
            .map(|rows| {
                let mut parameters = Vec::new();
                let predicate = match rows {
                    [(row, original)] => self.one_row(*row, *original, &mut parameters)?,
                    rows => rows
                        .iter()
                        .map(|(row, original)| {
                            let predicate = self.one_row(*row, *original, &mut parameters)?;
                            Ok(if self.key.len() > 1 {
                                format!("({predicate})")
                            } else {
                                predicate
                            })
                        })
                        .collect::<Result<Vec<_>, AppRowRefusal>>()?
                        .join(" OR "),
                };
                Ok(AppRowWrite {
                    sql: self.dialect.delete_statement(&self.table, &predicate),
                    parameters,
                    rows: rows.iter().map(|(row, _)| *row).collect(),
                    expected_rows: u64::try_from(rows.len()).ok(),
                })
            })
            .collect()
    }

    fn one_row(
        &self,
        row: i64,
        original: Option<&[AppValue]>,
        parameters: &mut Vec<AppValue>,
    ) -> Result<String, AppRowRefusal> {
        if self.key.is_empty() {
            let original = original.filter(|values| !values.is_empty() && values.len() == self.columns.len());
            let values = original.ok_or(AppRowRefusal::NoIdentity { row })?;
            let pairs = self.columns.iter().map(|column| column.name.as_str()).zip(values);
            let predicate = self.predicate(row, pairs, parameters)?;
            return Ok(self.dialect.one_row_matching(predicate));
        }
        let values = self
            .key
            .iter()
            .map(|name| {
                let at = self.columns.iter().position(|column| column.name == *name)?;
                let value = original?.get(at).filter(|value| **value != AppValue::Null)?;
                Some((name.as_str(), value))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(AppRowRefusal::KeyNotLoaded { row })?;
        self.predicate(row, values.into_iter(), parameters)
    }

    fn predicate<'v>(
        &self,
        row: i64,
        values: impl Iterator<Item = (&'v str, &'v AppValue)>,
        parameters: &mut Vec<AppValue>,
    ) -> Result<String, AppRowRefusal> {
        let conditions = values
            .map(|(name, value)| {
                let quoted = self.dialect.quote_identifier(name);
                if *value == AppValue::Null {
                    return Ok(format!("{quoted} IS NULL"));
                }
                if self.key.is_empty() && !self.is_comparable(name) {
                    return Err(AppRowRefusal::NotComparable {
                        row,
                        column: name.to_owned(),
                    });
                }
                Ok(format!("{quoted} = {}", self.value(row, name, value, parameters)?))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(conditions.join(" AND "))
    }

    fn column(&self, name: &str) -> Option<&AppColumn> {
        self.columns.iter().find(|column| column.name == name)
    }

    fn is_comparable(&self, name: &str) -> bool {
        let Some(column) = self.column(name) else { return true };
        let Some(type_name) = column.type_name.as_deref() else {
            return column.finds_row;
        };
        column.finds_row
            && self.dialect.parse_type(type_name).is_ok_and(|column_type| {
                self.dialect
                    .filter_operators(&named(name, column_type))
                    .contains(&FilterOp::Eq)
            })
    }

    fn input(
        &self,
        row: i64,
        name: &str,
        cell: &AppCellInput,
        parameters: &mut Vec<AppValue>,
    ) -> Result<String, AppRowRefusal> {
        match cell {
            AppCellInput::Default => Ok("DEFAULT".to_owned()),
            AppCellInput::Expression(sql) => Ok(sql.clone()),
            AppCellInput::Value(value) => self.value(row, name, value, parameters),
        }
    }

    // A literal in the form of the column's type, so nothing hangs on how the session reads a date or a number.
    fn value(
        &self,
        row: i64,
        name: &str,
        value: &AppValue,
        parameters: &mut Vec<AppValue>,
    ) -> Result<String, AppRowRefusal> {
        let unwritable = || AppRowRefusal::Unwritable {
            row,
            column: name.to_owned(),
        };
        let text = match value {
            AppValue::Null => return Ok("NULL".to_owned()),
            AppValue::Bytes(_) => {
                parameters.push(value.clone());
                return Ok("?".to_owned());
            }
            AppValue::Text(text) => text,
        };
        // A column of no known type takes what the person typed, which the placeholder's writer reads.
        let Some(type_name) = self.column(name).and_then(|column| column.type_name.as_deref()) else {
            parameters.push(value.clone());
            return Ok("?".to_owned());
        };
        let (typed, column_type) = typed_text(text, type_name, self.dialect);
        if text.len() <= LONGEST_LITERAL {
            return self.dialect.literal(&typed, &column_type).map_err(|_| unwritable());
        }
        let column = named(name, column_type);
        let marker =
            |value: Value, target: BindTarget<'_>| self.dialect.placeholder(0, value, target).map_err(|_| unwritable());
        let placed = marker(typed, BindTarget::Column(&column))?;
        if placed.param.is_none() {
            return Ok(placed.sql);
        }
        let bare = marker(Value::Text(String::new()), BindTarget::Pattern)?;
        parameters.push(value.clone());
        Ok(placed.sql.replacen(&bare.sql, "?", 1))
    }
}

fn named(name: &str, column_type: ColumnType) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        ..column(column_type)
    }
}
