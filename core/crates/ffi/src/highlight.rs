use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::filter::FilterValue;
use tablepro_core::grid::highlight::{HighlightColor, HighlightRule, HighlightTarget};
use tablepro_storage::DocumentProblem;
use tablepro_storage::document::{load_document_blocking, write_document_blocking};
use tablepro_storage::highlight_rules::HighlightRulesDocument;
use uuid::Uuid;

use crate::error::CoreError;
use crate::filter::{FilterOpTag, FilterValueArg};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HighlightColorTag {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HighlightTargetTag {
    Row,
    Cell,
}

// A rule as the core keeps it. `column_occurrence` picks among columns of one name, from 0; `value` is None for the
// null tests.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HighlightRuleRecord {
    pub id: String,
    pub enabled: bool,
    pub column: String,
    pub column_occurrence: u32,
    pub op: FilterOpTag,
    pub value: Option<FilterValueArg>,
    pub case_sensitive: bool,
    pub color: HighlightColorTag,
    pub target: HighlightTargetTag,
}

// A new rule on a column, as the editor adds one: enabled, equals an empty value, yellow, on the row.
#[uniffi::export]
pub fn highlight_rule_new(column: String) -> HighlightRuleRecord {
    HighlightRule::new(column).into()
}

// Whether the rule has what its condition needs, so it can colour anything.
#[uniffi::export]
pub fn highlight_rule_is_valid(rule: HighlightRuleRecord) -> bool {
    rule_of(rule, Uuid::nil()).is_valid()
}

impl From<HighlightRule> for HighlightRuleRecord {
    fn from(rule: HighlightRule) -> Self {
        Self {
            id: rule.id.to_string(),
            enabled: rule.enabled,
            column: rule.column,
            column_occurrence: u32::try_from(rule.column_occurrence).unwrap_or(u32::MAX),
            op: rule.op.into(),
            value: rule.value.map(|value| match value {
                FilterValue::Single(value) => FilterValueArg::Single { value },
                FilterValue::Pair(low, high) => FilterValueArg::Pair { low, high },
                FilterValue::List(values) => FilterValueArg::List { values },
            }),
            case_sensitive: rule.case_sensitive,
            color: rule.color.into(),
            target: rule.target.into(),
        }
    }
}

// What the rule matches never depends on its id, so a rule the app made up an id for still colours.
pub(crate) fn rule_of(record: HighlightRuleRecord, id: Uuid) -> HighlightRule {
    HighlightRule {
        id,
        enabled: record.enabled,
        column: record.column,
        column_occurrence: usize::try_from(record.column_occurrence).unwrap_or(usize::MAX),
        op: record.op.into(),
        value: record.value.map(FilterValue::from),
        case_sensitive: record.case_sensitive,
        color: record.color.into(),
        target: record.target.into(),
    }
}

fn stored_rule(record: HighlightRuleRecord) -> Result<HighlightRule, CoreError> {
    let id = Uuid::parse_str(record.id.trim())
        .map_err(|_| CoreError::failed("highlight.invalid_id", format!("{} is not a rule id", record.id)))?;
    Ok(rule_of(record, id))
}

impl From<HighlightColor> for HighlightColorTag {
    fn from(color: HighlightColor) -> Self {
        match color {
            HighlightColor::Red => Self::Red,
            HighlightColor::Orange => Self::Orange,
            HighlightColor::Yellow => Self::Yellow,
            HighlightColor::Green => Self::Green,
            HighlightColor::Blue => Self::Blue,
            HighlightColor::Purple => Self::Purple,
            HighlightColor::Gray => Self::Gray,
        }
    }
}

impl From<HighlightColorTag> for HighlightColor {
    fn from(color: HighlightColorTag) -> Self {
        match color {
            HighlightColorTag::Red => Self::Red,
            HighlightColorTag::Orange => Self::Orange,
            HighlightColorTag::Yellow => Self::Yellow,
            HighlightColorTag::Green => Self::Green,
            HighlightColorTag::Blue => Self::Blue,
            HighlightColorTag::Purple => Self::Purple,
            HighlightColorTag::Gray => Self::Gray,
        }
    }
}

impl From<HighlightTarget> for HighlightTargetTag {
    fn from(target: HighlightTarget) -> Self {
        match target {
            HighlightTarget::Row => Self::Row,
            HighlightTarget::Cell => Self::Cell,
        }
    }
}

impl From<HighlightTargetTag> for HighlightTarget {
    fn from(target: HighlightTargetTag) -> Self {
        match target {
            HighlightTargetTag::Row => Self::Row,
            HighlightTargetTag::Cell => Self::Cell,
        }
    }
}

// Each table's highlight rules in one file on this device, the document Linux keeps (core ADR 0094). A scope is the
// app's key for a connection and database. The file is read once and written whole on each change; one a newer
// TablePro wrote is never written over.
#[derive(uniffi::Object)]
pub struct HighlightRuleStore {
    path: PathBuf,
    document: Mutex<HighlightRulesDocument>,
    problem: Option<DocumentProblem>,
}

#[uniffi::export]
impl HighlightRuleStore {
    #[uniffi::constructor]
    pub fn open(path: String) -> Arc<Self> {
        let path = PathBuf::from(path);
        let (document, problem) = load_document_blocking(&path);
        Arc::new(Self {
            path,
            document: Mutex::new(document),
            problem,
        })
    }

    // Changes stay in memory and the file as it is, as for a file a newer TablePro wrote.
    pub fn is_protected(&self) -> bool {
        self.problem.is_some()
    }

    pub fn rules(&self, scope: String, schema: Option<String>, table: String) -> Vec<HighlightRuleRecord> {
        self.document()
            .rules(&scope, schema.as_deref(), &table)
            .into_iter()
            .map(HighlightRuleRecord::from)
            .collect()
    }

    // No rules forgets the table. A write that fails keeps the rules in memory and says so.
    pub fn set_rules(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        rules: Vec<HighlightRuleRecord>,
    ) -> Result<(), CoreError> {
        let rules = rules.into_iter().map(stored_rule).collect::<Result<Vec<_>, _>>()?;
        self.change(|document| document.set_rules(&scope, schema.as_deref(), &table, rules))
    }

    // Every scope that starts with `prefix`, as for a deleted connection or a dropped database.
    pub fn forget_scopes(&self, prefix: String) -> Result<(), CoreError> {
        self.change(|document| document.forget_scopes(|scope| scope.starts_with(&prefix)))
    }

    pub fn forget_schema(&self, scope: String, schema: Option<String>) -> Result<(), CoreError> {
        self.change(|document| document.forget_schema(&scope, schema.as_deref()))
    }

    pub fn scopes(&self) -> Vec<String> {
        self.document().scopes()
    }

    // For a file or a team's copy that was saved as a connection: what the scopes that start with `from` hold goes under
    // `to`, and stays under `from` too when `keep` says so.
    pub fn carry_scopes(&self, from: String, to: String, keep: bool) -> Result<(), CoreError> {
        self.change(|document| document.carry_scopes(&from, &to, keep))
    }

    pub fn schemas(&self, scope: String) -> Vec<Option<String>> {
        self.document().schemas(&scope)
    }
}

impl HighlightRuleStore {
    fn document(&self) -> std::sync::MutexGuard<'_, HighlightRulesDocument> {
        self.document.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut HighlightRulesDocument) -> bool) -> Result<(), CoreError> {
        let mut document = self.document();
        if !change(&mut document) || self.problem.is_some() {
            return Ok(());
        }
        write_document_blocking(&self.path, &*document).map_err(|error| {
            tracing::warn!(%error, "highlight rules could not be saved");
            CoreError::failed("highlight.save_failed", error.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::FilterOpTag;

    fn rule(column: &str) -> HighlightRuleRecord {
        HighlightRuleRecord {
            value: Some(FilterValueArg::Single { value: "x".to_owned() }),
            ..highlight_rule_new(column.to_owned())
        }
    }

    #[test]
    fn a_new_rule_needs_its_value_and_round_trips_as_the_core_keeps_it() {
        let blank = highlight_rule_new("status".to_owned());
        assert!(!highlight_rule_is_valid(blank.clone()));
        assert_eq!(blank.op, FilterOpTag::Eq);
        assert_eq!(blank.color, HighlightColorTag::Yellow);
        assert_eq!(blank.target, HighlightTargetTag::Row);
        assert!(highlight_rule_is_valid(rule("status")));
        let null = HighlightRuleRecord {
            op: FilterOpTag::IsNull,
            value: None,
            ..blank
        };
        assert!(highlight_rule_is_valid(null.clone()));

        let id = Uuid::parse_str(&null.id).expect("an id");
        assert_eq!(HighlightRuleRecord::from(rule_of(null.clone(), id)), null);
    }

    #[test]
    fn rules_are_kept_in_the_file_and_forgotten_by_scope_schema_and_table() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("highlight-rules.json").to_string_lossy().into_owned();
        let store = HighlightRuleStore::open(path.clone());
        let kept = rule("status");

        store
            .set_rules(
                "id:a.main".to_owned(),
                Some("s".to_owned()),
                "t".to_owned(),
                vec![kept.clone()],
            )
            .expect("saved");
        store
            .set_rules("id:a.main".to_owned(), None, "u".to_owned(), vec![rule("name")])
            .expect("saved");
        store
            .set_rules("id:b.main".to_owned(), None, "t".to_owned(), vec![rule("name")])
            .expect("saved");

        let again = HighlightRuleStore::open(path);
        assert!(!again.is_protected());
        assert_eq!(
            again.rules("id:a.main".to_owned(), Some("s".to_owned()), "t".to_owned()),
            [kept]
        );
        assert_eq!(again.schemas("id:a.main".to_owned()), [None, Some("s".to_owned())]);
        again
            .set_rules("id:a.main".to_owned(), Some("s".to_owned()), "t".to_owned(), Vec::new())
            .expect("forgotten");
        assert!(
            again
                .rules("id:a.main".to_owned(), Some("s".to_owned()), "t".to_owned())
                .is_empty()
        );
        again.forget_schema("id:a.main".to_owned(), None).expect("forgotten");
        assert!(again.rules("id:a.main".to_owned(), None, "u".to_owned()).is_empty());
        again.forget_scopes("id:b.".to_owned()).expect("forgotten");
        assert!(again.rules("id:b.main".to_owned(), None, "t".to_owned()).is_empty());
    }

    #[test]
    fn a_rule_without_an_id_is_refused_and_a_newer_file_is_never_written() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("highlight-rules.json");
        std::fs::write(&path, r#"{"version": 2, "connections": {}}"#).expect("written");
        let store = HighlightRuleStore::open(path.to_string_lossy().into_owned());

        let refused = store.set_rules(
            "s".to_owned(),
            None,
            "t".to_owned(),
            vec![HighlightRuleRecord {
                id: "not an id".to_owned(),
                ..rule("x")
            }],
        );
        assert_eq!(refused.expect_err("refused").code(), "highlight.invalid_id");

        assert!(store.is_protected());
        store
            .set_rules("s".to_owned(), None, "t".to_owned(), vec![rule("x")])
            .expect("kept in memory");
        assert_eq!(store.rules("s".to_owned(), None, "t".to_owned()).len(), 1);
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            r#"{"version": 2, "connections": {}}"#
        );
    }
}
