//! The Snowflake SQL API v2 request and response bodies, as far as the
//! driver uses them.

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

/// A statement to run. `MULTI_STATEMENT_COUNT` stays 1: the driver runs
/// one statement per request and splits a script itself.
#[derive(Debug, Serialize)]
pub(crate) struct StatementRequest<'a> {
    pub statement: &'a str,
    /// The server's own cap in whole seconds. The driver keeps the
    /// nearer deadline itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'a str>,
    pub parameters: Parameters,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) struct Parameters {
    pub multi_statement_count: &'static str,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            multi_statement_count: "1",
        }
    }
}

/// A 200 answer, whole or the first partition of a larger result.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatementResponse {
    #[serde(default)]
    pub result_set_meta_data: ResultSetMetaData,
    /// One row per entry, each cell a JSON string or null.
    #[serde(default)]
    pub data: Vec<Vec<Option<String>>>,
    #[serde(default)]
    pub statement_handle: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResultSetMetaData {
    #[serde(default)]
    pub row_type: Vec<RowType>,
    /// One entry per partition, partition 0 the one already in `data`. The
    /// entries' contents are ignored; only how many there are matters.
    #[serde(default)]
    pub partition_info: Vec<IgnoredAny>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowType {
    pub name: String,
    /// The Snowflake logical type, lower case, such as `fixed`, `text`,
    /// `real`, `boolean`, `binary`, `timestamp_ntz`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub scale: Option<i64>,
}

/// The body of an answer that is not 200, and of a 202 that only hands
/// back a handle to poll.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ErrorResponse {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub sql_state: Option<String>,
    #[serde(default)]
    pub statement_handle: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_written_as_the_api_names_it() {
        let request = StatementRequest {
            statement: "SELECT 1",
            timeout: Some(30),
            database: Some("DB"),
            schema: None,
            warehouse: Some("WH"),
            role: None,
            parameters: Parameters::default(),
        };

        let written = serde_json::to_string(&request).unwrap();
        for part in [
            r#""statement":"SELECT 1""#,
            r#""timeout":30"#,
            r#""database":"DB""#,
            r#""warehouse":"WH""#,
            r#""MULTI_STATEMENT_COUNT":"1""#,
        ] {
            assert!(written.contains(part), "{part} is not in {written}");
        }
        assert!(!written.contains("schema"), "{written}");
        assert!(!written.contains("role"), "{written}");
    }

    #[test]
    fn a_result_reads_its_rows_and_types() {
        let body = r#"{
            "resultSetMetaData": {
                "numRows": 2,
                "rowType": [{"name":"N","type":"fixed","scale":0},{"name":"S","type":"text"}],
                "partitionInfo": [{"rowCount":2}]
            },
            "data": [["1","a"],["2",null]],
            "code": "090001",
            "sqlState": "00000",
            "statementHandle": "h"
        }"#;

        let response: StatementResponse = serde_json::from_str(body).unwrap();
        assert_eq!(response.result_set_meta_data.row_type.len(), 2);
        assert_eq!(response.result_set_meta_data.partition_info.len(), 1);
        assert_eq!(response.result_set_meta_data.row_type[0].kind, "fixed");
        assert_eq!(response.result_set_meta_data.row_type[0].scale, Some(0));
        assert_eq!(
            response.data,
            vec![
                vec![Some("1".to_owned()), Some("a".to_owned())],
                vec![Some("2".to_owned()), None],
            ]
        );
        assert_eq!(response.statement_handle.as_deref(), Some("h"));
    }

    #[test]
    fn an_error_reads_its_code_and_sqlstate() {
        let body = r#"{"code":"002003","message":"Object does not exist","sqlState":"42S02"}"#;
        let error: ErrorResponse = serde_json::from_str(body).unwrap();
        assert_eq!(error.code.as_deref(), Some("002003"));
        assert_eq!(error.sql_state.as_deref(), Some("42S02"));
    }
}
