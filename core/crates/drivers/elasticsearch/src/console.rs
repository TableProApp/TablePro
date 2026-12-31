//! Kibana Dev Tools console input: one request as `METHOD /path` with an
//! optional JSON body on the lines below. The app highlights it as JSON.
//!
//! The grammar that splits a multi-request script, highlights it and finds
//! the requests that carry a secret belongs in `tablepro-core` beside the
//! Redis and MongoDB grammars; see `core/docs/drivers/elasticsearch.md`.
//! This parser reads the one request a run sends and classifies it for the
//! read-only guard.

use http::Method;
use tablepro_core::{DriverError, ServerDiagnostics};

/// One parsed console request.
pub(crate) struct ConsoleRequest {
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) body: Option<String>,
}

/// The `POST` endpoints that only read. Any other `POST`, every `PUT` and
/// `DELETE`, and an unknown request are treated as writes.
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

/// Parse the one request a run sends. The first non-empty line names the
/// method and path; the rest is the body.
pub(crate) fn parse(text: &str) -> Result<ConsoleRequest, DriverError> {
    let trimmed = text.trim();
    let mut lines = trimmed.lines();
    let header = lines.next().unwrap_or("").trim();
    let (method_word, rest) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
    let method =
        match_method(method_word).ok_or_else(|| syntax("a request starts with GET, POST, PUT, DELETE or HEAD"))?;
    let path = normalize(rest.trim());
    if path.is_empty() {
        return Err(syntax("a request names a path, such as /_search"));
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    let body = body.trim();
    Ok(ConsoleRequest {
        method,
        path,
        body: (!body.is_empty()).then(|| body.to_owned()),
    })
}

/// Whether the request only reads, for the read-only guard.
pub(crate) fn is_read(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::HEAD => true,
        Method::POST => last_segment(path).is_some_and(|segment| READ_POST_ENDPOINTS.contains(&segment)),
        _ => false,
    }
}

fn match_method(word: &str) -> Option<Method> {
    match word.to_ascii_uppercase().as_str() {
        "GET" => Some(Method::GET),
        "POST" => Some(Method::POST),
        "PUT" => Some(Method::PUT),
        "DELETE" => Some(Method::DELETE),
        "HEAD" => Some(Method::HEAD),
        _ => None,
    }
}

fn normalize(path: &str) -> String {
    match path {
        "" => String::new(),
        path if path.starts_with('/') => path.to_owned(),
        path => format!("/{path}"),
    }
}

/// The last path segment, ignoring a query string: `/books/_search?x=1`
/// has `_search`.
fn last_segment(path: &str) -> Option<&str> {
    path.split('?')
        .next()
        .unwrap_or(path)
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|segment| !segment.is_empty())
}

fn syntax(detail: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(None, format!("SyntaxError: {detail}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_splits_into_method_path_and_body() {
        let request = parse("POST /books/_search\n{\n  \"query\": { \"match_all\": {} }\n}").expect("a request");

        assert_eq!(request.method, Method::POST);
        assert_eq!(request.path, "/books/_search");
        assert_eq!(
            request.body.as_deref(),
            Some("{\n  \"query\": { \"match_all\": {} }\n}")
        );
    }

    #[test]
    fn a_path_without_a_leading_slash_gets_one_and_a_bare_method_is_refused() {
        assert_eq!(parse("GET _cat/indices").expect("a request").path, "/_cat/indices");
        assert!(parse("FETCH /x").is_err());
        assert!(parse("GET").is_err());
    }

    #[test]
    fn reads_are_get_head_and_the_search_family() {
        assert!(is_read(&Method::GET, "/books/_doc/1"));
        assert!(is_read(&Method::HEAD, "/books"));
        assert!(is_read(&Method::POST, "/books/_search?size=10"));
        assert!(is_read(&Method::POST, "/_sql"));
        assert!(!is_read(&Method::POST, "/books/_doc"));
        assert!(!is_read(&Method::POST, "/_bulk"));
        assert!(!is_read(&Method::PUT, "/books/_doc/1"));
        assert!(!is_read(&Method::DELETE, "/books"));
    }
}
