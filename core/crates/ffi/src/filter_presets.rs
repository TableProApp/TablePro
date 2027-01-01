use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::filter::FilterSet;
use tablepro_storage::DocumentProblem;
use tablepro_storage::document::{load_document_blocking, write_document_blocking};
use tablepro_storage::filter_presets::{FilterPreset, FilterPresetsDocument};
use uuid::Uuid;

use crate::error::CoreError;
use crate::filter::TableFilterArg;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FilterPresetRecord {
    pub id: String,
    pub name: String,
    pub filter: TableFilterArg,
    pub created_at_ms: i64,
}

impl From<FilterPreset> for FilterPresetRecord {
    fn from(preset: FilterPreset) -> Self {
        Self {
            id: preset.id.to_string(),
            name: preset.name,
            filter: preset.filter.into(),
            created_at_ms: preset.created_at,
        }
    }
}

fn parse_id(value: &str) -> Result<Uuid, CoreError> {
    Uuid::parse_str(value).map_err(|_| CoreError::failed("filter_preset.invalid_id", format!("not a UUID: {value}")))
}

fn stored_preset(record: FilterPresetRecord) -> Result<FilterPreset, CoreError> {
    let id = parse_id(&record.id)?;
    let filter: FilterSet = record.filter.into();
    if filter.is_empty() {
        return Err(CoreError::failed(
            "filter_preset.empty_filter",
            "the filter has no conditions",
        ));
    }
    Ok(FilterPreset {
        id,
        name: record.name,
        filter,
        created_at: record.created_at_ms,
    })
}

// Each table's saved filter presets and optional default filter in one file on this device. A scope is the app's key
// for a connection and database. The file is read once and written whole on each change; one a newer TablePro wrote
// is never written over.
#[derive(uniffi::Object)]
pub struct FilterPresetStore {
    path: PathBuf,
    document: Mutex<FilterPresetsDocument>,
    problem: Option<DocumentProblem>,
}

#[uniffi::export]
impl FilterPresetStore {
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

    pub fn presets(&self, scope: String, schema: Option<String>, table: String) -> Vec<FilterPresetRecord> {
        self.document()
            .presets(&scope, schema.as_deref(), &table)
            .into_iter()
            .map(FilterPresetRecord::from)
            .collect()
    }

    pub fn default_filter(&self, scope: String, schema: Option<String>, table: String) -> Option<TableFilterArg> {
        self.document()
            .default_filter(&scope, schema.as_deref(), &table)
            .map(TableFilterArg::from)
    }

    pub fn save_preset(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        preset: FilterPresetRecord,
    ) -> Result<FilterPresetRecord, CoreError> {
        let preset = stored_preset(preset)?;
        let mut document = self.document();
        let saved = document
            .save_preset(&scope, schema.as_deref(), &table, preset)
            .ok_or_else(|| CoreError::failed("filter_preset.empty_name", "the preset needs a name"))?;
        self.write_if_allowed(&document)?;
        Ok(saved.into())
    }

    pub fn rename_preset(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        id: String,
        name: String,
    ) -> Result<Option<String>, CoreError> {
        let id = parse_id(&id)?;
        let mut document = self.document();
        let renamed = document.rename_preset(&scope, schema.as_deref(), &table, id, &name);
        if renamed.is_some() {
            self.write_if_allowed(&document)?;
        }
        Ok(renamed)
    }

    pub fn delete_preset(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        id: String,
    ) -> Result<bool, CoreError> {
        let id = parse_id(&id)?;
        let mut document = self.document();
        let removed = document.delete_preset(&scope, schema.as_deref(), &table, id);
        if removed {
            self.write_if_allowed(&document)?;
        }
        Ok(removed)
    }

    pub fn set_default_filter(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        filter: Option<TableFilterArg>,
    ) -> Result<(), CoreError> {
        let filter = filter.map(FilterSet::from);
        let mut document = self.document();
        if document.set_default_filter(&scope, schema.as_deref(), &table, filter) {
            self.write_if_allowed(&document)?;
        }
        Ok(())
    }

    pub fn forget_scopes(&self, prefix: String) -> Result<(), CoreError> {
        let mut document = self.document();
        if document.forget_scopes(|scope| scope.starts_with(&prefix)) {
            self.write_if_allowed(&document)?;
        }
        Ok(())
    }

    pub fn forget_schema(&self, scope: String, schema: Option<String>) -> Result<(), CoreError> {
        let mut document = self.document();
        if document.forget_schema(&scope, schema.as_deref()) {
            self.write_if_allowed(&document)?;
        }
        Ok(())
    }

    pub fn keep_tables(&self, scope: String, schema: Option<String>, tables: Vec<String>) -> Result<(), CoreError> {
        let mut document = self.document();
        if document.keep_tables(&scope, schema.as_deref(), |table| {
            tables.iter().any(|kept| kept == table)
        }) {
            self.write_if_allowed(&document)?;
        }
        Ok(())
    }

    pub fn schemas(&self, scope: String) -> Vec<Option<String>> {
        self.document().schemas(&scope)
    }
}

impl FilterPresetStore {
    fn document(&self) -> std::sync::MutexGuard<'_, FilterPresetsDocument> {
        self.document.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_if_allowed(&self, document: &FilterPresetsDocument) -> Result<(), CoreError> {
        if self.problem.is_some() {
            return Ok(());
        }
        write_document_blocking(&self.path, document).map_err(|error| {
            tracing::warn!(%error, "filter presets could not be saved");
            CoreError::failed("filter_preset.save_failed", error.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{CombinatorTag, FilterOpTag, FilterRuleArg, FilterValueArg};

    fn sample(id: &str, name: &str, value: &str) -> FilterPresetRecord {
        FilterPresetRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            filter: TableFilterArg {
                combinator: CombinatorTag::And,
                rules: vec![FilterRuleArg {
                    column: "status".to_owned(),
                    op: FilterOpTag::Eq,
                    value: Some(FilterValueArg::Single {
                        value: value.to_owned(),
                    }),
                }],
                raw_sql: None,
            },
            created_at_ms: 10,
        }
    }

    #[test]
    fn store_persists_presets_and_default_filters_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("filter-presets.json").display().to_string();
        let store = FilterPresetStore::open(path.clone());
        let id = Uuid::from_u128(1).to_string();

        let saved = store
            .save_preset(
                "conn.db".to_owned(),
                Some("public".to_owned()),
                "orders".to_owned(),
                sample(&id, "Open", "open"),
            )
            .unwrap();
        store
            .set_default_filter(
                "conn.db".to_owned(),
                Some("public".to_owned()),
                "orders".to_owned(),
                Some(saved.filter.clone()),
            )
            .unwrap();
        assert_eq!(
            store
                .save_preset(
                    "conn.db".to_owned(),
                    Some("public".to_owned()),
                    "orders".to_owned(),
                    sample(&Uuid::from_u128(2).to_string(), "Open", "new")
                )
                .unwrap()
                .name,
            "Open (2)"
        );

        let reopened = FilterPresetStore::open(path);
        assert_eq!(
            reopened
                .presets("conn.db".to_owned(), Some("public".to_owned()), "orders".to_owned())
                .len(),
            2
        );
        assert_eq!(
            reopened.default_filter("conn.db".to_owned(), Some("public".to_owned()), "orders".to_owned()),
            Some(saved.filter)
        );
        assert!(
            reopened
                .delete_preset("conn.db".to_owned(), Some("public".to_owned()), "orders".to_owned(), id)
                .unwrap()
        );
        assert_eq!(
            reopened
                .save_preset(
                    "conn.db".to_owned(),
                    Some("public".to_owned()),
                    "orders".to_owned(),
                    sample("bad", "x", "y")
                )
                .unwrap_err()
                .code(),
            "filter_preset.invalid_id"
        );
    }

    #[test]
    fn newer_version_file_is_protected_and_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("filter-presets.json");
        let newer = r#"{"version":2,"connections":{"future":{}}}"#;
        std::fs::write(&path, newer).unwrap();

        let store = FilterPresetStore::open(path.display().to_string());
        assert!(store.is_protected());
        let saved = store
            .save_preset(
                "conn.db".to_owned(),
                None,
                "orders".to_owned(),
                sample(&Uuid::from_u128(1).to_string(), "Open", "open"),
            )
            .unwrap();
        assert_eq!(saved.name, "Open");
        assert_eq!(store.presets("conn.db".to_owned(), None, "orders".to_owned()).len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }
}
