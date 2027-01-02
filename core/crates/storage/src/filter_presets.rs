use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tablepro_core::filter::FilterSet;
use uuid::Uuid;

use crate::document::VersionedDocument;
use crate::name_rules::{free_name, shown};
use crate::table_scopes;

// A scope is the app's own key for a connection and database; a table with no schema sits under the empty schema.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterPresetsDocument {
    #[serde(default)]
    pub connections: HashMap<String, Schemas>,
}

pub type Schemas = HashMap<String, Tables>;
pub type Tables = HashMap<String, TableFilterPresets>;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableFilterPresets {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<FilterPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_filter: Option<FilterSet>,
}

impl TableFilterPresets {
    pub fn is_empty(&self) -> bool {
        self.presets.is_empty() && self.default_filter.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterPreset {
    pub id: Uuid,
    pub name: String,
    pub filter: FilterSet,
    // Unix time in milliseconds, newest first in lists.
    #[serde(default)]
    pub created_at: i64,
}

impl VersionedDocument for FilterPresetsDocument {
    const KIND: &'static str = "filter-presets";
    const VERSION: u32 = 1;
}

impl FilterPresetsDocument {
    pub fn table(&self, scope: &str, schema: Option<&str>, table: &str) -> TableFilterPresets {
        self.connections
            .get(scope)
            .and_then(|schemas| schemas.get(schema.unwrap_or("")))
            .and_then(|tables| tables.get(table))
            .cloned()
            .unwrap_or_default()
    }

    pub fn presets(&self, scope: &str, schema: Option<&str>, table: &str) -> Vec<FilterPreset> {
        let mut presets = self.table(scope, schema, table).presets;
        presets.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| left.name.cmp(&right.name))
        });
        presets
    }

    pub fn default_filter(&self, scope: &str, schema: Option<&str>, table: &str) -> Option<FilterSet> {
        self.connections
            .get(scope)
            .and_then(|schemas| schemas.get(schema.unwrap_or("")))
            .and_then(|tables| tables.get(table))
            .and_then(|entry| entry.default_filter.clone())
    }

    // Updates an existing preset with the same id, or inserts a new one with a name no other has in any case
    // (`Name (2)`, ...).
    // Returns the saved preset, or None when the cleaned name is empty or the filter is empty.
    pub fn save_preset(
        &mut self,
        scope: &str,
        schema: Option<&str>,
        table: &str,
        preset: FilterPreset,
    ) -> Option<FilterPreset> {
        let cleaned = shown(&preset.name);
        if cleaned.is_empty() || preset.filter.is_empty() {
            return None;
        }
        let schema_key = schema.unwrap_or("");
        let entry = self
            .connections
            .entry(scope.to_owned())
            .or_default()
            .entry(schema_key.to_owned())
            .or_default()
            .entry(table.to_owned())
            .or_default();
        let taken: HashSet<String> = entry
            .presets
            .iter()
            .filter(|existing| existing.id != preset.id)
            .map(|existing| existing.name.to_lowercase())
            .collect();
        let name = if taken.contains(&cleaned.to_lowercase()) {
            free_name(&cleaned, |candidate| taken.contains(&candidate.to_lowercase()))
        } else {
            cleaned
        };
        let saved = FilterPreset { name, ..preset };
        if let Some(existing) = entry.presets.iter_mut().find(|existing| existing.id == saved.id) {
            *existing = saved.clone();
        } else {
            entry.presets.push(saved.clone());
        }
        Some(saved)
    }

    pub fn rename_preset(
        &mut self,
        scope: &str,
        schema: Option<&str>,
        table: &str,
        id: Uuid,
        name: &str,
    ) -> Option<String> {
        let cleaned = shown(name);
        if cleaned.is_empty() {
            return None;
        }
        let entry = self
            .connections
            .get_mut(scope)
            .and_then(|schemas| schemas.get_mut(schema.unwrap_or("")))
            .and_then(|tables| tables.get_mut(table))?;
        if !entry.presets.iter().any(|existing| existing.id == id) {
            return None;
        }
        let taken: HashSet<String> = entry
            .presets
            .iter()
            .filter(|existing| existing.id != id)
            .map(|existing| existing.name.to_lowercase())
            .collect();
        let next = if taken.contains(&cleaned.to_lowercase()) {
            free_name(&cleaned, |candidate| taken.contains(&candidate.to_lowercase()))
        } else {
            cleaned
        };
        if let Some(existing) = entry.presets.iter_mut().find(|existing| existing.id == id) {
            if existing.name == next {
                return Some(next);
            }
            existing.name = next.clone();
        }
        Some(next)
    }

    pub fn delete_preset(&mut self, scope: &str, schema: Option<&str>, table: &str, id: Uuid) -> bool {
        let schema_key = schema.unwrap_or("");
        let Some(schemas) = self.connections.get_mut(scope) else {
            return false;
        };
        let Some(tables) = schemas.get_mut(schema_key) else {
            return false;
        };
        let Some(entry) = tables.get_mut(table) else {
            return false;
        };
        let before = entry.presets.len();
        entry.presets.retain(|preset| preset.id != id);
        let removed = entry.presets.len() != before;
        if entry.is_empty() {
            tables.remove(table);
        }
        self.prune(scope, schema_key);
        removed
    }

    // An empty filter clears the default. Returns true iff the stored document changed.
    pub fn set_default_filter(
        &mut self,
        scope: &str,
        schema: Option<&str>,
        table: &str,
        filter: Option<FilterSet>,
    ) -> bool {
        let normalized = filter.filter(|set| !set.is_empty());
        let schema_key = schema.unwrap_or("");
        if normalized.is_none() {
            let Some(schemas) = self.connections.get_mut(scope) else {
                return false;
            };
            let Some(tables) = schemas.get_mut(schema_key) else {
                return false;
            };
            let Some(entry) = tables.get_mut(table) else {
                return false;
            };
            let changed = entry.default_filter.take().is_some();
            if entry.is_empty() {
                tables.remove(table);
            }
            self.prune(scope, schema_key);
            return changed;
        }
        let entry = self
            .connections
            .entry(scope.to_owned())
            .or_default()
            .entry(schema_key.to_owned())
            .or_default()
            .entry(table.to_owned())
            .or_default();
        if entry.default_filter == normalized {
            return false;
        }
        entry.default_filter = normalized;
        true
    }

    pub fn scopes(&self) -> Vec<String> {
        table_scopes::scopes(&self.connections)
    }

    // For a connection that goes on under another key.
    pub fn carry_scopes(&mut self, from: &str, to: &str, keep: bool) -> bool {
        table_scopes::carry(&mut self.connections, from, to, keep)
    }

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

    // A dropped table's presets and its default.
    pub fn forget_table(&mut self, scope: &str, schema: Option<&str>, table: &str) -> bool {
        let schema_key = schema.unwrap_or("");
        let removed = self
            .connections
            .get_mut(scope)
            .and_then(|schemas| schemas.get_mut(schema_key))
            .is_some_and(|tables| tables.remove(table).is_some());
        self.prune(scope, schema_key);
        removed
    }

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

    fn prune(&mut self, scope: &str, schema_key: &str) {
        let Some(schemas) = self.connections.get_mut(scope) else {
            return;
        };
        if schemas.get(schema_key).is_some_and(HashMap::is_empty) {
            schemas.remove(schema_key);
        }
        if schemas.is_empty() {
            self.connections.remove(scope);
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::filter::{Combinator, FilterOp, FilterRule, FilterValue};

    use super::*;
    use crate::document::{decode_document, encode_document};

    fn filter(value: &str) -> FilterSet {
        FilterSet {
            combinator: Combinator::And,
            rules: vec![FilterRule {
                column: "status".to_owned(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Single(value.to_owned())),
            }],
            extra_sql: None,
        }
    }

    #[test]
    fn presets_keep_unique_names_and_sort_newest_first() {
        let mut document = FilterPresetsDocument::default();
        let first = FilterPreset {
            id: Uuid::from_u128(1),
            name: "Active".to_owned(),
            filter: filter("open"),
            created_at: 100,
        };
        let duplicate = FilterPreset {
            id: Uuid::from_u128(2),
            name: "  active  ".to_owned(),
            filter: filter("pending"),
            created_at: 200,
        };

        let saved_first = document
            .save_preset("conn.db", Some("public"), "orders", first)
            .unwrap();
        let saved_second = document
            .save_preset("conn.db", Some("public"), "orders", duplicate)
            .unwrap();

        assert_eq!(saved_first.name, "Active");
        assert_eq!(saved_second.name, "active (2)");
        let listed = document.presets("conn.db", Some("public"), "orders");
        assert_eq!(
            listed.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(),
            ["active (2)", "Active"]
        );
        assert!(
            document
                .save_preset(
                    "conn.db",
                    Some("public"),
                    "orders",
                    FilterPreset {
                        id: Uuid::from_u128(3),
                        name: "   ".to_owned(),
                        filter: filter("x"),
                        created_at: 300,
                    },
                )
                .is_none()
        );
        assert!(
            document
                .save_preset(
                    "conn.db",
                    Some("public"),
                    "orders",
                    FilterPreset {
                        id: Uuid::from_u128(4),
                        name: "Empty".to_owned(),
                        filter: FilterSet::default(),
                        created_at: 400,
                    },
                )
                .is_none()
        );
    }

    #[test]
    fn renaming_deleting_and_default_filters_prune_empty_entries() {
        let mut document = FilterPresetsDocument::default();
        let id_one = Uuid::from_u128(1);
        let id_two = Uuid::from_u128(2);
        document.save_preset(
            "a",
            None,
            "orders",
            FilterPreset {
                id: id_one,
                name: "Open".to_owned(),
                filter: filter("open"),
                created_at: 1,
            },
        );
        document.save_preset(
            "a",
            None,
            "orders",
            FilterPreset {
                id: id_two,
                name: "Closed".to_owned(),
                filter: filter("closed"),
                created_at: 2,
            },
        );

        assert_eq!(
            document.rename_preset("a", None, "orders", id_two, "Open").as_deref(),
            Some("Open (2)")
        );
        assert_eq!(
            document.rename_preset("a", None, "orders", id_two, "OPEN").as_deref(),
            Some("OPEN (2)")
        );
        assert!(document.set_default_filter("a", None, "orders", Some(filter("open"))));
        assert!(!document.set_default_filter("a", None, "orders", Some(filter("open"))));
        assert!(document.delete_preset("a", None, "orders", id_one));
        assert!(document.delete_preset("a", None, "orders", id_two));
        // Default keeps the entry alive until cleared too.
        assert_eq!(document.default_filter("a", None, "orders"), Some(filter("open")));
        assert!(document.set_default_filter("a", None, "orders", Some(FilterSet::default())));
        assert!(document.connections.is_empty());
    }

    #[test]
    fn document_round_trips_and_forgets_scopes_schemas_and_tables() {
        let mut document = FilterPresetsDocument::default();
        document.save_preset(
            "a.1",
            Some("public"),
            "orders",
            FilterPreset {
                id: Uuid::from_u128(9),
                name: "Recent".to_owned(),
                filter: filter("recent"),
                created_at: 42,
            },
        );
        document.set_default_filter("a.1", None, "notes", Some(filter("active")));
        document.set_default_filter("a.2", Some("public"), "items", Some(filter("live")));
        document.set_default_filter("b.1", Some("public"), "users", Some(filter("ok")));

        let path = std::path::Path::new("filter_presets.json");
        let encoded = encode_document(&document).expect("encoded");
        let decoded: FilterPresetsDocument = decode_document(path, &encoded).expect("decoded");
        assert_eq!(decoded, document);

        assert_eq!(document.schemas("a.1"), [None, Some("public".to_owned())]);
        assert!(!document.forget_table("a.1", Some("public"), "other"));
        assert!(document.forget_table("a.1", Some("public"), "orders"));
        assert!(document.presets("a.1", Some("public"), "orders").is_empty());
        assert!(document.forget_schema("a.1", None));
        assert!(document.forget_scopes(|scope| scope.starts_with("a.")));
        assert_eq!(document.connections.keys().collect::<Vec<_>>(), ["b.1"]);
    }
}
