use super::parameter::{column, said_text, typed_text};
use super::{AppRowRefusal, AppValue, AppValueKind};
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
            let first = parameters.len();
            let mut predicate = self.predicate(row, pairs, parameters)?;
            if let Some(alike) = self.alike(values) {
                parameters.extend_from_within(first..);
                predicate = format!(
                    "{predicate} AND EXISTS (SELECT 1 FROM {} WHERE {predicate} HAVING {alike})",
                    self.table
                );
            }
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

    // True of rows that hold the same where they all read as NULL. Rows that differ there read alike, and then none of
    // them is the one the person meant for sure.
    fn alike(&self, values: &[AppValue]) -> Option<String> {
        let nulls = self
            .columns
            .iter()
            .zip(values)
            .filter(|(_, value)| **value == AppValue::Null);
        let same: Vec<String> = nulls
            .filter_map(|(column, _)| self.empty_read_as_null(&column.name))
            .map(|empty| format!("COUNT(DISTINCT CASE WHEN {empty} THEN 1 ELSE 0 END) = 1"))
            .collect();
        (!same.is_empty()).then(|| same.join(" AND "))
    }

    fn empty_read_as_null(&self, name: &str) -> Option<String> {
        let column_type = self
            .column(name)
            .and_then(|column| self.dialect.parse_type(column.type_name.as_deref()?).ok());
        self.dialect
            .empty_read_as_null(&self.dialect.quote_identifier(name), column_type.as_ref())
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
                    return Ok(match self.empty_read_as_null(name) {
                        Some(empty) => format!("({quoted} IS NULL OR {empty})"),
                        None => format!("{quoted} IS NULL"),
                    });
                }
                if !self.is_comparable(name) {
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
        if !column.finds_row {
            return false;
        }
        // The engine compares a key's columns already.
        let Some(type_name) = column.type_name.as_deref().filter(|_| self.key.is_empty()) else {
            return true;
        };
        self.dialect.parse_type(type_name).is_ok_and(|column_type| {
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
        // As a number, `1` would also find the row whose text is `01`.
        let (typed, column_type) = match self.column(name).and_then(|column| column.type_name.as_deref()) {
            Some(type_name) => typed_text(text, type_name, self.dialect),
            None => said_text(text, Some(AppValueKind::Text), self.dialect),
        };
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

#[cfg(test)]
mod tests {
    use crate::app_sql::AppParameter;
    use crate::dialect::TestDialect;

    use super::*;

    fn column(name: &str) -> AppColumn {
        AppColumn {
            name: name.to_owned(),
            type_name: None,
            server_owned: false,
            finds_row: true,
        }
    }

    fn text(text: &str) -> AppValue {
        AppValue::Text(text.to_owned())
    }

    fn written(columns: &[AppColumn], key: &[&str], edit: AppRowEdit) -> Result<AppRowWrite, AppRowRefusal> {
        let key: Vec<String> = key.iter().map(|name| (*name).to_owned()).collect();
        let changes = [AppRowChange { row: 7, edit }];
        let table = TableRef::new(None, "t");
        row_writes(&TestDialect::default(), &table, columns, &key, &changes).map(|mut writes| writes.remove(0))
    }

    fn delete(original: &[AppValue]) -> AppRowEdit {
        AppRowEdit::Delete {
            original: Some(original.to_vec()),
        }
    }

    #[test]
    fn a_key_the_app_shows_less_of_finds_no_row() {
        let cut = AppColumn {
            finds_row: false,
            ..column("code")
        };
        let columns = [column("id"), cut, column("name")];
        let row = [text("1"), text("ABC"), text("a")];
        let update = AppRowEdit::Update {
            cells: vec![("name".to_owned(), AppCellInput::Value(text("b")))],
            original: Some(row.to_vec()),
        };
        let refused = AppRowRefusal::NotComparable {
            row: 7,
            column: "code".to_owned(),
        };

        assert_eq!(written(&columns, &["id", "code"], update.clone()), Err(refused.clone()));
        assert_eq!(written(&columns, &["code"], delete(&row)), Err(refused));
        assert!(written(&columns, &["id"], update).is_ok());
    }

    #[test]
    fn text_for_a_column_of_no_known_type_never_reads_as_a_number() {
        let columns = [column("code"), column("name")];
        let row = [text("1"), text("1.50")];
        let update = AppRowEdit::Update {
            cells: vec![("name".to_owned(), AppCellInput::Value(text("2.50")))],
            original: Some(row.to_vec()),
        };

        let keyed = written(&columns, &["code"], update).unwrap();
        let keyless = written(&columns, &[], delete(&row)).unwrap();

        assert_eq!(keyed.sql, "UPDATE \"t\" SET \"name\" = '2.50' WHERE \"code\" = '1'");
        assert!(
            keyless.sql.contains("\"code\" = '1' AND \"name\" = '1.50'"),
            "{}",
            keyless.sql
        );
        assert!(keyed.parameters.is_empty() && keyless.parameters.is_empty());
    }

    #[test]
    fn text_too_long_for_a_literal_stays_text_as_a_parameter() {
        let digits = text(&"1".repeat(LONGEST_LITERAL + 1));
        let insert = AppRowEdit::Insert {
            cells: vec![AppCellInput::Value(digits.clone())],
        };

        let write = written(&[column("code")], &[], insert).unwrap();

        assert_eq!(
            (write.sql.matches('?').count(), &write.parameters),
            (1, &vec![digits.clone()])
        );
        let (read, _) = AppParameter::untyped(digits).read(&TestDialect::default());
        assert!(matches!(read, Value::Text(_)), "{read:?}");
    }
}
