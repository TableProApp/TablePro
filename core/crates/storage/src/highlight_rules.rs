use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tablepro_core::grid::highlight::HighlightRule;

use crate::document::VersionedDocument;

// A scope is the app's own key for a connection and database; a table with no schema sits under the empty schema.
// The field keeps the name the Linux app's first file gave it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct HighlightRulesDocument {
    #[serde(default)]
    pub connections: HashMap<String, Schemas>,
}

pub type Schemas = HashMap<String, Tables>;
pub type Tables = HashMap<String, Vec<HighlightRule>>;

impl VersionedDocument for HighlightRulesDocument {
    const KIND: &'static str = "highlight-rules";
    const VERSION: u32 = 1;
}

impl HighlightRulesDocument {
    pub fn rules(&self, scope: &str, schema: Option<&str>, table: &str) -> Vec<HighlightRule> {
        self.connections
            .get(scope)
            .and_then(|schemas| schemas.get(schema.unwrap_or("")))
            .and_then(|tables| tables.get(table))
            .cloned()
            .unwrap_or_default()
    }

    // A schema or scope left empty goes with its last table, so the file never keeps empty maps. True when it changed.
    pub fn set_rules(&mut self, scope: &str, schema: Option<&str>, table: &str, rules: Vec<HighlightRule>) -> bool {
        let schema_key = schema.unwrap_or("");
        if rules.is_empty() {
            let Some(schemas) = self.connections.get_mut(scope) else {
                return false;
            };
            let removed = schemas
                .get_mut(schema_key)
                .is_some_and(|tables| tables.remove(table).is_some());
            if schemas.get(schema_key).is_some_and(HashMap::is_empty) {
                schemas.remove(schema_key);
            }
            if schemas.is_empty() {
                self.connections.remove(scope);
            }
            return removed;
        }
        let slot = self
            .connections
            .entry(scope.to_owned())
            .or_default()
            .entry(schema_key.to_owned())
            .or_default()
            .entry(table.to_owned())
            .or_default();
        if *slot == rules {
            return false;
        }
        *slot = rules;
        true
    }

    // For a deleted connection or a dropped database.
    pub fn forget_scopes(&mut self, gone: impl Fn(&str) -> bool) -> bool {
        let before = self.connections.len();
        self.connections.retain(|scope, _| !gone(scope));
        before != self.connections.len()
    }

    pub fn forget_schema(&mut self, scope: &str, schema: Option<&str>) -> bool {
        let Some(schemas) = self.connections.get_mut(scope) else {
            return false;
        };
        let removed = schemas.remove(schema.unwrap_or("")).is_some();
        if schemas.is_empty() {
            self.connections.remove(scope);
        }
        removed
    }

    // A drop can take tables no tab showed, such as a partitioned table's partitions.
    pub fn keep_tables(&mut self, scope: &str, schema: Option<&str>, keep: impl Fn(&str) -> bool) -> bool {
        let schema_key = schema.unwrap_or("");
        let Some(tables) = self
            .connections
            .get_mut(scope)
            .and_then(|schemas| schemas.get_mut(schema_key))
        else {
            return false;
        };
        let before = tables.len();
        tables.retain(|table, _| keep(table));
        let changed = before != tables.len();
        if tables.is_empty() {
            self.forget_schema(scope, schema);
        }
        changed
    }

    // The empty schema reads as `None`.
    pub fn schemas(&self, scope: &str) -> Vec<Option<String>> {
        let mut schemas: Vec<Option<String>> = self
            .connections
            .get(scope)
            .map(|schemas| {
                schemas
                    .keys()
                    .map(|schema| (!schema.is_empty()).then(|| schema.clone()))
                    .collect()
            })
            .unwrap_or_default();
        schemas.sort();
        schemas
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::filter::{FilterOp, FilterValue};

    use super::*;
    use crate::document::{decode_document, encode_document};

    fn rule(column: &str) -> HighlightRule {
        HighlightRule::new(column)
    }

    #[test]
    fn rules_are_kept_per_scope_schema_and_table() {
        let mut document = HighlightRulesDocument::default();
        let kept = rule("status");

        assert!(document.set_rules("a", Some("public"), "orders", vec![kept.clone()]));
        assert!(!document.set_rules("a", Some("public"), "orders", vec![kept.clone()]));

        assert_eq!(document.rules("a", Some("public"), "orders"), [kept]);
        assert!(document.rules("a", Some("audit"), "orders").is_empty());
        assert!(document.rules("a", Some("public"), "users").is_empty());
        assert!(document.rules("b", Some("public"), "orders").is_empty());
    }

    #[test]
    fn no_rules_removes_the_table_and_the_empty_schema_and_scope() {
        let mut document = HighlightRulesDocument::default();
        document.set_rules("a", None, "orders", vec![rule("status")]);

        assert!(document.set_rules("a", None, "orders", Vec::new()));
        assert!(!document.set_rules("a", None, "orders", Vec::new()));

        assert!(document.connections.is_empty());
    }

    #[test]
    fn a_scope_a_schema_and_missing_tables_can_be_forgotten() {
        let mut document = HighlightRulesDocument::default();
        document.set_rules("a.1", Some("s"), "t", vec![rule("x")]);
        document.set_rules("a.1", Some("s"), "u", vec![rule("x")]);
        document.set_rules("a.1", None, "t", vec![rule("x")]);
        document.set_rules("a.2", Some("s"), "t", vec![rule("x")]);
        document.set_rules("b.1", Some("s"), "t", vec![rule("x")]);

        assert_eq!(document.schemas("a.1"), [None, Some("s".to_owned())]);
        assert!(document.keep_tables("a.1", Some("s"), |table| table == "u"));
        assert!(document.rules("a.1", Some("s"), "t").is_empty());
        assert_eq!(document.rules("a.1", Some("s"), "u").len(), 1);
        assert!(document.forget_schema("a.1", None));
        assert!(document.rules("a.1", None, "t").is_empty());
        assert!(document.forget_scopes(|scope| scope.starts_with("a.")));
        assert_eq!(document.connections.keys().collect::<Vec<_>>(), ["b.1"]);
        assert!(!document.forget_scopes(|scope| scope.starts_with("a.")));
    }

    #[test]
    fn the_linux_apps_first_file_reads_back_as_written() {
        let text = r#"{
            "version": 1,
            "connections": {
                "4f9e0d36-0c8e-4b27-9a4e-6b8f2ad4c5e1": {
                    "public": {
                        "orders": [{
                            "id": "0b3a1f0e-8a43-4c1c-9a8c-3d6c1f7a2b11",
                            "enabled": true,
                            "column": "status",
                            "column_occurrence": 0,
                            "op": "between",
                            "value": {"kind": "pair", "value": ["1", "2"]},
                            "case_sensitive": false,
                            "color": "red",
                            "target": "cell"
                        }]
                    }
                }
            }
        }"#;
        let path = std::path::Path::new("highlight_rules.json");

        let document: HighlightRulesDocument = decode_document(path, text.as_bytes()).expect("decoded");

        let rules = document.rules("4f9e0d36-0c8e-4b27-9a4e-6b8f2ad4c5e1", Some("public"), "orders");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].op, FilterOp::Between);
        assert_eq!(rules[0].value, Some(FilterValue::Pair("1".to_owned(), "2".to_owned())));
        let again: HighlightRulesDocument =
            decode_document(path, &encode_document(&document).expect("encoded")).expect("decoded again");
        assert_eq!(again, document);
    }
}
