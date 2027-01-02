use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::filter::FilterSet;
use tablepro_storage::document::{load_document_blocking, write_document_blocking};
use tablepro_storage::filter_presets::{FilterPreset, FilterPresetsDocument};
use tablepro_storage::{DocumentProblem, StorageError};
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
// for a connection and database. The file is read once and written whole on each change. One a newer TablePro wrote is
// never written over, and a change that cannot be written is refused and not kept, so the menu never lists a preset
// that is gone after a restart.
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

    // A newer TablePro wrote the file, or it could not be read: it stays as it is and every change is refused.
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
        self.edit(|document| document.save_preset(&scope, schema.as_deref(), &table, preset))?
            .map(FilterPresetRecord::from)
            .ok_or_else(|| StorageError::EmptyName.into())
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
        self.edit(|document| document.rename_preset(&scope, schema.as_deref(), &table, id, &name))
    }

    pub fn delete_preset(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        id: String,
    ) -> Result<bool, CoreError> {
        let id = parse_id(&id)?;
        self.edit(|document| document.delete_preset(&scope, schema.as_deref(), &table, id))
    }

    pub fn set_default_filter(
        &self,
        scope: String,
        schema: Option<String>,
        table: String,
        filter: Option<TableFilterArg>,
    ) -> Result<(), CoreError> {
        let filter = filter.map(FilterSet::from);
        self.edit(|document| document.set_default_filter(&scope, schema.as_deref(), &table, filter))?;
        Ok(())
    }

    // Every scope that starts with `prefix`, as for a deleted connection or a dropped database.
    pub fn forget_scopes(&self, prefix: String) -> Result<(), CoreError> {
        self.apply(|document| document.forget_scopes(|scope| scope.starts_with(&prefix)))
    }

    pub fn forget_schema(&self, scope: String, schema: Option<String>) -> Result<(), CoreError> {
        self.apply(|document| document.forget_schema(&scope, schema.as_deref()))
    }

    pub fn forget_table(&self, scope: String, schema: Option<String>, table: String) -> Result<(), CoreError> {
        self.apply(|document| document.forget_table(&scope, schema.as_deref(), &table))
    }

    pub fn scopes(&self) -> Vec<String> {
        self.document().scopes()
    }

    // For a file or a team's copy that was saved as a connection: what the scopes that start with `from` hold goes under
    // `to`, and stays under `from` too when `keep` says so.
    pub fn carry_scopes(&self, from: String, to: String, keep: bool) -> Result<(), CoreError> {
        self.apply(|document| document.carry_scopes(&from, &to, keep))
    }

    pub fn schemas(&self, scope: String) -> Vec<Option<String>> {
        self.document().schemas(&scope)
    }
}

impl FilterPresetStore {
    fn document(&self) -> std::sync::MutexGuard<'_, FilterPresetsDocument> {
        self.document.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // What the person asked for: written, or refused with the document as it was.
    fn edit<T>(&self, change: impl FnOnce(&mut FilterPresetsDocument) -> T) -> Result<T, CoreError> {
        if let Some(problem) = &self.problem {
            return Err(CoreError::failed(problem.code(), problem.to_string()));
        }
        let mut document = self.document();
        let mut next = document.clone();
        let answer = change(&mut next);
        if next != *document {
            self.write(&next)?;
            *document = next;
        }
        Ok(answer)
    }

    // What follows a dropped table or a connection that was deleted or saved holds in memory even when the write fails,
    // and the next write puts it in the file.
    fn apply(&self, change: impl FnOnce(&mut FilterPresetsDocument) -> bool) -> Result<(), CoreError> {
        let mut document = self.document();
        if !change(&mut document) || self.problem.is_some() {
            return Ok(());
        }
        self.write(&document)
    }

    fn write(&self, document: &FilterPresetsDocument) -> Result<(), CoreError> {
        write_document_blocking(&self.path, document).map_err(|error| {
            tracing::warn!(%error, "filter presets could not be saved");
            error.into()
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
    fn a_change_to_a_newer_versions_file_is_refused_and_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("filter-presets.json");
        let newer = r#"{"version":2,"connections":{"future":{}}}"#;
        std::fs::write(&path, newer).unwrap();
        let store = FilterPresetStore::open(path.display().to_string());
        let scope = || "conn.db".to_owned();
        let table = || "orders".to_owned();
        let preset = sample(&Uuid::from_u128(1).to_string(), "Open", "open");

        assert!(store.is_protected());
        let saved = store.save_preset(scope(), None, table(), preset.clone());
        let chosen = store.set_default_filter(scope(), None, table(), Some(preset.filter));
        store.forget_scopes("future".to_owned()).unwrap();

        assert_eq!(saved.unwrap_err().code(), "storage.document_newer_version");
        assert_eq!(chosen.unwrap_err().code(), "storage.document_newer_version");
        assert!(store.presets(scope(), None, table()).is_empty());
        assert_eq!(store.default_filter(scope(), None, table()), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    #[test]
    fn a_change_that_cannot_be_written_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        let path = folder.join("filter-presets.json").display().to_string();
        let store = FilterPresetStore::open(path);
        let scope = || "conn.db".to_owned();
        let table = || "orders".to_owned();
        let id = Uuid::from_u128(1).to_string();
        let kept = store
            .save_preset(scope(), None, table(), sample(&id, "Open", "open"))
            .unwrap();
        // A file where the folder was refuses every write, on each platform and as root.
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "in the way").unwrap();

        let second = sample(&Uuid::from_u128(2).to_string(), "Closed", "closed");
        assert!(store.save_preset(scope(), None, table(), second).is_err());
        assert!(
            store
                .rename_preset(scope(), None, table(), id.clone(), "Renamed".to_owned())
                .is_err()
        );
        assert!(store.delete_preset(scope(), None, table(), id).is_err());
        assert!(
            store
                .set_default_filter(scope(), None, table(), Some(kept.filter.clone()))
                .is_err()
        );

        assert_eq!(store.presets(scope(), None, table()), [kept]);
        assert_eq!(store.default_filter(scope(), None, table()), None);
    }

    #[test]
    fn a_dropped_table_is_forgotten_even_when_the_file_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        let store = FilterPresetStore::open(folder.join("filter-presets.json").display().to_string());
        let scope = || "conn.db".to_owned();
        let preset = sample(&Uuid::from_u128(1).to_string(), "Open", "open");
        for table in ["orders", "notes"] {
            store
                .save_preset(scope(), None, table.to_owned(), preset.clone())
                .unwrap();
            store
                .set_default_filter(scope(), None, table.to_owned(), Some(preset.filter.clone()))
                .unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
        std::fs::write(&folder, "in the way").unwrap();

        assert!(store.forget_table(scope(), None, "orders".to_owned()).is_err());

        assert!(store.presets(scope(), None, "orders".to_owned()).is_empty());
        assert_eq!(store.default_filter(scope(), None, "orders".to_owned()), None);
        assert_eq!(store.presets(scope(), None, "notes".to_owned()).len(), 1);
    }

    #[test]
    fn a_connection_saved_from_a_file_takes_its_presets_along() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("filter-presets.json").display().to_string();
        let store = FilterPresetStore::open(path.clone());
        let preset = sample(&Uuid::from_u128(1).to_string(), "Open", "open");
        store
            .save_preset("file.main.".to_owned(), None, "orders".to_owned(), preset.clone())
            .unwrap();

        store.carry_scopes("file.".to_owned(), "id.".to_owned(), false).unwrap();

        let reopened = FilterPresetStore::open(path);
        assert_eq!(reopened.scopes(), ["id.main."]);
        assert_eq!(
            reopened.presets("id.main.".to_owned(), None, "orders".to_owned()),
            [preset]
        );
    }

    #[test]
    fn a_preset_needs_a_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilterPresetStore::open(dir.path().join("filter-presets.json").display().to_string());

        let unnamed = store.save_preset(
            "conn.db".to_owned(),
            None,
            "orders".to_owned(),
            sample(&Uuid::from_u128(1).to_string(), "  ", "open"),
        );

        assert_eq!(unnamed.unwrap_err().code(), "storage.empty_name");
    }
}
