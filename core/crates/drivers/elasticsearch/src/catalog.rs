//! Reading the cluster's shape: its indices, an index's mapping as
//! columns, and a document count. These are the REST calls the driver
//! makes itself. The grid read, filter and write of an index need the
//! Query DSL layer that belongs in `tablepro-core`; see
//! `core/docs/drivers/elasticsearch.md`.

use http::Method;
use hyper::body::Bytes;
use serde_json::Value;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType};
use tablepro_core::meta::{ObjectInfo, ObjectKind, RowCountEstimate, SchemaInfo, TableEstimate, TableInfo};
use tablepro_core::{DriverError, LossPhase};
use tablepro_net::http::RequestStage;

use crate::endpoint::ElasticsearchEndpoint;
use crate::wire::{CatIndex, CountReply};

/// The one logical database every index sits under. Elasticsearch has no
/// schema, so this names the sidebar's single group.
pub(crate) const DEFAULT_SCHEMA: &str = "default";

/// The document's identity, its index and its relevance, in front of the
/// mapping's own fields. Immutable: a save cannot set them.
pub(crate) const ID_COLUMN: &str = "_id";
pub(crate) const INDEX_COLUMN: &str = "_index";
pub(crate) const SCORE_COLUMN: &str = "_score";

/// One catalogue read over the cluster's REST API.
pub(crate) struct Catalog<'a> {
    pub(crate) endpoint: &'a ElasticsearchEndpoint,
}

impl Catalog<'_> {
    async fn get(&self, path: &str) -> Result<Bytes, DriverError> {
        self.endpoint
            .client()
            .raw(RequestStage::Statement, Method::GET, path, None)
            .await
            .and_then(|response| match response.status.is_success() {
                true => Ok(response.body),
                false => Err(crate::errors::refused(response.status, &response.body)),
            })
            .map_err(|error| self.explain(error))
    }

    fn explain(&self, error: DriverError) -> DriverError {
        match error {
            DriverError::ConnectionLost { .. } => DriverError::ConnectionLost {
                during: LossPhase::Statement,
            },
            other => other,
        }
    }

    /// The cluster is one logical database.
    pub(crate) fn schemas(&self) -> Vec<SchemaInfo> {
        vec![SchemaInfo {
            name: DEFAULT_SCHEMA.to_owned(),
            is_default: true,
            is_system: false,
        }]
    }

    /// Every open index, each as a table. Indices whose name starts with a
    /// dot are Elasticsearch's own and are left out.
    pub(crate) async fn indices(&self) -> Result<Vec<ObjectInfo>, DriverError> {
        let body = self
            .get("/_cat/indices?format=json&bytes=b&h=index,docs.count,store.size,status")
            .await?;
        let listed: Vec<CatIndex> = serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the index list could not be read: {error}")))?;
        let mut objects: Vec<ObjectInfo> = listed
            .into_iter()
            .filter(|index| !index.index.starts_with('.'))
            .map(|index| ObjectInfo {
                schema: Some(DEFAULT_SCHEMA.to_owned()),
                name: index.index,
                kind: ObjectKind::Table,
                parent_table: None,
            })
            .collect();
        objects.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(objects)
    }

    /// An index's fields as columns, the document's `_id`, `_index` and
    /// `_score` in front. A wildcard or an alias names more than one index,
    /// so every mapping that comes back is merged.
    pub(crate) async fn columns(&self, index: &str) -> Result<Vec<ColumnInfo>, DriverError> {
        let body = self.get(&format!("/{}/_mapping", encode(index))).await?;
        let root: Value = serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the mapping could not be read: {error}")))?;
        let mut columns = vec![
            meta_column(ID_COLUMN, "keyword", true),
            meta_column(INDEX_COLUMN, "keyword", false),
            meta_column(SCORE_COLUMN, "float", false),
        ];
        columns.extend(mapping_columns(&root));
        Ok(columns)
    }

    /// The count an index keeps, which a refresh still pending can leave a
    /// little behind, so it reads as an estimate.
    pub(crate) async fn estimate(&self, index: &str) -> Result<TableEstimate, DriverError> {
        let body = self.get(&format!("/{}/_count", encode(index))).await?;
        let reply: CountReply = serde_json::from_slice(&body)
            .map_err(|error| DriverError::Protocol(format!("the count could not be read: {error}")))?;
        Ok(TableEstimate {
            rows: RowCountEstimate::Approximate(reply.count),
            heap_blocks: None,
        })
    }

    /// The index's store size, from `_cat/indices`.
    pub(crate) async fn table_info(&self, index: &str) -> Result<TableInfo, DriverError> {
        let body = self
            .get(&format!(
                "/_cat/indices/{}?format=json&bytes=b&h=index,store.size",
                encode(index)
            ))
            .await?;
        let listed: Vec<CatIndex> = serde_json::from_slice(&body).unwrap_or_default();
        let total = listed
            .into_iter()
            .find(|entry| entry.index == index)
            .and_then(|entry| entry.store_size)
            .and_then(|size| size.parse::<u64>().ok());
        Ok(TableInfo {
            comment: None,
            data_bytes: None,
            index_bytes: None,
            total_bytes: total,
        })
    }
}

fn meta_column(name: &str, es_type: &str, primary_key: bool) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: ColumnType::untyped_text(es_type),
        nullable: !primary_key,
        primary_key,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

/// The leaf fields of every mapping in a `_mapping` answer, flattened to
/// dotted paths and sorted. A single value's type is each document's own,
/// so the mapping's declared type is the column's user-facing name only.
#[expect(
    clippy::disallowed_methods,
    reason = "reads named mapping fields; key order is irrelevant"
)]
fn mapping_columns(root: &Value) -> Vec<ColumnInfo> {
    let mut names: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
    if let Some(indices) = root.as_object() {
        for mapping in indices.values() {
            if let Some(properties) = mapping
                .get("mappings")
                .and_then(|mappings| mappings.get("properties"))
                .and_then(Value::as_object)
            {
                flatten("", properties, &mut names);
            }
        }
    }
    names
        .into_iter()
        .map(|(name, es_type)| meta_column(&name, &es_type, false))
        .collect()
}

#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "reads named mapping fields into a sorted set; key order is irrelevant"
)]
fn flatten(
    prefix: &str,
    properties: &serde_json::Map<String, Value>,
    out: &mut std::collections::BTreeSet<(String, String)>,
) {
    for (name, spec) in properties {
        let path = match prefix.is_empty() {
            true => name.clone(),
            false => format!("{prefix}.{name}"),
        };
        let nested = spec.get("properties").and_then(Value::as_object);
        match nested {
            // An `object` or `nested` field is flattened into its leaves.
            Some(children) => flatten(&path, children, out),
            None => {
                let es_type = spec.get("type").and_then(Value::as_str).unwrap_or("object");
                out.insert((path, es_type.to_owned()));
            }
        }
    }
}

/// A path segment in a request URL. Elasticsearch takes a comma, a colon
/// and a slash in an index name, so each is escaped.
fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'*') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build mappings with json!; key order is irrelevant to the assertions"
    )]

    use super::*;

    #[test]
    fn a_mapping_flattens_nested_fields_to_dotted_paths() {
        let root = serde_json::json!({
            "books": { "mappings": { "properties": {
                "title": { "type": "text", "fields": { "raw": { "type": "keyword" } } },
                "price": { "type": "scaled_float" },
                "author": { "properties": {
                    "name": { "type": "keyword" },
                    "born": { "type": "date" }
                } }
            } } }
        });

        let columns = mapping_columns(&root);
        let named: Vec<(&str, &str)> = columns
            .iter()
            .map(|column| (column.name.as_str(), column.column_type.name.as_str()))
            .collect();

        assert_eq!(
            named,
            [
                ("author.born", "date"),
                ("author.name", "keyword"),
                ("price", "scaled_float"),
                ("title", "text"),
            ]
        );
    }

    #[test]
    fn two_indices_behind_a_wildcard_merge_their_fields() {
        let root = serde_json::json!({
            "logs-1": { "mappings": { "properties": { "message": { "type": "text" } } } },
            "logs-2": { "mappings": { "properties": { "level": { "type": "keyword" } } } }
        });

        let names: Vec<String> = mapping_columns(&root).into_iter().map(|column| column.name).collect();

        assert_eq!(names, ["level", "message"]);
    }

    #[test]
    fn an_index_name_is_escaped_for_a_url() {
        assert_eq!(encode("my-index.2024"), "my-index.2024");
        assert_eq!(encode("a,b"), "a%2Cb");
        assert_eq!(encode("logs-*"), "logs-*");
    }

    #[test]
    fn an_import_without_id_is_planned_for_the_server_to_name_the_document() {
        use tablepro_core::Value;
        use tablepro_core::edit::CellInput;
        use tablepro_core::import::{ImportColumn, plan_import};
        use tablepro_core::meta::TableRef;

        use crate::dialect::ElasticsearchDialect;

        let columns = vec![
            ImportColumn {
                info: meta_column(ID_COLUMN, "keyword", true),
                server_filled: false,
            },
            ImportColumn {
                info: meta_column("name", "keyword", false),
                server_filled: false,
            },
        ];
        // The file writes name, not _id; Elasticsearch names the document, so the import is planned, not refused.
        let rows = vec![vec![
            CellInput::Default,
            CellInput::Value(Value::Text("ada".to_owned())),
        ]];
        let plan = plan_import(&ElasticsearchDialect, &TableRef::unqualified("books"), &columns, rows)
            .expect("an import plan, not a refusal");
        assert!(
            plan.batch.steps[0].guard.probe().is_none(),
            "the server names the document, so the row is not probed"
        );
    }
}
