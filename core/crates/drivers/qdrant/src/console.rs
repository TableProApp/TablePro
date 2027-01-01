use http::Method;
use serde_json::value::RawValue;

/// One REST request as the editor and the browse builder write it:
/// `METHOD /path` on the first line, an optional JSON body on the rest.
/// The body is the raw text, so the keys and digits a save sends are the
/// ones the user wrote.
#[derive(Debug, Clone)]
pub(crate) struct Request {
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) body: Option<Box<RawValue>>,
}

impl Request {
    /// Whether the request only reads. Everything the driver cannot name
    /// as a read is treated as a write, so a read-only connection never
    /// sends one it has not vouched for.
    pub(crate) fn is_read(&self) -> bool {
        if self.method == Method::GET {
            return true;
        }
        if self.method != Method::POST {
            return false;
        }
        let tail = self.path.split('?').next().unwrap_or(&self.path).trim_end_matches('/');
        // Point-reading endpoints are POST because they carry a JSON body.
        tail.ends_with("/points/scroll")
            || tail.ends_with("/points/query")
            || tail.ends_with("/points/search")
            || tail.ends_with("/points/count")
            || tail.ends_with("/points/recommend")
            || tail.ends_with("/points/query/groups")
            || tail.ends_with("/points/search/groups")
            || tail.ends_with("/facet")
            // `POST /collections/<c>/points` with ids is a retrieve.
            || tail.ends_with("/points")
    }

    /// The collection the path names, if it is a `/collections/<name>/...`
    /// path.
    pub(crate) fn collection(&self) -> Option<String> {
        let path = self.path.split('?').next().unwrap_or(&self.path);
        let mut segments = path.trim_start_matches('/').split('/');
        (segments.next()? == "collections")
            .then(|| segments.next())
            .flatten()
            .map(|name| {
                percent_encoding::percent_decode_str(name)
                    .decode_utf8_lossy()
                    .into_owned()
            })
    }
}

/// Parse a console request, or `None` when the text is not one.
pub(crate) fn parse(text: &str) -> Option<Request> {
    let text = text.trim();
    let (head, rest) = text.split_once(['\n', '\r']).unwrap_or((text, ""));
    let mut parts = head.split_whitespace();
    let method = Method::from_bytes(parts.next()?.to_ascii_uppercase().as_bytes()).ok()?;
    let path = parts.next()?.to_owned();
    if !path.starts_with('/') {
        return None;
    }
    let body_text = rest.trim();
    let body = match body_text.is_empty() {
        true => None,
        false => Some(serde_json::from_str::<Box<RawValue>>(body_text).ok()?),
    };
    Some(Request { method, path, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_get_has_no_body_and_only_reads() {
        let request = parse("GET /collections").expect("a request");

        assert_eq!(request.method, Method::GET);
        assert_eq!(request.path, "/collections");
        assert!(request.body.is_none());
        assert!(request.is_read());
    }

    #[test]
    fn a_scroll_reads_and_names_its_collection() {
        let request = parse("POST /collections/docs/points/scroll\n{\"limit\": 10}").expect("a request");

        assert!(request.is_read());
        assert_eq!(request.collection().as_deref(), Some("docs"));
        // The body is kept as its raw text, not a reparsed value.
        assert_eq!(request.body.as_deref().map(RawValue::get), Some("{\"limit\": 10}"));
    }

    #[test]
    fn a_delete_is_a_write() {
        assert!(!parse("DELETE /collections/docs").expect("a request").is_read());
        assert!(!parse("PUT /collections/docs").expect("a request").is_read());
    }

    #[test]
    fn text_that_is_not_a_request_does_not_parse() {
        assert!(parse("SELECT 1").is_none());
        assert!(parse("POST collections/docs").is_none());
        assert!(parse("POST /collections/docs\n{ not json").is_none());
    }

    #[test]
    fn an_encoded_collection_name_decodes() {
        let request = parse("POST /collections/my%20docs/points/count\n{}").expect("a request");

        assert_eq!(request.collection().as_deref(), Some("my docs"));
    }
}
