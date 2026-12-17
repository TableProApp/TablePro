//! The server's variables and status counters. A statement answers under the `SETTING_*` names, or the native ones
//! its dialect gives where it cannot alias, so one reader maps every engine's rows.

use crate::column::ResultColumn;
use crate::export::value_to_text;
use crate::query_result::QueryResult;
use crate::value::Value;

pub const SETTING_NAME: &str = "setting_name";
pub const SETTING_VALUE: &str = "setting_value";
pub const SETTING_UNIT: &str = "setting_unit";
// The server's own words.
pub const SETTING_CATEGORY: &str = "setting_category";
pub const SETTING_DESCRIPTION: &str = "setting_description";
// Keys for words the core would otherwise write in English, which each app words from its own strings.
pub const SETTING_CATEGORY_KEY: &str = "setting_category_key";
pub const SETTING_DESCRIPTION_KEY: &str = "setting_description_key";
pub const SETTING_MEASURE: &str = "setting_measure";

/// What `SETTING_MEASURE` holds for a count the server has added to since it started.
pub const MEASURE_TOTAL: &str = "total";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingText {
    Server(String),
    /// A key the app words, as it words an error code.
    App(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingMeasure {
    #[default]
    Value,
    /// A count the server has added to since it started. SQL Server's counters named per second hold one in place of
    /// their rate, which only two readings give.
    Total,
}

/// One server variable or status counter. A server may hide anything but the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSetting {
    pub name: String,
    pub value: Option<String>,
    pub unit: Option<String>,
    pub category: Option<SettingText>,
    pub description: Option<SettingText>,
    pub measure: SettingMeasure,
}

/// The columns one statement answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettingNames {
    pub name: &'static str,
    pub value: Option<&'static str>,
    pub unit: Option<&'static str>,
    pub category: Option<&'static str>,
    pub category_key: Option<&'static str>,
    pub description: Option<&'static str>,
    pub description_key: Option<&'static str>,
    pub measure: Option<&'static str>,
}

impl ServerSettingNames {
    pub const fn aliased() -> Self {
        Self {
            name: SETTING_NAME,
            value: Some(SETTING_VALUE),
            unit: Some(SETTING_UNIT),
            category: Some(SETTING_CATEGORY),
            category_key: Some(SETTING_CATEGORY_KEY),
            description: Some(SETTING_DESCRIPTION),
            description_key: Some(SETTING_DESCRIPTION_KEY),
            measure: Some(SETTING_MEASURE),
        }
    }

    pub const fn native(name: &'static str, value: &'static str) -> Self {
        Self {
            name,
            value: Some(value),
            unit: None,
            category: None,
            category_key: None,
            description: None,
            description_key: None,
            measure: None,
        }
    }
}

impl Default for ServerSettingNames {
    fn default() -> Self {
        Self::aliased()
    }
}

/// How one engine reads its variables and status counters, through `SqlDialect::settings`.
pub trait ServerSettingsDialect: Send + Sync + std::fmt::Debug {
    fn variables_sql(&self) -> Option<String>;

    fn variables_names(&self) -> ServerSettingNames {
        ServerSettingNames::aliased()
    }

    fn status_sql(&self) -> Option<String>;

    fn status_names(&self) -> ServerSettingNames {
        ServerSettingNames::aliased()
    }
}

/// The rows a settings statement answered, `None` where it answered no name column, since such a list names nothing.
/// A row without a name is left out.
pub fn read_settings(result: &QueryResult, names: &ServerSettingNames) -> Option<Vec<ServerSetting>> {
    let columns = Columns::named(&result.columns, names)?;
    Some(result.rows.iter().filter_map(|row| columns.read(row)).collect())
}

struct Columns {
    name: usize,
    value: Option<usize>,
    unit: Option<usize>,
    category: Option<usize>,
    category_key: Option<usize>,
    description: Option<usize>,
    description_key: Option<usize>,
    measure: Option<usize>,
}

impl Columns {
    fn named(columns: &[ResultColumn], names: &ServerSettingNames) -> Option<Self> {
        let find = |named: &str| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(named))
        };
        Some(Self {
            name: find(names.name)?,
            value: names.value.and_then(find),
            unit: names.unit.and_then(find),
            category: names.category.and_then(find),
            category_key: names.category_key.and_then(find),
            description: names.description.and_then(find),
            description_key: names.description_key.and_then(find),
            measure: names.measure.and_then(find),
        })
    }

    fn read(&self, row: &[Value]) -> Option<ServerSetting> {
        let text = |column: Option<usize>| {
            column
                .and_then(|at| row.get(at))
                .and_then(value_to_text)
                .filter(|text| !text.is_empty())
        };
        // The server's words win over the core's for a row that carries both.
        let worded = |server: Option<usize>, key: Option<usize>| {
            text(server)
                .map(SettingText::Server)
                .or_else(|| text(key).map(SettingText::App))
        };
        Some(ServerSetting {
            name: text(Some(self.name))?,
            value: text(self.value),
            unit: text(self.unit),
            category: worded(self.category, self.category_key),
            description: worded(self.description, self.description_key),
            measure: match text(self.measure).as_deref() {
                Some(MEASURE_TOTAL) => SettingMeasure::Total,
                _ => SettingMeasure::Value,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::column::ColumnType;

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn result(names: &[&str], rows: Vec<Vec<Value>>) -> QueryResult {
        let columns: Vec<ResultColumn> = names
            .iter()
            .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
            .collect();
        QueryResult::new(columns, rows)
    }

    fn aliased(names: &[&str], rows: Vec<Vec<Value>>) -> Option<Vec<ServerSetting>> {
        read_settings(&result(names, rows), &ServerSettingNames::aliased())
    }

    fn setting(name: &str) -> ServerSetting {
        ServerSetting {
            name: name.to_owned(),
            value: None,
            unit: None,
            category: None,
            description: None,
            measure: SettingMeasure::Value,
        }
    }

    #[test]
    fn a_row_maps_by_the_names_the_statement_aliases() {
        let read = aliased(
            &[
                SETTING_NAME,
                SETTING_VALUE,
                SETTING_UNIT,
                SETTING_CATEGORY,
                SETTING_DESCRIPTION,
            ],
            vec![vec![
                text("max_connections"),
                Value::Int(100),
                text("connections"),
                text("Connections"),
                text("Sets the maximum number of concurrent connections."),
            ]],
        );

        assert_eq!(
            read,
            Some(vec![ServerSetting {
                value: Some("100".to_owned()),
                unit: Some("connections".to_owned()),
                category: Some(SettingText::Server("Connections".to_owned())),
                description: Some(SettingText::Server(
                    "Sets the maximum number of concurrent connections.".to_owned()
                )),
                ..setting("max_connections")
            }])
        );
    }

    #[test]
    fn a_key_stands_for_words_the_server_does_not_give() {
        let read = aliased(
            &[
                SETTING_NAME,
                SETTING_CATEGORY,
                SETTING_CATEGORY_KEY,
                SETTING_DESCRIPTION_KEY,
            ],
            vec![vec![
                text("app.xact_commit"),
                Value::Null,
                text("postgres.database"),
                text("postgres.xact_commit"),
            ]],
        );

        assert_eq!(
            read,
            Some(vec![ServerSetting {
                category: Some(SettingText::App("postgres.database".to_owned())),
                description: Some(SettingText::App("postgres.xact_commit".to_owned())),
                ..setting("app.xact_commit")
            }])
        );
    }

    #[test]
    fn the_server_s_words_win_over_a_key() {
        let read = aliased(
            &[SETTING_NAME, SETTING_CATEGORY, SETTING_CATEGORY_KEY],
            vec![vec![
                text("SQLServer:General Statistics.User Connections"),
                text("SQLServer:General Statistics"),
                text("mssql.server"),
            ]],
        );

        assert_eq!(
            read.expect("a list")[0].category,
            Some(SettingText::Server("SQLServer:General Statistics".to_owned()))
        );
    }

    #[test]
    fn a_running_total_says_so() {
        let read = aliased(
            &[SETTING_NAME, SETTING_VALUE, SETTING_MEASURE],
            vec![
                vec![text("Batch Requests/sec"), Value::Int(1234), text(MEASURE_TOTAL)],
                vec![text("User Connections"), Value::Int(3), Value::Null],
            ],
        )
        .expect("a list");

        assert_eq!(read[0].measure, SettingMeasure::Total);
        assert_eq!(read[1].measure, SettingMeasure::Value);
    }

    #[test]
    fn a_missing_optional_column_reads_as_absent() {
        let read = aliased(
            &[SETTING_NAME, SETTING_VALUE],
            vec![vec![text("version"), text("16.2")]],
        );

        assert_eq!(
            read,
            Some(vec![ServerSetting {
                value: Some("16.2".to_owned()),
                ..setting("version")
            }])
        );
    }

    #[test]
    fn a_show_statement_maps_by_the_native_names_its_dialect_supplies() {
        let read = read_settings(
            &result(
                &["Variable_name", "Value"],
                vec![vec![text("max_connections"), text("151")]],
            ),
            &ServerSettingNames::native("Variable_name", "Value"),
        );

        assert_eq!(
            read,
            Some(vec![ServerSetting {
                value: Some("151".to_owned()),
                ..setting("max_connections")
            }])
        );
    }

    #[test]
    fn a_list_without_a_name_reads_no_rows() {
        assert_eq!(aliased(&[SETTING_VALUE], vec![vec![text("1")]]), None);
    }

    #[test]
    fn a_row_without_a_name_is_left_out() {
        let read = aliased(&[SETTING_NAME], vec![vec![Value::Null], vec![text("work_mem")]]);

        assert_eq!(read, Some(vec![setting("work_mem")]));
    }

    #[test]
    fn an_empty_value_reads_as_absent() {
        let read = aliased(
            &[SETTING_NAME, SETTING_VALUE, SETTING_DESCRIPTION],
            vec![vec![text("shared_buffers"), text(""), text("")]],
        );

        assert_eq!(read, Some(vec![setting("shared_buffers")]));
    }
}
