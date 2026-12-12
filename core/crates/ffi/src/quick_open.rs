use std::collections::HashMap;
use std::sync::Arc;

use tablepro_core::quick_open::{
    Cancelled, Group, GroupHeader, Hit, MAX_RESULTS, QuickOpenItem, QuickOpenKind, SearchIndex,
};

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum QuickOpenKindTag {
    Table,
    View,
    SystemTable,
    Database,
    Schema,
    Procedure,
    Function,
    Trigger,
    Type,
    SavedQuery,
    History,
    Connection,
    Command,
}

// One row a palette offers. `key` names it across openings for the recent picks; `keyword` matches as the name and
// `subtitle` and `body` lower, `body` never shown; `location` is where it lives, outermost first, for a `schema.name`
// search; a `foreign` row is another connection's and borrows none of this one's recent picks.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QuickOpenItemArg {
    pub key: String,
    pub name: String,
    pub kind: QuickOpenKindTag,
    pub subtitle: String,
    pub keyword: Option<String>,
    pub body: Option<String>,
    pub location: Vec<String>,
    pub open_in_tab: bool,
    pub outside_browsed_schema: bool,
    pub foreign: bool,
}

// `index` is the row's position in the items the index was built from; `matched` the grapheme positions of its name
// the search matched, empty when the match was elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuickOpenHit {
    pub index: u32,
    pub matched: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum QuickOpenHeaderTag {
    Recent,
    Section { kind: QuickOpenKindTag },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuickOpenGroupInfo {
    pub header: QuickOpenHeaderTag,
    pub items: Vec<u32>,
}

// The rows one palette opening offers, split and folded once, so each keystroke only ranks them (core ADR 0095).
#[derive(uniffi::Object)]
pub struct QuickOpenIndex {
    index: SearchIndex,
}

#[uniffi::export]
impl QuickOpenIndex {
    #[uniffi::constructor]
    pub fn new(items: Vec<QuickOpenItemArg>) -> Arc<Self> {
        Arc::new(Self {
            index: SearchIndex::new(items.into_iter().map(QuickOpenItem::from).collect()),
        })
    }

    pub fn len(&self) -> u32 {
        position(self.index.len())
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    // The rows `text` matches among `kinds` (every kind for None), best first. `frecency` scores the person's recent
    // picks by key. Empty text lists every row by name.
    pub fn search(
        &self,
        text: String,
        kinds: Option<Vec<QuickOpenKindTag>>,
        frecency: HashMap<String, f64>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<QuickOpenHit>, CoreError> {
        let cancel = token(cancel);
        let kinds = kinds.map(|kinds| kinds.into_iter().map(QuickOpenKind::from).collect::<Vec<_>>());
        let hits = self
            .index
            .search(&text, kinds.as_deref(), &frecency, &|| cancel.is_cancelled())
            .map_err(cancelled)?;
        Ok(hits.into_iter().map(QuickOpenHit::from).collect())
    }

    // What a palette lists before anything is typed: the `recent` keys, newest first, then for a scope narrower than
    // every kind a section per kind.
    pub fn browse(
        &self,
        kinds: Option<Vec<QuickOpenKindTag>>,
        recent: Vec<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<QuickOpenGroupInfo>, CoreError> {
        let cancel = token(cancel);
        let kinds = kinds.map(|kinds| kinds.into_iter().map(QuickOpenKind::from).collect::<Vec<_>>());
        let groups = self
            .index
            .browse(kinds.as_deref(), &recent, &|| cancel.is_cancelled())
            .map_err(cancelled)?;
        Ok(groups.into_iter().map(QuickOpenGroupInfo::from).collect())
    }
}

// The most rows a search or one browsed section lists, and so the most past queries worth reading for one.
#[uniffi::export]
pub fn quick_open_max_results() -> u32 {
    position(MAX_RESULTS)
}

impl std::fmt::Debug for QuickOpenIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuickOpenIndex")
            .field("rows", &self.index.len())
            .finish_non_exhaustive()
    }
}

fn cancelled(_: Cancelled) -> CoreError {
    CoreError::Cancelled
}

fn position(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

impl From<QuickOpenItemArg> for QuickOpenItem {
    fn from(item: QuickOpenItemArg) -> Self {
        Self {
            key: item.key,
            name: item.name,
            kind: item.kind.into(),
            subtitle: item.subtitle,
            keyword: item.keyword,
            body: item.body,
            location: item.location,
            open_in_tab: item.open_in_tab,
            outside_browsed_schema: item.outside_browsed_schema,
            foreign: item.foreign,
        }
    }
}

impl From<Hit> for QuickOpenHit {
    fn from(hit: Hit) -> Self {
        Self {
            index: position(hit.index),
            matched: hit.matched.into_iter().map(position).collect(),
        }
    }
}

impl From<Group> for QuickOpenGroupInfo {
    fn from(group: Group) -> Self {
        Self {
            header: match group.header {
                GroupHeader::Recent => QuickOpenHeaderTag::Recent,
                GroupHeader::Section(kind) => QuickOpenHeaderTag::Section { kind: kind.into() },
            },
            items: group.items.into_iter().map(position).collect(),
        }
    }
}

impl From<QuickOpenKindTag> for QuickOpenKind {
    fn from(kind: QuickOpenKindTag) -> Self {
        match kind {
            QuickOpenKindTag::Table => Self::Table,
            QuickOpenKindTag::View => Self::View,
            QuickOpenKindTag::SystemTable => Self::SystemTable,
            QuickOpenKindTag::Database => Self::Database,
            QuickOpenKindTag::Schema => Self::Schema,
            QuickOpenKindTag::Procedure => Self::Procedure,
            QuickOpenKindTag::Function => Self::Function,
            QuickOpenKindTag::Trigger => Self::Trigger,
            QuickOpenKindTag::Type => Self::Type,
            QuickOpenKindTag::SavedQuery => Self::SavedQuery,
            QuickOpenKindTag::History => Self::History,
            QuickOpenKindTag::Connection => Self::Connection,
            QuickOpenKindTag::Command => Self::Command,
        }
    }
}

impl From<QuickOpenKind> for QuickOpenKindTag {
    fn from(kind: QuickOpenKind) -> Self {
        match kind {
            QuickOpenKind::Table => Self::Table,
            QuickOpenKind::View => Self::View,
            QuickOpenKind::SystemTable => Self::SystemTable,
            QuickOpenKind::Database => Self::Database,
            QuickOpenKind::Schema => Self::Schema,
            QuickOpenKind::Procedure => Self::Procedure,
            QuickOpenKind::Function => Self::Function,
            QuickOpenKind::Trigger => Self::Trigger,
            QuickOpenKind::Type => Self::Type,
            QuickOpenKind::SavedQuery => Self::SavedQuery,
            QuickOpenKind::History => Self::History,
            QuickOpenKind::Connection => Self::Connection,
            QuickOpenKind::Command => Self::Command,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, name: &str, kind: QuickOpenKindTag) -> QuickOpenItemArg {
        QuickOpenItemArg {
            key: key.to_owned(),
            name: name.to_owned(),
            kind,
            subtitle: String::new(),
            keyword: None,
            body: None,
            location: Vec::new(),
            open_in_tab: false,
            outside_browsed_schema: false,
            foreign: false,
        }
    }

    #[test]
    fn a_search_names_rows_by_their_position_and_matched_letters() {
        let index = QuickOpenIndex::new(vec![
            item("t:orders", "orders", QuickOpenKindTag::Table),
            item("h:1", "SELECT * FROM users", QuickOpenKindTag::History),
            item("t:users", "users", QuickOpenKindTag::Table),
        ]);

        let hits = index
            .search("users".to_owned(), None, HashMap::new(), None)
            .expect("a search");

        assert_eq!(
            hits[0],
            QuickOpenHit {
                index: 2,
                matched: vec![0, 1, 2, 3, 4]
            }
        );
        assert_eq!(hits[1].index, 1);
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn browsing_a_scope_lists_recent_rows_then_a_section_per_kind() {
        let index = QuickOpenIndex::new(vec![
            item("s:1", "Monthly", QuickOpenKindTag::SavedQuery),
            item("h:1", "SELECT 1", QuickOpenKindTag::History),
            item("t:orders", "orders", QuickOpenKindTag::Table),
        ]);

        let groups = index
            .browse(
                Some(vec![QuickOpenKindTag::SavedQuery, QuickOpenKindTag::History]),
                vec!["h:1".to_owned()],
                None,
            )
            .expect("a browse");

        assert_eq!(
            groups,
            [
                QuickOpenGroupInfo {
                    header: QuickOpenHeaderTag::Recent,
                    items: vec![1]
                },
                QuickOpenGroupInfo {
                    header: QuickOpenHeaderTag::Section {
                        kind: QuickOpenKindTag::SavedQuery
                    },
                    items: vec![0]
                },
            ]
        );
    }

    #[test]
    fn a_cancelled_search_says_so() {
        let index = QuickOpenIndex::new(vec![item("t:orders", "orders", QuickOpenKindTag::Table)]);
        let cancel = CancelToken::new();
        cancel.cancel();

        let searched = index.search("ord".to_owned(), None, HashMap::new(), Some(cancel.clone()));
        let browsed = index.browse(None, Vec::new(), Some(cancel));

        assert!(matches!(searched, Err(CoreError::Cancelled)));
        assert!(matches!(browsed, Err(CoreError::Cancelled)));
    }
}
