use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("{}: {source}", .path.display())]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("could not write {}: {source}", .path.display())]
    Write {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("could not set permissions on {}: {source}", .path.display())]
    Permissions {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("schema error: {0}")]
    Schema(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("history not initialised")]
    NotInitialised,

    #[error("query exceeds {limit} bytes (got {got})")]
    TooLarge { got: usize, limit: usize },

    #[error("not found")]
    NotFound,

    #[error("a name is required")]
    EmptyName,

    #[error("another saved query of the connection has that name")]
    NameTaken,

    #[error("another tag has that name")]
    TagNameTaken,

    #[error("another saved query of the connection has that keyword")]
    KeywordTaken,

    #[error("a keyword is one word of at most {max} characters, with no spaces")]
    KeywordInvalid { max: usize },

    #[error("the folder name contains a control character")]
    FolderNameInvalid,

    #[error("another folder in the same place has that name")]
    FolderNameTaken,

    #[error("the folder {id} cannot move inside itself")]
    FolderCycle { id: uuid::Uuid },

    #[error("export encoding failed: {0}")]
    Encode(#[from] tablepro_core::export::RenderError),

    #[error("the query history was created by a newer version of TablePro (schema {version})")]
    HistoryNewerThanApp { version: i64 },

    #[error("could not migrate the query history: {0}")]
    HistoryMigration(#[source] sqlx::migrate::MigrateError),

    #[error("the saved queries were written by a newer version of TablePro (schema {version})")]
    SavedQueriesNewerThanApp { version: i64 },

    #[error("could not migrate the saved queries: {0}")]
    SavedQueriesMigration(#[source] sqlx::migrate::MigrateError),

    #[error("{0}")]
    DocumentUnavailable(#[source] crate::document_problem::DocumentProblem),

    #[error("{} is not valid UTF-8 from byte {offset}", .path.display())]
    DraftNotUtf8 { path: std::path::PathBuf, offset: usize },

    #[error("the saved connections changed after the import was previewed")]
    ImportOutdated,

    #[error("no saved connection has the id {id}")]
    ConnectionNotFound { id: uuid::Uuid },

    #[error("the saved connection {id} no longer opens the file its access was chosen for")]
    ConnectionFileMoved { id: uuid::Uuid },

    #[error("the saved connection {id} signs in with IAM on the Mac, which takes an encrypted connection")]
    IamNeedsTls { id: uuid::Uuid },

    #[error("no group has the id {id}")]
    GroupNotFound { id: uuid::Uuid },

    #[error("a group with the id {id} already exists")]
    GroupExists { id: uuid::Uuid },

    #[error("another group in the same place is named {name}")]
    GroupNameTaken { name: String },

    #[error("the group {id} cannot move inside itself")]
    GroupCycle { id: uuid::Uuid },

    #[error("groups nest at most {max} levels deep")]
    GroupTooDeep { max: usize },

    #[error("no project has the id {id}")]
    ProjectNotFound { id: uuid::Uuid },

    #[error("a project with the id {id} already exists")]
    ProjectExists { id: uuid::Uuid },

    #[error("another project is named {name}")]
    ProjectNameTaken { name: String },

    #[error("the connection {id} is in a group, which decides its project")]
    ConnectionGrouped { id: uuid::Uuid },

    #[error("the group {id} is inside another group, which decides its project")]
    GroupNotTopLevel { id: uuid::Uuid },

    #[error("{} belongs to another account", .path.display())]
    StoreOwnerMismatch { path: std::path::PathBuf },

    // A delete of the account's data was cut off: nothing reads it until a delete finishes.
    #[error("{} waits for its delete", .path.display())]
    DeletePending { path: std::path::PathBuf },

    #[error("the library names {id} twice")]
    RepeatedId { id: uuid::Uuid },

    #[error("the connections file changed since the host last checked it")]
    LibraryChanged,
}

impl StorageError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "storage.io",
            Self::Write { .. } => "storage.write",
            Self::Permissions { .. } => "storage.permissions",
            Self::Serde(..) => "storage.serde",
            Self::Schema(..) => "storage.schema",
            Self::Database(..) => "storage.database",
            Self::NotInitialised => "storage.not_initialised",
            Self::TooLarge { .. } => "storage.too_large",
            Self::NotFound => "storage.not_found",
            Self::EmptyName => "storage.empty_name",
            Self::NameTaken => "storage.name_taken",
            Self::TagNameTaken => "storage.tag_name_taken",
            Self::KeywordTaken => "storage.keyword_taken",
            Self::KeywordInvalid { .. } => "storage.keyword_invalid",
            Self::FolderNameInvalid => "storage.folder_name_invalid",
            Self::FolderNameTaken => "storage.folder_name_taken",
            Self::FolderCycle { .. } => "storage.folder_cycle",
            Self::Encode(..) => "storage.encode",
            Self::HistoryNewerThanApp { .. } => "storage.history_newer_than_app",
            Self::HistoryMigration(..) => "storage.history_migration",
            Self::SavedQueriesNewerThanApp { .. } => "storage.saved_queries_newer_than_app",
            Self::SavedQueriesMigration(..) => "storage.saved_queries_migration",
            Self::DocumentUnavailable(problem) => problem.code(),
            Self::DraftNotUtf8 { .. } => "storage.draft_not_utf8",
            Self::ImportOutdated => "storage.import_outdated",
            Self::ConnectionNotFound { .. } => "storage.connection_not_found",
            Self::ConnectionFileMoved { .. } => "storage.connection_file_moved",
            Self::IamNeedsTls { .. } => "storage.iam_needs_tls",
            Self::GroupNotFound { .. } => "storage.group_not_found",
            Self::GroupExists { .. } => "storage.group_exists",
            Self::GroupNameTaken { .. } => "storage.group_name_taken",
            Self::GroupCycle { .. } => "storage.group_cycle",
            Self::GroupTooDeep { .. } => "storage.group_too_deep",
            Self::ProjectNotFound { .. } => "storage.project_not_found",
            Self::ProjectExists { .. } => "storage.project_exists",
            Self::ProjectNameTaken { .. } => "storage.project_name_taken",
            Self::ConnectionGrouped { .. } => "storage.connection_grouped",
            Self::GroupNotTopLevel { .. } => "storage.group_not_top_level",
            Self::StoreOwnerMismatch { .. } => "storage.store_owner_mismatch",
            Self::DeletePending { .. } => "storage.delete_pending",
            Self::RepeatedId { .. } => "storage.repeated_id",
            Self::LibraryChanged => "storage.library_changed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_names_its_variant_with_a_code_that_does_not_change() {
        assert_eq!(StorageError::NotFound.code(), "storage.not_found");
        assert_eq!(
            StorageError::HistoryNewerThanApp { version: 9 }.code(),
            "storage.history_newer_than_app"
        );
        assert_eq!(crate::CredentialError::Cancelled.code(), "credential.cancelled");
    }

    #[test]
    fn each_library_error_has_a_code_of_its_own() {
        let id = uuid::Uuid::nil();
        let codes = [
            StorageError::ConnectionNotFound { id }.code(),
            StorageError::ConnectionFileMoved { id }.code(),
            StorageError::IamNeedsTls { id }.code(),
            StorageError::GroupNotFound { id }.code(),
            StorageError::GroupExists { id }.code(),
            StorageError::GroupNameTaken {
                name: "Work".to_owned(),
            }
            .code(),
            StorageError::GroupCycle { id }.code(),
            StorageError::GroupTooDeep { max: 3 }.code(),
            StorageError::ProjectNotFound { id }.code(),
            StorageError::ProjectExists { id }.code(),
            StorageError::ProjectNameTaken {
                name: "Acme".to_owned(),
            }
            .code(),
            StorageError::ConnectionGrouped { id }.code(),
            StorageError::GroupNotTopLevel { id }.code(),
            StorageError::RepeatedId { id }.code(),
            StorageError::LibraryChanged.code(),
        ];

        assert_eq!(
            codes,
            [
                "storage.connection_not_found",
                "storage.connection_file_moved",
                "storage.iam_needs_tls",
                "storage.group_not_found",
                "storage.group_exists",
                "storage.group_name_taken",
                "storage.group_cycle",
                "storage.group_too_deep",
                "storage.project_not_found",
                "storage.project_exists",
                "storage.project_name_taken",
                "storage.connection_grouped",
                "storage.group_not_top_level",
                "storage.repeated_id",
                "storage.library_changed",
            ]
        );
    }
}
