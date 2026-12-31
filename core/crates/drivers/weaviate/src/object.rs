//! Weaviate's own calls: the schema, a class's object count, a page of
//! objects, and a GraphQL query. The editor and the sidebar reach the
//! server through these, built in the crate rather than through
//! `tablepro_core::document`, which writes mongosh.

use http::Method;
use hyper::body::Bytes;
use serde::Deserialize;
use serde_json::value::RawValue;
use tablepro_core::DriverError;
use tablepro_net::http::RequestStage;

use crate::client::WeaviateClient;
use crate::errors::{GraphQlError, graphql_errors, refused};

/// The object's UUID, the key of every class.
pub(crate) const ID_COLUMN: &str = "id";
/// The stored vector, read only, shown as a last column.
pub(crate) const VECTOR_COLUMN: &str = "vector";

#[derive(Debug, Deserialize)]
struct Schema {
    #[serde(default)]
    classes: Vec<WeaviateClass>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WeaviateClass {
    #[serde(default)]
    pub(crate) class: String,
    #[serde(default)]
    pub(crate) properties: Vec<WeaviateProperty>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WeaviateProperty {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default, rename = "dataType")]
    pub(crate) data_type: Vec<String>,
}

impl WeaviateProperty {
    /// A Weaviate `dataType` is an array; the first entry names the type,
    /// and a cross reference names the class it points at.
    pub(crate) fn type_name(&self) -> &str {
        self.data_type.first().map(String::as_str).unwrap_or("text")
    }
}

/// Every class the cluster holds, from `/v1/schema`.
pub(crate) async fn schema(client: &WeaviateClient) -> Result<Vec<WeaviateClass>, DriverError> {
    let answer = client
        .send(RequestStage::Statement, Method::GET, "/v1/schema", None)
        .await?;
    if !answer.status.is_success() {
        return Err(refused(answer.status, &answer.body));
    }
    let schema: Schema = serde_json::from_slice(&answer.body)
        .map_err(|error| DriverError::Protocol(format!("`/v1/schema` could not be read: {error}")))?;
    Ok(schema.classes)
}

/// One class, or `None` when the cluster holds no such class.
pub(crate) async fn class_named(client: &WeaviateClient, name: &str) -> Result<Option<WeaviateClass>, DriverError> {
    Ok(schema(client).await?.into_iter().find(|class| class.class == name))
}

/// A class's object count, from `Aggregate { meta { count } }`, which is
/// exact.
pub(crate) async fn count(client: &WeaviateClient, class: &str) -> Result<u64, DriverError> {
    let query = format!("{{ Aggregate {{ {class} {{ meta {{ count }} }} }} }}");
    let data = graphql(client, &query).await?;
    data.get("Aggregate")
        .and_then(|aggregate| aggregate.get(class))
        .and_then(|entries| entries.as_array())
        .and_then(|entries| entries.first())
        .and_then(|entry| entry.get("meta"))
        .and_then(|meta| meta.get("count"))
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| DriverError::Protocol("the aggregate returned no count".to_owned()))
}

/// Run a GraphQL query and return its `data`, turning any `errors` the
/// answer carries into a `DriverError`.
pub(crate) async fn graphql(client: &WeaviateClient, query: &str) -> Result<serde_json::Value, DriverError> {
    let data = graphql_data(client, query).await?;
    serde_json::from_str(&data)
        .map_err(|error| DriverError::Protocol(format!("the GraphQL answer could not be read: {error}")))
}

/// The `data` of a GraphQL answer as the server wrote it, so a cell keeps
/// the exact digits and key order a parsed `Value` would drop. Any
/// `errors` the answer carries become a `DriverError`.
pub(crate) async fn graphql_data(client: &WeaviateClient, query: &str) -> Result<String, DriverError> {
    #[expect(
        clippy::disallowed_types,
        reason = "outgoing GraphQL request body; key order is irrelevant"
    )]
    let body = serde_json::json!({ "query": query });
    let body = Bytes::from(
        serde_json::to_vec(&body)
            .map_err(|error| DriverError::Protocol(format!("a GraphQL request could not be written: {error}")))?,
    );
    let answer = client
        .send(RequestStage::Statement, Method::POST, "/v1/graphql", Some(body))
        .await?;
    if !answer.status.is_success() {
        return Err(refused(answer.status, &answer.body));
    }
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        data: Option<Box<RawValue>>,
        #[serde(default)]
        errors: Vec<GraphQlError>,
    }
    let reply: Reply = serde_json::from_slice(&answer.body)
        .map_err(|error| DriverError::Protocol(format!("the GraphQL answer could not be read: {error}")))?;
    if let Some(error) = graphql_errors(&reply.errors) {
        return Err(error);
    }
    Ok(reply
        .data
        .map_or_else(|| "null".to_owned(), |data| data.get().to_owned()))
}
