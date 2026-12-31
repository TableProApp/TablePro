use http::HeaderValue;
use http::header::HeaderName;

/// The namespace and database a request runs in. SurrealDB names them in
/// headers (`surreal-ns`, `surreal-db`), and the sign-in level in a pair
/// of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) namespace: Option<String>,
    pub(crate) database: Option<String>,
}

impl Scope {
    pub(crate) fn new(namespace: Option<String>, database: Option<String>) -> Self {
        let clean = |value: Option<String>| value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        Self {
            namespace: clean(namespace),
            database: clean(database),
        }
    }

    /// The scope with its database replaced, for a query tab that moved.
    pub(crate) fn with_database(&self, database: Option<String>) -> Self {
        Self::new(self.namespace.clone(), database)
    }

    /// The `surreal-ns` and `surreal-db` headers this scope sets.
    pub(crate) fn headers(&self) -> Vec<(HeaderName, HeaderValue)> {
        let mut headers = Vec::new();
        if let Some(namespace) = self.namespace.as_deref().and_then(header_value) {
            headers.push((HeaderName::from_static("surreal-ns"), namespace));
        }
        if let Some(database) = self.database.as_deref().and_then(header_value) {
            headers.push((HeaderName::from_static("surreal-db"), database));
        }
        headers
    }
}

/// A namespace or database name holds no control bytes, so it is a header
/// value as it stands; one that is not is left out rather than refused.
fn header_value(value: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_parts_are_dropped_and_the_rest_become_headers() {
        let scope = Scope::new(Some(" app ".to_owned()), Some(String::new()));

        assert_eq!(scope.namespace.as_deref(), Some("app"));
        assert_eq!(scope.database, None);
        assert_eq!(scope.headers().len(), 1);
    }
}
