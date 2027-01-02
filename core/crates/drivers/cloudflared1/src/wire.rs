//! The Cloudflare D1 REST API, as far as the driver uses it.
//!
//! One statement goes to `/raw` in a `QueryBody`, and the answer is an
//! `Envelope`: the standard Cloudflare result/errors wrapper around one
//! `RawResult` per statement. `/raw` gives columns and rows as arrays,
//! which keeps the column order and tells apart two columns of one name.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Debug, Serialize)]
pub(crate) struct QueryBody<'a> {
    pub sql: &'a str,
    pub params: &'a [Json],
}

/// Statements that run one after the other, all kept or none.
#[derive(Debug, Serialize)]
pub(crate) struct BatchBody<'a> {
    pub batch: &'a [QueryBody<'a>],
}

/// The envelope every Cloudflare API answer carries. `result` is null on
/// a failure, so it is optional and read through `results`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Envelope {
    #[serde(default)]
    pub result: Option<Vec<RawResult>>,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub errors: Vec<ApiError>,
}

impl Envelope {
    pub(crate) fn results(self) -> Vec<RawResult> {
        self.result.unwrap_or_default()
    }
}

/// One statement's result from `/raw`.
#[derive(Debug, Deserialize)]
pub(crate) struct RawResult {
    #[serde(default)]
    pub results: RawRows,
    #[serde(default)]
    pub meta: Meta,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RawRows {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<Json>>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Meta {
    /// Rows the statement changed, those of its triggers and cascades
    /// among them, which SQLite's `changes()` leaves out.
    #[serde(default)]
    pub changes: u64,
}

/// D1 also sends a numeric `code`, dropped until there is a `ServerCode`
/// of its own to map it to.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ApiError {
    #[serde(default)]
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raw_answer_reads_its_columns_rows_and_change_count() {
        let body = r#"{
            "result": [ {
                "results": { "columns": ["id","name"], "rows": [[1,"a"],[2,"b"]] },
                "meta": { "changes": 0, "last_row_id": 0, "rows_read": 2 },
                "success": true
            } ],
            "errors": [],
            "messages": [],
            "success": true
        }"#;

        let envelope: Envelope = serde_json::from_str(body).unwrap();
        assert!(envelope.success);
        let results = envelope.results();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].results.columns, ["id", "name"]);
        assert_eq!(results[0].results.rows.len(), 2);
        assert_eq!(results[0].meta.changes, 0);
    }

    #[test]
    fn a_failed_answer_keeps_its_error() {
        let body = r#"{ "result": null, "success": false,
            "errors": [ { "code": 7500, "message": "no such table: t" } ] }"#;

        let envelope: Envelope = serde_json::from_str(body).unwrap();

        assert!(!envelope.success);
        assert_eq!(envelope.errors.len(), 1);
        assert_eq!(envelope.errors[0].message, "no such table: t");
        assert!(envelope.results().is_empty());
    }
}
