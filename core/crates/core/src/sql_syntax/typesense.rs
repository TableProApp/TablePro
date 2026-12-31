//! Typesense's REST-console requests as the editor takes them: one
//! request a block, a `METHOD /path` line and an optional JSON body. What
//! a request does is read from its method and path, not from a parse.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// The path segments a `POST` reads rather than writes.
const READ_POST_SEGMENTS: &[&str] = &["search", "multi_search"];

/// Whether console text may go into the query history. A request to the
/// `/keys` API creates or reads an API key, so the whole text is withheld.
pub fn history_recording(text: &str) -> HistoryRecording {
    if targets_keys(text) {
        HistoryRecording::Withhold(WithholdReason::CredentialStatement)
    } else {
        HistoryRecording::Record
    }
}

fn targets_keys(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| word.trim_start_matches('/').to_ascii_lowercase().starts_with("keys"))
}

/// The strictest access among the requests of `text`. A `DELETE` removes a
/// collection or a document; any request the module cannot prove is a read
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
        "GET" => StatementAccess::Read,
        "POST" if last_segment(path).is_some_and(|segment| READ_POST_SEGMENTS.contains(&segment)) => {
            StatementAccess::Read
        }
        _ => StatementAccess::Write,
    }
}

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
    fn a_request_to_the_keys_api_is_withheld() {
        for text in ["POST /keys\n{\"actions\":[\"*\"]}", "GET /keys", "DELETE /keys/1"] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_requests_are_kept() {
        for text in [
            "GET /collections",
            "POST /collections/books/documents\n{\"title\": \"a\"}",
            "GET /collections/books/documents/search?q=ann",
        ] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn reads_writes_and_removals_are_told_apart() {
        assert_eq!(script_access("GET /collections/books"), StatementAccess::Read);
        assert_eq!(script_access("POST /multi_search\n{}"), StatementAccess::Read);
        assert_eq!(
            script_access("POST /collections/books/documents\n{}"),
            StatementAccess::Write
        );
        assert_eq!(script_access("PATCH /collections/books\n{}"), StatementAccess::Write);
        assert_eq!(script_access("DELETE /collections/books"), StatementAccess::Destructive);
    }
}
