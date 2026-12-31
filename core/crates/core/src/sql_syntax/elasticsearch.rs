//! Elasticsearch's Kibana-console requests as the editor takes them: one
//! request a block, a `METHOD /path` line and an optional JSON body. What
//! a request does is read from its method and the last segment of its
//! path, not from a parse.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// The `POST` endpoints that only read. Any other `POST`, every `PUT` and
/// `PATCH`, and an unknown method are writes.
const READ_POST_ENDPOINTS: &[&str] = &[
    "_search",
    "_msearch",
    "_count",
    "_sql",
    "_pit",
    "_mget",
    "_mtermvectors",
    "_termvectors",
    "_field_caps",
    "_validate",
    "_explain",
    "_analyze",
    "_rank_eval",
    "_terms_enum",
    "_render",
    "_search_shards",
];

/// Whether console text may go into the query history. A request to the
/// security API, or a body that names a password or an API key, keeps the
/// whole text out.
pub fn history_recording(text: &str) -> HistoryRecording {
    let lower = text.to_ascii_lowercase();
    let carries = lower.contains("_security") || lower.contains("\"password\"") || lower.contains("\"api_key\"");
    if carries {
        HistoryRecording::Withhold(WithholdReason::CredentialStatement)
    } else {
        HistoryRecording::Record
    }
}

/// The strictest access among the requests of `text`. A `DELETE` removes
/// documents or an index; any request the module cannot prove is a read
/// counts as a write, so a read-only connection refuses it.
pub fn script_access(text: &str) -> StatementAccess {
    super::console_split::requests(text)
        .iter()
        .map(|block| access(block))
        .max()
        .unwrap_or(StatementAccess::Read)
}

fn access(block: &str) -> StatementAccess {
    let (method, path) = super::console_split::request_header(block);
    match method.as_str() {
        "DELETE" => StatementAccess::Destructive,
        "GET" | "HEAD" => StatementAccess::Read,
        "POST" if last_segment(path).is_some_and(|segment| READ_POST_ENDPOINTS.contains(&segment)) => {
            StatementAccess::Read
        }
        _ => StatementAccess::Write,
    }
}

/// The last `/`-separated segment of a path, without its query string.
fn last_segment(path: &str) -> Option<&str> {
    path.split('?')
        .next()
        .unwrap_or(path)
        .rsplit('/')
        .find(|segment| !segment.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    #[test]
    fn a_request_that_carries_a_secret_is_withheld() {
        for text in [
            "POST /_security/user/ann\n{\"password\": \"s3cret\"}",
            "PUT /_security/api_key\n{\"name\": \"k\"}",
            "POST /books/_doc\n{\"password\": \"s3cret\"}",
        ] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_requests_are_kept() {
        for text in [
            "GET /books/_search\n{\"query\": {\"match_all\": {}}}",
            "GET /_cat/indices",
            "POST /books/_doc\n{\"title\": \"a book\"}",
        ] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn reads_writes_and_removals_are_told_apart() {
        assert_eq!(script_access("GET /books/_doc/1"), StatementAccess::Read);
        assert_eq!(script_access("POST /books/_search\n{}"), StatementAccess::Read);
        assert_eq!(script_access("POST /books/_doc\n{}"), StatementAccess::Write);
        assert_eq!(script_access("PUT /books/_doc/1\n{}"), StatementAccess::Write);
        assert_eq!(script_access("DELETE /books"), StatementAccess::Destructive);
        assert_eq!(
            script_access("GET /books/_search\n{}\n\nDELETE /books"),
            StatementAccess::Destructive
        );
    }
}
