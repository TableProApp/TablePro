//! Decoding the JSON an InfluxDB `/query` returns.
//!
//! The shape is stable across 1.x and the 1.x-compatible `/query` of 2.x:
//! `{"results":[{"statement_id":0,"series":[{"name","columns","values"}]}]}`.
//! A failed statement carries `"error"` in its result; a request the
//! server refused outright answers `{"error":"..."}` with a non-200 status,
//! handled in `errors`.

use serde::Deserialize;
use tablepro_core::DriverError;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;

use crate::errors::statement_error;

#[derive(Debug, Deserialize)]
pub(crate) struct QueryResponse {
    #[serde(default)]
    pub(crate) results: Vec<StatementResult>,
    // A request refused before it ran names the reason here, with a 200
    // from some proxies, so it is checked as well as the status.
    #[serde(default)]
    pub(crate) error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct StatementResult {
    #[serde(default)]
    pub(crate) series: Vec<Series>,
    #[serde(default)]
    pub(crate) error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Series {
    #[serde(default)]
    pub(crate) columns: Vec<String>,
    #[serde(default)]
    pub(crate) values: Vec<Vec<serde_json::Value>>,
}

impl QueryResponse {
    pub(crate) fn parse(body: &[u8]) -> Result<Self, DriverError> {
        serde_json::from_slice(body)
            .map_err(|error| DriverError::Protocol(format!("the query answer could not be read: {error}")))
    }

    /// The first statement's result, or the error it failed with. A read
    /// sends one statement, so later results are the server repeating
    /// itself and are left.
    pub(crate) fn first(self) -> Result<StatementResult, DriverError> {
        if let Some(error) = self.error {
            return Err(statement_error(&error));
        }
        let first = self
            .results
            .into_iter()
            .next()
            .ok_or_else(|| DriverError::Protocol("the server answered no statement".to_owned()))?;
        if let Some(error) = &first.error {
            return Err(statement_error(error));
        }
        Ok(first)
    }
}

impl StatementResult {
    /// The columns of the one series a `SELECT FROM <measurement>` returns.
    /// Every column is untyped: the API names no types, so a cell's kind
    /// comes from its own value.
    pub(crate) fn columns(&self) -> Vec<ResultColumn> {
        self.series
            .first()
            .map(|series| {
                series
                    .columns
                    .iter()
                    .map(|name| ResultColumn::new(name.clone(), ColumnType::untyped_text("")))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The rows of the one series, each cell a `Value` of its own kind.
    pub(crate) fn rows(&self) -> Vec<Vec<Value>> {
        self.series
            .first()
            .map(|series| series.values.iter().map(|row| row.iter().map(cell).collect()).collect())
            .unwrap_or_default()
    }
}

/// One JSON cell as the app's value. `epoch=ns` makes `time` an integer,
/// so a timestamp arrives as a number, not a string the app would have to
/// parse without knowing the column is a time.
pub(crate) fn cell(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(flag) => Value::Bool(*flag),
        serde_json::Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                Value::Int(int)
            } else if let Some(uint) = number.as_u64() {
                Value::UInt(uint)
            } else {
                Value::Float64(number.as_f64().unwrap_or(f64::NAN))
            }
        }
        serde_json::Value::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_series_becomes_columns_and_typed_cells() {
        let response = QueryResponse::parse(
            br#"{"results":[{"statement_id":0,"series":[{"name":"cpu",
                "columns":["time","host","usage","up"],
                "values":[[1700000000000000000,"a",0.5,true],[1700000000000000001,"b",1,false]]}]}]}"#,
        )
        .expect("parsed");
        let first = response.first().expect("a statement");
        let columns = first.columns();
        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["time", "host", "usage", "up"]);
        let rows = first.rows();
        assert_eq!(
            rows[0],
            vec![
                Value::Int(1700000000000000000),
                Value::Text("a".to_owned()),
                Value::Float64(0.5),
                Value::Bool(true),
            ]
        );
        assert_eq!(rows[1][2], Value::Int(1));
    }

    #[test]
    fn a_failed_statement_is_an_error() {
        let response =
            QueryResponse::parse(br#"{"results":[{"statement_id":0,"error":"database not found"}]}"#).expect("parsed");
        assert!(response.first().is_err());
    }

    #[test]
    fn a_top_level_error_is_an_error() {
        let response =
            QueryResponse::parse(br#"{"error":"unable to parse authentication credentials"}"#).expect("parsed");
        assert!(response.first().is_err());
    }
}
