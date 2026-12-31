use http::Method;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use tablepro_core::column::ColumnInfo;
use tablepro_core::meta::{ObjectInfo, ObjectKind, RowCountEstimate, SchemaInfo, TableEstimate};
use tablepro_core::{DriverError, StopRequest};
use tablepro_net::http::RequestStage;

use crate::endpoint::GROUP;
use crate::point;
use crate::rest::QdrantHttp;

/// How many points a collection's columns are found from. Enough to meet
/// the payload fields the points share, bounded so a large collection
/// costs one short scroll.
const SAMPLE_POINTS: u64 = 256;

/// The one group the sidebar shows, which collections sit under.
pub(crate) fn schemas() -> Vec<SchemaInfo> {
    vec![SchemaInfo {
        name: GROUP.to_owned(),
        is_default: true,
        is_system: false,
    }]
}

/// The server's collections, each a document table.
pub(crate) async fn collections(http: &QdrantHttp, stop: &StopRequest) -> Result<Vec<ObjectInfo>, DriverError> {
    let answer = http
        .send(Method::GET, "/collections", None, RequestStage::Statement, stop)
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    let mut objects: Vec<ObjectInfo> = result
        .get("collections")
        .and_then(|collections| collections.as_array())
        .map(|collections| {
            collections
                .iter()
                .filter_map(|entry| entry.get("name").and_then(|name| name.as_str()))
                .map(|name| ObjectInfo::new(Some(GROUP.to_owned()), name, ObjectKind::Table))
                .collect()
        })
        .unwrap_or_default();
    objects.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(objects)
}

/// The columns a sample of a collection's points lay out.
pub(crate) async fn columns(
    http: &QdrantHttp,
    collection: &str,
    stop: &StopRequest,
) -> Result<Vec<ColumnInfo>, DriverError> {
    #[expect(
        clippy::disallowed_types,
        reason = "outgoing scroll request body; key order is irrelevant"
    )]
    let body = json!({ "limit": SAMPLE_POINTS, "with_payload": true, "with_vector": true });
    let answer = http
        .send(
            Method::POST,
            &scroll_path(collection),
            Some(serde_json::to_vec(&body).unwrap_or_default()),
            RequestStage::Statement,
            stop,
        )
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    Ok(point::columns(&point::points_of(&result)))
}

/// The count the collection's metadata keeps.
pub(crate) async fn estimate(
    http: &QdrantHttp,
    collection: &str,
    stop: &StopRequest,
) -> Result<TableEstimate, DriverError> {
    let answer = http
        .send(
            Method::GET,
            &collection_path(collection),
            None,
            RequestStage::Statement,
            stop,
        )
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    let rows = result
        .get("points_count")
        .and_then(serde_json::Value::as_u64)
        .map_or(RowCountEstimate::Unknown, RowCountEstimate::Exact);
    Ok(TableEstimate {
        rows,
        heap_blocks: None,
    })
}

/// `/collections/<name>`, the name percent-encoded so a slash or space
/// in it cannot change the path.
pub(crate) fn collection_path(collection: &str) -> String {
    format!("/collections/{}", encode(collection))
}

pub(crate) fn scroll_path(collection: &str) -> String {
    format!("{}/points/scroll", collection_path(collection))
}

pub(crate) fn encode(segment: &str) -> String {
    utf8_percent_encode(segment, NON_ALPHANUMERIC).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_percent_encoded_into_the_path() {
        assert_eq!(collection_path("my docs"), "/collections/my%20docs");
        assert_eq!(scroll_path("a/b"), "/collections/a%2Fb/points/scroll");
    }

    #[test]
    fn the_sidebar_shows_one_default_group() {
        let schemas = schemas();

        assert_eq!(schemas.len(), 1);
        assert!(schemas[0].is_default && !schemas[0].is_system);
        assert_eq!(schemas[0].name, "default");
    }
}
