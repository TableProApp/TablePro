use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A `query` RPC: the statement, and the bound variables as a second
/// parameter when there are any. SurrealDB binds each by name, so the
/// dialect writes `$p0`, `$p1` and so on and the map carries them.
#[derive(Debug, Serialize)]
pub(crate) struct QueryBody {
    pub(crate) id: u64,
    pub(crate) method: &'static str,
    pub(crate) params: Vec<Value>,
}

impl QueryBody {
    pub(crate) fn new(id: u64, statement: &str, variables: Value) -> Self {
        let mut params = vec![json!(statement)];
        if matches!(&variables, Value::Object(map) if !map.is_empty()) {
            params.push(variables);
        }
        Self {
            id,
            method: "query",
            params,
        }
    }

    /// A method that takes no parameters, such as `version`.
    pub(crate) fn method(id: u64, method: &'static str) -> Self {
        Self {
            id,
            method,
            params: Vec::new(),
        }
    }
}

/// The RPC reply: a result or a transport-level error, never both.
#[derive(Debug, Deserialize)]
pub(crate) struct Envelope {
    #[serde(default)]
    pub(crate) result: Option<Value>,
    #[serde(default)]
    pub(crate) error: Option<RpcError>,
}

/// The error of the RPC call itself, not of a statement in it.
#[derive(Debug, Deserialize)]
pub(crate) struct RpcError {
    #[serde(default)]
    pub(crate) code: i64,
    #[serde(default)]
    pub(crate) message: String,
}

/// One statement's outcome inside a `query` reply. `status` is `OK` or
/// `ERR`; on `ERR` the `result` is the server's message.
#[derive(Debug, Deserialize)]
pub(crate) struct StatementResult {
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) result: Value,
}

impl StatementResult {
    pub(crate) fn is_failure(&self) -> bool {
        self.status.eq_ignore_ascii_case("ERR")
    }
}

/// The statement results a `query` reply carries. A method other than
/// `query` answers with one value, taken as a single OK result.
pub(crate) fn statement_results(result: Value) -> Vec<StatementResult> {
    match result {
        Value::Array(entries) => entries
            .into_iter()
            .map(|entry| {
                serde_json::from_value(entry).unwrap_or(StatementResult {
                    status: "OK".to_owned(),
                    result: Value::Null,
                })
            })
            .collect(),
        other => vec![StatementResult {
            status: "OK".to_owned(),
            result: other,
        }],
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build variables with json!; key order is irrelevant to the assertions"
    )]

    use super::*;

    #[test]
    fn a_query_body_leaves_out_an_empty_variable_map() {
        let bare = QueryBody::new(1, "SELECT 1", json!({}));
        assert_eq!(bare.params.len(), 1);

        let bound = QueryBody::new(2, "SELECT $p0", json!({ "p0": 7 }));
        assert_eq!(bound.params.len(), 2);
    }

    #[test]
    fn a_reply_splits_into_its_statement_results() {
        let envelope: Envelope = serde_json::from_str(
            r#"{"result":[{"status":"OK","result":[{"id":1}]},{"status":"ERR","result":"boom"}]}"#,
        )
        .expect("an envelope");
        let results = statement_results(envelope.result.expect("a result"));

        assert_eq!(results.len(), 2);
        assert!(!results[0].is_failure());
        assert!(results[1].is_failure());
        assert_eq!(results[1].result, json!("boom"));
    }

    #[test]
    fn a_call_error_is_read_apart_from_a_result() {
        let envelope: Envelope =
            serde_json::from_str(r#"{"error":{"code":-32000,"message":"parse error"}}"#).expect("an envelope");
        let error = envelope.error.expect("an error");

        assert_eq!(error.code, -32000);
        assert_eq!(error.message, "parse error");
    }
}
