//! What the editor takes, and whether it only reads. Weaviate has no
//! read-only session, so a read-only connection refuses anything but a
//! read before it is sent (`ReadOnlyEnforcement::ClientGuard`). An input
//! it cannot classify is treated as a write.

use http::Method;

/// One thing the editor runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// A GraphQL query, `{ Get { ... } }`. Weaviate's GraphQL has no
    /// mutations, so every GraphQL request is a read.
    GraphQl(String),
    /// A REST console line, `GET /v1/objects?class=Article`.
    Console {
        method: Method,
        path: String,
        body: Option<String>,
    },
}

/// Read the editor text as a GraphQL query or a REST console request.
/// `None` when it is neither.
pub(crate) fn parse(text: &str) -> Option<Request> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        return Some(Request::GraphQl(trimmed.to_owned()));
    }
    let (head, body) = match trimmed.split_once('\n') {
        Some((head, rest)) => (
            head.trim(),
            Some(rest.trim().to_owned()).filter(|body| !body.is_empty()),
        ),
        None => (trimmed, None),
    };
    let (method, path) = head.split_once(char::is_whitespace)?;
    let method = Method::try_from(method.trim().to_ascii_uppercase().as_str()).ok()?;
    let path = path.trim();
    if !path.starts_with('/') {
        return None;
    }
    Some(Request::Console {
        method,
        path: path.to_owned(),
        body,
    })
}

/// Whether the request only reads. A `POST /v1/graphql` is a read, since
/// GraphQL is; anything but `GET` and `HEAD` otherwise is a write.
pub(crate) fn is_read(request: &Request) -> bool {
    match request {
        Request::GraphQl(_) => true,
        Request::Console { method, path, .. } => {
            if path.starts_with("/v1/graphql") {
                return true;
            }
            matches!(*method, Method::GET | Method::HEAD)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_graphql_query_is_a_read() {
        let request = parse("{ Get { Article { title } } }").expect("a request");
        assert!(matches!(request, Request::GraphQl(_)));
        assert!(is_read(&request));
    }

    #[test]
    fn a_get_console_line_is_a_read_and_a_post_is_a_write() {
        let get = parse("GET /v1/objects?class=Article&limit=10").expect("a request");
        assert!(is_read(&get));
        let post = parse("POST /v1/objects\n{\"class\":\"Article\"}").expect("a request");
        assert!(!is_read(&post));
        if let Request::Console { body, .. } = &post {
            assert_eq!(body.as_deref(), Some("{\"class\":\"Article\"}"));
        } else {
            panic!("expected a console request");
        }
    }

    #[test]
    fn a_graphql_over_rest_is_a_read_and_junk_is_neither() {
        let graphql = parse("POST /v1/graphql\n{\"query\":\"{ Get { Article { title } } }\"}").expect("a request");
        assert!(is_read(&graphql));
        assert!(parse("hello there").is_none());
        assert!(parse("").is_none());
    }
}
