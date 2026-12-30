//! The shapes of the REST answers the driver reads. Only the fields it
//! uses are named; serde ignores the rest.

use serde::Deserialize;

/// `GET /`: what the node says about itself.
#[derive(Debug, Deserialize)]
pub(crate) struct RootInfo {
    #[serde(default)]
    pub(crate) version: VersionInfo,
    #[serde(default)]
    pub(crate) tagline: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct VersionInfo {
    #[serde(default)]
    pub(crate) number: String,
    /// `opensearch` on an OpenSearch node. Elasticsearch leaves it out.
    #[serde(default)]
    pub(crate) distribution: Option<String>,
}

/// One line of `GET /_cat/indices?format=json&bytes=b`.
#[derive(Debug, Deserialize)]
pub(crate) struct CatIndex {
    pub(crate) index: String,
    #[serde(rename = "docs.count", default)]
    pub(crate) docs_count: Option<String>,
    #[serde(rename = "store.size", default)]
    pub(crate) store_size: Option<String>,
    #[serde(default)]
    pub(crate) status: Option<String>,
}

/// `GET /_count` and `GET /<index>/_count`.
#[derive(Debug, Deserialize)]
pub(crate) struct CountReply {
    pub(crate) count: u64,
}

/// The error an answer that is not 2xx carries. The `error` field is an
/// object on a modern cluster and a bare string on an older or simpler
/// one, so both are read.
#[derive(Debug, Deserialize)]
pub(crate) struct ErrorBody {
    #[serde(default)]
    pub(crate) error: Option<ErrorText>,
    #[serde(default)]
    pub(crate) status: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum ErrorText {
    Structured(ErrorCause),
    Plain(String),
}

#[derive(Debug, Deserialize)]
pub(crate) struct ErrorCause {
    #[serde(default, rename = "type")]
    pub(crate) error_type: Option<String>,
    #[serde(default)]
    pub(crate) reason: Option<String>,
}
