use std::collections::HashMap;
use std::sync::Arc;

use tablepro_core::meta::{ObjectInfo, ObjectKind, TableRef};
use tablepro_core::quick_open::{self, QuickOpenItem, QuickOpenKind};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Identity {
    Table(TableRef),
    Query(QueryId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueryId {
    Saved(Uuid),
    Past(i64),
}

#[derive(Debug, Clone)]
pub(super) enum Candidate {
    Table(ObjectInfo),
    SavedQuery { id: Uuid, name: String },
    PastQuery { id: i64, name: String, sql: Arc<str> },
}

impl Candidate {
    pub(super) fn identity(&self) -> Identity {
        match self {
            Self::Table(object) => Identity::Table(TableRef::new(object.schema.clone(), object.name.clone())),
            Self::SavedQuery { id, .. } => Identity::Query(QueryId::Saved(*id)),
            Self::PastQuery { id, .. } => Identity::Query(QueryId::Past(*id)),
        }
    }

    pub(super) fn name(&self) -> &str {
        match self {
            Self::Table(object) => &object.name,
            Self::SavedQuery { name, .. } | Self::PastQuery { name, .. } => name,
        }
    }

    fn item(&self) -> QuickOpenItem {
        match self {
            Self::Table(object) => {
                let schema = object.schema.clone().unwrap_or_default();
                let kind = match object.kind {
                    ObjectKind::View | ObjectKind::MaterializedView => QuickOpenKind::View,
                    _ => QuickOpenKind::Table,
                };
                QuickOpenItem {
                    subtitle: schema.clone(),
                    location: quick_open::location(None, Some(&schema)),
                    ..QuickOpenItem::new(format!("object:{schema}.{}", object.name), &object.name, kind)
                }
            }
            Self::SavedQuery { id, name } => {
                QuickOpenItem::new(format!("savedQuery:{id}"), name, QuickOpenKind::SavedQuery)
            }
            Self::PastQuery { id, name, sql } => QuickOpenItem {
                body: Some(sql.to_string()),
                ..QuickOpenItem::new(format!("history:{id}"), name, QuickOpenKind::History)
            },
        }
    }
}

// The core ranks the rows (core ADR 0095); this keeps what each one opens beside it.
#[derive(Default)]
pub(super) struct SearchIndex {
    candidates: Vec<Candidate>,
    index: quick_open::SearchIndex,
}

impl SearchIndex {
    pub(super) fn new(objects: &[ObjectInfo], queries: Vec<Candidate>) -> Self {
        let candidates: Vec<Candidate> = objects
            .iter()
            .filter(|object| object.kind.is_browsable())
            .cloned()
            .map(Candidate::Table)
            .chain(queries)
            .collect();
        let index = quick_open::SearchIndex::new(candidates.iter().map(Candidate::item).collect());
        Self { candidates, index }
    }

    pub(super) fn search(&self, typed: &str) -> Vec<Candidate> {
        // Nothing here cancels a search: a newer one only drops this one's answer.
        let hits = self
            .index
            .search(typed, None, &HashMap::new(), &|| false)
            .unwrap_or_default();
        hits.into_iter()
            .filter_map(|hit| self.candidates.get(hit.index).cloned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tablepro_core::meta::ObjectKind;

    fn object(schema: &str, name: &str, kind: ObjectKind) -> ObjectInfo {
        ObjectInfo::new(Some(schema.to_owned()), name, kind)
    }

    fn names(index: &SearchIndex, text: &str) -> Vec<String> {
        index
            .search(text)
            .into_iter()
            .map(|candidate| candidate.name().to_owned())
            .collect()
    }

    #[test]
    fn browsable_objects_share_ranking_and_qualified_names() {
        let index = SearchIndex::new(
            &[
                object("public", "orders", ObjectKind::Table),
                object("sales", "orders", ObjectKind::View),
                object("sales", "order_items", ObjectKind::MaterializedView),
                object("sales", "ordered", ObjectKind::Function),
            ],
            vec![],
        );
        assert_eq!(names(&index, "ord"), ["orders", "orders", "order_items"]);
        assert_eq!(names(&index, "sales.orders"), ["orders", "order_items"]);
        assert_eq!(names(&index, "sales.").len(), 2, "a trailing dot lists the schema");
        assert!(names(&index, "zzz").is_empty());
    }

    #[test]
    fn the_cap_applies_after_matching_the_entire_catalog() {
        let objects: Vec<_> = (0..50_000)
            .map(|i| object("main", &format!("table_{i:05}"), ObjectKind::Table))
            .collect();
        let index = SearchIndex::new(&objects, vec![]);
        assert_eq!(index.search("").len(), quick_open::MAX_RESULTS);
        assert_eq!(index.search("table_49999")[0].name(), "table_49999");
    }

    #[test]
    fn a_table_outranks_a_saved_query_of_its_name_and_a_past_query_comes_last() {
        let index = SearchIndex::new(
            &[object("main", "orders", ObjectKind::Table)],
            vec![
                Candidate::PastQuery {
                    id: 3,
                    name: "orders".into(),
                    sql: Arc::from("orders"),
                },
                Candidate::SavedQuery {
                    id: Uuid::from_u128(2),
                    name: "orders".into(),
                },
            ],
        );
        let found = index.search("ord");
        assert!(matches!(found[0], Candidate::Table(_)));
        assert!(matches!(found[1], Candidate::SavedQuery { .. }));
        assert!(matches!(found[2], Candidate::PastQuery { .. }));
    }

    #[test]
    fn equal_saved_queries_keep_a_stable_order() {
        let index = SearchIndex::new(
            &[],
            vec![
                Candidate::SavedQuery {
                    id: Uuid::from_u128(2),
                    name: "orders".into(),
                },
                Candidate::SavedQuery {
                    id: Uuid::from_u128(1),
                    name: "orders".into(),
                },
            ],
        );
        let first = index.search("ord");
        let again = index.search("ord");
        let ids: Vec<Identity> = first.iter().map(Candidate::identity).collect();
        assert_eq!(ids, again.iter().map(Candidate::identity).collect::<Vec<_>>());
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn a_past_query_is_found_by_a_word_past_its_name() {
        let index = SearchIndex::new(
            &[],
            vec![Candidate::PastQuery {
                id: 1,
                name: "SELECT id".into(),
                sql: Arc::from("SELECT id\nFROM invoices"),
            }],
        );
        assert_eq!(names(&index, "invoices"), ["SELECT id"]);
    }
}
