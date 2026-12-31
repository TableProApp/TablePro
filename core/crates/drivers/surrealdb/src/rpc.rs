use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};

/// The bound variables of a `query`, by their `$p<n>` name, each kept as
/// raw JSON so a `Json` cell goes back with its key order and number
/// precision intact.
pub(crate) type Variables = BTreeMap<String, Box<RawValue>>;

/// `null` as a raw value, the stand-in when a value is missing or cannot be
/// built.
pub(crate) fn null_raw() -> Box<RawValue> {
    RawValue::NULL.to_owned()
}

/// A value as raw JSON, `null` if it cannot serialize.
pub(crate) fn to_raw<T: Serialize + ?Sized>(value: &T) -> Box<RawValue> {
    to_raw_value(value).unwrap_or_else(|_| null_raw())
}

/// The first meaningful byte of a raw JSON value, which tells null, bool,
/// string, number, array and object apart without decoding it.
pub(crate) fn lead(raw: &RawValue) -> Option<u8> {
    raw.get().bytes().find(|byte| !byte.is_ascii_whitespace())
}

/// A `query` RPC: the statement, and the bound variables as a second
/// parameter when there are any. SurrealDB binds each by name, so the
/// dialect writes `$p0`, `$p1` and so on and the map carries them.
#[derive(Debug, Serialize)]
pub(crate) struct QueryBody {
    pub(crate) id: u64,
    pub(crate) method: &'static str,
    pub(crate) params: Vec<Box<RawValue>>,
}

impl QueryBody {
    pub(crate) fn new(id: u64, statement: &str, variables: Variables) -> Self {
        let mut params = vec![to_raw(statement)];
        if !variables.is_empty() {
            params.push(to_raw(&variables));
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
    pub(crate) result: Option<Box<RawValue>>,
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
/// `ERR`; on `ERR` the `result` is the server's message. The value is kept
/// as its own JSON text so a cell preserves the digits and key order the
/// server sent.
#[derive(Debug, Deserialize)]
pub(crate) struct StatementResult {
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default = "null_raw")]
    pub(crate) result: Box<RawValue>,
}

impl StatementResult {
    pub(crate) fn is_failure(&self) -> bool {
        self.status.eq_ignore_ascii_case("ERR")
    }
}

/// The statement results a `query` reply carries. A method other than
/// `query` answers with one value, taken as a single OK result.
pub(crate) fn statement_results(result: Box<RawValue>) -> Vec<StatementResult> {
    match serde_json::from_str::<Vec<Box<RawValue>>>(result.get()) {
        Ok(entries) => entries
            .into_iter()
            .map(|entry| match serde_json::from_str::<StatementResult>(entry.get()) {
                Ok(parsed) => parsed,
                Err(_) => StatementResult {
                    status: "OK".to_owned(),
                    result: entry,
                },
            })
            .collect(),
        Err(_) => vec![StatementResult {
            status: "OK".to_owned(),
            result,
        }],
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_query_body_leaves_out_an_empty_variable_map() {
        let bare = QueryBody::new(1, "SELECT 1", Variables::new());
        assert_eq!(bare.params.len(), 1);

        let mut variables = Variables::new();
        variables.insert("p0".to_owned(), to_raw(&json!(7)));
        let bound = QueryBody::new(2, "SELECT $p0", variables);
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
        assert_eq!(results[1].result.get(), r#""boom""#);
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
