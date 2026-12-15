//! The server's variables and status counters, read where the engine keeps
//! them and mapped by the names each engine aliases.
//!
//! The statement belongs to the engine's dialect, and a row is read by the
//! names the statement aliases, so no engine's row type reaches an app.
//! An engine with no such read answers `None`, and the app offers nothing
//! rather than an error to word.

use crate::ResultBatch;
use crate::column::ResultColumn;
use crate::export::value_to_text;

/// The column names an engine's variables or status statement aliases.
pub const SETTING_NAME: &str = "setting_name";
pub const SETTING_VALUE: &str = "setting_value";
pub const SETTING_CATEGORY: &str = "setting_category";
pub const SETTING_DESCRIPTION: &str = "setting_description";
pub const SETTING_UNIT: &str = "setting_unit";

/// One server variable or status counter. A server may hide a value or a
/// description, but it always names the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSetting {
    pub name: String,
    pub value: Option<String>,
    pub category: Option<String>,
    pub description: Option<String>,
    pub unit: Option<String>,
}

/// The column names one settings statement answers with. Most statements
/// alias to `SETTING_*`; MySQL's `SHOW` cannot take aliases, so its dialect
/// names the columns the server already gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettingNames {
    pub name: &'static str,
    pub value: Option<&'static str>,
    pub category: Option<&'static str>,
    pub description: Option<&'static str>,
    pub unit: Option<&'static str>,
}

impl ServerSettingNames {
    pub const fn aliased() -> Self {
        Self {
            name: SETTING_NAME,
            value: Some(SETTING_VALUE),
            category: Some(SETTING_CATEGORY),
            description: Some(SETTING_DESCRIPTION),
            unit: Some(SETTING_UNIT),
        }
    }

    pub const fn native(name: &'static str, value: &'static str) -> Self {
        Self {
            name,
            value: Some(value),
            category: None,
            description: None,
            unit: None,
        }
    }
}

impl Default for ServerSettingNames {
    fn default() -> Self {
        Self::aliased()
    }
}

/// How one engine reads its variables and status counters. Reached through
/// `SqlDialect::settings`, which is `None` for an engine whose settings the
/// app does not show.
pub trait ServerSettingsDialect: Send + Sync + std::fmt::Debug {
    /// The statement that lists the server's variables.
    fn variables_sql(&self) -> Option<String>;

    /// The columns that statement answers with.
    fn variables_names(&self) -> ServerSettingNames {
        ServerSettingNames::aliased()
    }

    /// The statement that lists the server's status counters.
    fn status_sql(&self) -> Option<String>;

    /// The columns that statement answers with.
    fn status_names(&self) -> ServerSettingNames {
        ServerSettingNames::aliased()
    }
}

/// Where each column of a settings read sits in one result set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettingColumns {
    name: usize,
    value: Option<usize>,
    category: Option<usize>,
    description: Option<usize>,
    unit: Option<usize>,
}

impl ServerSettingColumns {
    /// The positions of the columns a result set started with, `None` where
    /// it carries no name, since such a row names nothing the app could show.
    pub fn of(columns: &[ResultColumn]) -> Option<Self> {
        Self::named(columns, &ServerSettingNames::default())
    }

    /// The positions of the columns a statement answered with, `None`
    /// where it carries no name column.
    pub fn named(columns: &[ResultColumn], names: &ServerSettingNames) -> Option<Self> {
        let find = |named: &str| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(named))
        };
        Some(Self {
            name: find(names.name)?,
            value: names.value.and_then(find),
            category: names.category.and_then(find),
            description: names.description.and_then(find),
            unit: names.unit.and_then(find),
        })
    }
}

/// One row of a settings read, `None` where the row carries no name or none
/// that reads as one.
pub fn setting_at(batch: &ResultBatch, row: usize, columns: &ServerSettingColumns) -> Option<ServerSetting> {
    let name = optional_text(batch, row, Some(columns.name))?;
    Some(ServerSetting {
        name,
        value: optional_text(batch, row, columns.value),
        category: optional_text(batch, row, columns.category),
        description: optional_text(batch, row, columns.description),
        unit: optional_text(batch, row, columns.unit),
    })
}

fn optional_text(batch: &ResultBatch, row: usize, column: Option<usize>) -> Option<String> {
    column
        .map(|at| batch.value(row, at))
        .and_then(|value| value_to_text(&value))
        .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use crate::column::ColumnType;
    use crate::value::Value;

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn columns(names: &[&str]) -> Vec<ResultColumn> {
        names
            .iter()
            .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
            .collect()
    }

    fn row(values: Vec<Value>) -> ResultBatch {
        ResultBatch::from_rows(vec![values])
    }

    const ALL: [&str; 5] = [
        SETTING_NAME,
        SETTING_VALUE,
        SETTING_CATEGORY,
        SETTING_DESCRIPTION,
        SETTING_UNIT,
    ];

    #[test]
    fn a_row_maps_by_the_names_the_statement_aliases() {
        let columns = ServerSettingColumns::of(&columns(&ALL)).expect("every column");
        let batch = row(vec![
            text("max_connections"),
            Value::Int(100),
            text("Connections"),
            text("Sets the maximum number of concurrent connections."),
            text("connections"),
        ]);

        assert_eq!(
            setting_at(&batch, 0, &columns),
            Some(ServerSetting {
                name: "max_connections".to_owned(),
                value: Some("100".to_owned()),
                category: Some("Connections".to_owned()),
                description: Some("Sets the maximum number of concurrent connections.".to_owned()),
                unit: Some("connections".to_owned()),
            })
        );
    }

    #[test]
    fn a_missing_optional_column_reads_as_absent() {
        let columns = ServerSettingColumns::of(&columns(&[SETTING_NAME, SETTING_VALUE])).expect("name and value");
        let batch = row(vec![text("version"), text("16.2")]);

        assert_eq!(
            setting_at(&batch, 0, &columns),
            Some(ServerSetting {
                name: "version".to_owned(),
                value: Some("16.2".to_owned()),
                category: None,
                description: None,
                unit: None,
            })
        );
    }

    #[test]
    fn a_show_statement_maps_by_the_native_names_its_dialect_supplies() {
        let columns = ServerSettingColumns::named(
            &columns(&["Variable_name", "Value"]),
            &ServerSettingNames::native("Variable_name", "Value"),
        )
        .expect("native names");
        let batch = row(vec![text("max_connections"), text("151")]);

        assert_eq!(
            setting_at(&batch, 0, &columns),
            Some(ServerSetting {
                name: "max_connections".to_owned(),
                value: Some("151".to_owned()),
                category: None,
                description: None,
                unit: None,
            })
        );
    }

    #[test]
    fn a_list_without_a_name_reads_no_rows() {
        assert_eq!(ServerSettingColumns::of(&columns(&[SETTING_VALUE])), None);
    }

    #[test]
    fn a_row_without_a_name_is_skipped() {
        let columns = ServerSettingColumns::of(&columns(&[SETTING_NAME])).expect("name");
        let batch = row(vec![Value::Null]);

        assert_eq!(setting_at(&batch, 0, &columns), None);
    }

    #[test]
    fn an_empty_value_reads_as_absent() {
        let columns = ServerSettingColumns::of(&columns(&[SETTING_NAME, SETTING_VALUE])).expect("name and value");
        let batch = row(vec![text("shared_buffers"), text("")]);

        assert_eq!(setting_at(&batch, 0, &columns).expect("a setting").value, None);
    }

    #[test]
    fn a_numeric_status_value_reads_as_text() {
        let columns = ServerSettingColumns::of(&columns(&[SETTING_NAME, SETTING_VALUE])).expect("name and value");
        let batch = row(vec![text("connections"), Value::Int(42)]);

        assert_eq!(
            setting_at(&batch, 0, &columns).expect("a setting").value,
            Some("42".to_owned())
        );
    }
}
