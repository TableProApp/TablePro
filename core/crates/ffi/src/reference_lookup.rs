use std::sync::Arc;

use tablepro_session::reference_lookup::{ReferenceLookup, ReferenceLookupError, ReferenceMatches, look_up_references};

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::references::TableKeys;
use crate::results::one_line;
use crate::row_edits::StorageClass;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

// A label is read at a glance, so a long text crosses only as far as a row can show it.
const MAX_LABEL_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForeignKeyLookupColumnInfo {
    pub name: String,
    pub type_name: String,
    pub searchable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForeignKeyLookupRow {
    pub key: String,
    // What `CellEdit::Stored` takes with the key.
    pub storage: StorageClass,
    pub labels: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ForeignKeyLookupResult {
    pub rows: Vec<ForeignKeyLookupRow>,
    pub columns: Vec<ForeignKeyLookupColumnInfo>,
    pub selected_labels: Vec<String>,
    pub accepts_typed_key: bool,
    // What `CellEdit::Stored` takes with the term.
    pub typed_key_storage: StorageClass,
    // False when no column shown can match the term.
    pub term_searched: bool,
    // False when a row whose key is the term can be missing from `rows`. One that is there comes first.
    pub key_checked: bool,
    pub has_more: bool,
    // Rows not listed because no text names their key exactly.
    pub left_out: u32,
}

#[uniffi::export]
impl DatabaseSession {
    pub async fn foreign_key_lookup(
        &self,
        keys: Arc<TableKeys>,
        column: String,
        search_term: String,
        label_columns: Option<Vec<String>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<ForeignKeyLookupResult, CoreError> {
        let target = keys.find_single_column_target(&column).ok_or_else(|| {
            CoreError::failed("ffi.out_of_range", format!("no single-column foreign key on {column}"))
        })?;
        let session = self.session().clone();
        let cancel = token(cancel);
        let lookup = ReferenceLookup {
            table: target.ref_table.into(),
            key: target.ref_column,
            term: search_term,
            labels: label_columns,
        };
        on_runtime(self.tasks(), async move {
            Ok(look_up_references(&session, &lookup, &cancel).await?.into())
        })
        .await
    }
}

impl From<ReferenceMatches> for ForeignKeyLookupResult {
    fn from(found: ReferenceMatches) -> Self {
        Self {
            rows: found
                .rows
                .into_iter()
                .map(|row| ForeignKeyLookupRow {
                    key: row.key,
                    storage: StorageClass::of(&row.value),
                    labels: row
                        .labels
                        .into_iter()
                        .map(|label| label.map(|label| one_line(&label, MAX_LABEL_CHARS)))
                        .collect(),
                })
                .collect(),
            columns: found
                .columns
                .into_iter()
                .map(|column| ForeignKeyLookupColumnInfo {
                    name: column.name,
                    type_name: column.type_name,
                    searchable: column.searchable,
                })
                .collect(),
            selected_labels: found.labels,
            accepts_typed_key: found.typed_key.is_some(),
            typed_key_storage: found
                .typed_key
                .as_ref()
                .map_or(StorageClass::Declared, StorageClass::of),
            term_searched: found.term_searched,
            key_checked: found.key_checked,
            has_more: found.has_more,
            left_out: u32::try_from(found.left_out).unwrap_or(u32::MAX),
        }
    }
}

impl From<ReferenceLookupError> for CoreError {
    fn from(error: ReferenceLookupError) -> Self {
        match error {
            ReferenceLookupError::Operation(error) => error.into(),
            missing @ ReferenceLookupError::MissingKeyColumn { .. } => {
                Self::failed(missing.code(), missing.to_string())
            }
        }
    }
}
