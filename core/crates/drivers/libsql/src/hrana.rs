//! Hrana 3 in JSON, as far as the driver uses it.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::wire_value::WireValue;

#[derive(Debug, Serialize)]
pub(crate) struct PipelineBody<'a> {
    pub baton: Option<&'a str>,
    pub requests: &'a [StreamRequest],
}

#[derive(Debug, Serialize)]
pub(crate) struct CursorBody<'a> {
    pub baton: Option<&'a str>,
    pub batch: &'a Batch,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamRequest {
    Execute { stmt: Stmt },
    Batch { batch: Batch },
    Describe { sql: String },
    GetAutocommit,
    Close,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct Batch {
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Step {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<Condition>,
    pub stmt: Stmt,
}

impl Step {
    pub(crate) fn new(stmt: Stmt) -> Self {
        Self { condition: None, stmt }
    }

    pub(crate) fn when(self, condition: Condition) -> Self {
        Self {
            condition: Some(condition),
            ..self
        }
    }
}

/// What a step waits for. The server skips a step whose condition does
/// not hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Condition {
    Ok { step: usize },
    Not { cond: Box<Condition> },
    Or { conds: Vec<Condition> },
    IsAutocommit,
}

impl Condition {
    pub(crate) fn in_transaction() -> Self {
        Self::Not {
            cond: Box::new(Self::IsAutocommit),
        }
    }

    pub(crate) fn never() -> Self {
        Self::Or { conds: Vec::new() }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Stmt {
    pub sql: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<Arg>,
    pub want_rows: bool,
}

impl Stmt {
    pub(crate) fn query(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            args: Vec::new(),
            want_rows: true,
        }
    }

    pub(crate) fn command(sql: impl Into<String>) -> Self {
        Self {
            want_rows: false,
            ..Self::query(sql)
        }
    }

    pub(crate) fn with_args(self, args: Vec<Arg>) -> Self {
        Self { args, ..self }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Arg {
    Null,
    /// In text, since a JSON number loses digits past 2^53.
    Integer {
        value: String,
    },
    Float {
        value: f64,
    },
    Text {
        value: String,
    },
    Blob {
        base64: String,
    },
}

#[derive(Debug, Deserialize)]
pub(crate) struct PipelineAnswer {
    pub baton: Option<String>,
    #[serde(default)]
    pub results: Vec<StreamResult>,
}

/// `response` or `error`, as `type` says.
#[derive(Debug, Deserialize)]
pub(crate) struct StreamResult {
    pub response: Option<StreamResponse>,
    pub error: Option<WireError>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct StreamResponse {
    pub result: Option<Box<RawValue>>,
    pub is_autocommit: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct WireError {
    #[serde(default)]
    pub message: String,
    pub code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BatchResult<'a> {
    #[serde(borrow, default)]
    pub step_results: Vec<Option<StmtResult<'a>>>,
    #[serde(default)]
    pub step_errors: Vec<Option<WireError>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct StmtResult<'a> {
    #[serde(borrow, default)]
    pub rows: Vec<Vec<WireValue<'a>>>,
    #[serde(default)]
    pub affected_row_count: u64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DescribeResult {
    #[serde(default)]
    pub is_readonly: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct WireColumn {
    pub name: Option<String>,
    pub decltype: Option<String>,
}

/// The first line of a cursor's answer.
#[derive(Debug, Deserialize)]
pub(crate) struct CursorHead {
    pub baton: Option<String>,
}

/// A later line: the fields the entry's `type` says are there.
#[derive(Debug, Deserialize)]
pub(crate) struct CursorLine<'a> {
    #[serde(rename = "type")]
    pub kind: &'a str,
    #[serde(default)]
    pub step: usize,
    #[serde(default)]
    pub cols: Vec<WireColumn>,
    #[serde(borrow, default)]
    pub row: Vec<WireValue<'a>>,
    #[serde(default)]
    pub affected_row_count: u64,
    pub error: Option<WireError>,
}

/// The body of an answer that is not 200. A server names the error in
/// `error`, as text or as an object of its own, or beside it.
#[derive(Debug, Deserialize)]
pub(crate) struct RefusalBody {
    pub error: Option<RefusalText>,
    pub message: Option<String>,
    pub code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum RefusalText {
    Text(String),
    Error(WireError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_written_as_hrana_names_it() {
        let step = Step::new(Stmt::query("SELECT ?1").with_args(vec![
            Arg::Integer {
                value: "9007199254740993".to_owned(),
            },
            Arg::Null,
            Arg::Blob {
                base64: "AP8".to_owned(),
            },
        ]))
        .when(Condition::in_transaction());
        let requests = [
            StreamRequest::Batch {
                batch: Batch { steps: vec![step] },
            },
            StreamRequest::GetAutocommit,
            StreamRequest::Close,
        ];
        let body = PipelineBody {
            baton: Some("b"),
            requests: &requests,
        };

        let written = serde_json::to_string(&body).unwrap();
        for part in [
            r#""baton":"b""#,
            r#""condition":{"type":"not","cond":{"type":"is_autocommit"}}"#,
            r#"{"type":"integer","value":"9007199254740993"},{"type":"null"},{"type":"blob","base64":"AP8"}"#,
            r#"{"type":"get_autocommit"},{"type":"close"}"#,
        ] {
            assert!(written.contains(part), "{part} is not in {written}");
        }
    }
}
