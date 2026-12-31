//! Trino's `QueryResults`, the JSON answer to a statement request and to
//! every poll that follows it.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryResults {
    #[cfg_attr(not(test), expect(dead_code, reason = "wire field, surfaced in a follow-up"))]
    pub(crate) id: String,
    /// The GET to bring the next batch. Absent once the query is done.
    pub(crate) next_uri: Option<String>,
    /// The columns, sent once the query has them. A later poll repeats
    /// them, so the first one that carries them wins.
    pub(crate) columns: Option<Vec<ColumnMeta>>,
    /// A batch of rows, each a list of JSON values in column order.
    pub(crate) data: Option<Vec<Vec<serde_json::Value>>>,
    pub(crate) error: Option<QueryError>,
    /// `INSERT`, `DELETE`, `CREATE TABLE`, and so on, for a statement that
    /// is not a read.
    #[expect(dead_code, reason = "wire field, surfaced in a follow-up")]
    pub(crate) update_type: Option<String>,
    pub(crate) update_count: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ColumnMeta {
    pub(crate) name: String,
    #[serde(rename = "type")]
    pub(crate) type_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryError {
    pub(crate) message: String,
    #[expect(dead_code, reason = "wire field, surfaced in a follow-up")]
    pub(crate) error_code: Option<i32>,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by stop classification, wired in a follow-up")
    )]
    pub(crate) error_name: Option<String>,
    #[cfg_attr(not(test), expect(dead_code, reason = "wire field, surfaced in a follow-up"))]
    pub(crate) error_type: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_reads_its_columns_rows_and_next_uri() {
        let body = br#"{
            "id": "20240101_000000_00000_abcde",
            "nextUri": "http://host:8080/v1/statement/x/2",
            "columns": [{"name": "n", "type": "integer", "typeSignature": {}}],
            "data": [[1], [2]]
        }"#;

        let results: QueryResults = serde_json::from_slice(body).expect("an answer");

        assert_eq!(results.id, "20240101_000000_00000_abcde");
        assert_eq!(results.next_uri.as_deref(), Some("http://host:8080/v1/statement/x/2"));
        assert_eq!(results.columns.expect("columns").len(), 1);
        assert_eq!(results.data.expect("rows").len(), 2);
        assert!(results.error.is_none());
    }

    #[test]
    fn an_answer_reads_its_error() {
        let body = br#"{
            "id": "q",
            "error": {"message": "line 1:8: Table x does not exist", "errorCode": 46, "errorName": "TABLE_NOT_FOUND", "errorType": "USER_ERROR"}
        }"#;

        let results: QueryResults = serde_json::from_slice(body).expect("an answer");
        let error = results.error.expect("an error");

        assert_eq!(error.error_name.as_deref(), Some("TABLE_NOT_FOUND"));
        assert_eq!(error.error_type.as_deref(), Some("USER_ERROR"));
    }
}
