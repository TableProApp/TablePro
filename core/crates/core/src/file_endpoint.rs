use std::path::{Path, PathBuf};

use crate::{ConfigError, FileKey, FileOpenMode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEndpoint {
    path: PathBuf,
    mode: FileOpenMode,
    // A view, trigger or default in a file is SQL its author wrote, so an engine inside this process reaches no other
    // file unless the connection allows it.
    allows_file_access: bool,
    key: Option<FileKey>,
}

impl FileEndpoint {
    pub fn open_existing(path: PathBuf) -> Result<Self, ConfigError> {
        Self::with_mode(path, FileOpenMode::OpenExisting)
    }

    pub fn create_new(path: PathBuf) -> Result<Self, ConfigError> {
        Self::with_mode(path, FileOpenMode::CreateNew)
    }

    pub fn replace(path: PathBuf) -> Result<Self, ConfigError> {
        Self::with_mode(path, FileOpenMode::Replace)
    }

    fn with_mode(path: PathBuf, mode: FileOpenMode) -> Result<Self, ConfigError> {
        if !path.is_absolute() {
            return Err(ConfigError::RelativePath);
        }
        Ok(Self {
            path,
            mode,
            allows_file_access: false,
            key: None,
        })
    }

    pub fn allowing_file_access(self, allows_file_access: bool) -> Self {
        Self {
            allows_file_access,
            ..self
        }
    }

    /// Open the file with `key` when it is encrypted, and make a new one encrypted with it.
    pub fn with_key(self, key: FileKey) -> Self {
        Self { key: Some(key), ..self }
    }

    pub fn key(&self) -> Option<&FileKey> {
        self.key.as_ref()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> FileOpenMode {
        self.mode
    }

    pub fn allows_file_access(&self) -> bool {
        self.allows_file_access
    }

    pub fn for_reopen(&self) -> FileEndpoint {
        Self {
            mode: FileOpenMode::OpenExisting,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path from the root as an absolute one on this platform: Windows
    /// needs a drive.
    fn absolute(path: &str) -> PathBuf {
        match cfg!(windows) && path.starts_with('/') {
            true => PathBuf::from(format!("C:{path}")),
            false => PathBuf::from(path),
        }
    }

    #[test]
    fn requires_absolute_non_empty_path() {
        assert_eq!(
            FileEndpoint::open_existing(PathBuf::new()),
            Err(ConfigError::RelativePath)
        );
        assert_eq!(
            FileEndpoint::create_new(PathBuf::from("data/app.sqlite")),
            Err(ConfigError::RelativePath)
        );

        let existing = FileEndpoint::open_existing(absolute("/srv/app.sqlite")).unwrap();
        assert_eq!(existing.path(), absolute("/srv/app.sqlite"));
        assert_eq!(existing.mode(), FileOpenMode::OpenExisting);

        let created = FileEndpoint::create_new(absolute("/srv/new.sqlite")).unwrap();
        assert_eq!(created.mode(), FileOpenMode::CreateNew);

        let replaced = FileEndpoint::replace(absolute("/srv/old.sqlite")).unwrap();
        assert_eq!(replaced.mode(), FileOpenMode::Replace);
        assert_eq!(
            FileEndpoint::replace(PathBuf::from("old.sqlite")),
            Err(ConfigError::RelativePath)
        );
    }

    #[test]
    fn for_reopen_is_open_existing_for_the_same_path() {
        for created in [
            FileEndpoint::create_new(absolute("/srv/new.sqlite")).unwrap(),
            FileEndpoint::replace(absolute("/srv/new.sqlite")).unwrap(),
        ] {
            let reopened = created.for_reopen();
            assert_eq!(reopened.path(), created.path());
            assert_eq!(reopened.mode(), FileOpenMode::OpenExisting);
        }
    }

    #[test]
    fn a_file_reaches_no_other_file_until_the_connection_allows_it() {
        let opened = FileEndpoint::open_existing(absolute("/srv/app.duckdb")).unwrap();
        assert!(!opened.allows_file_access());

        let allowed = opened.allowing_file_access(true);
        assert!(allowed.allows_file_access());
        assert!(allowed.for_reopen().allows_file_access());
        assert!(
            !FileEndpoint::create_new(absolute("/srv/new.duckdb"))
                .unwrap()
                .for_reopen()
                .allows_file_access()
        );
    }

    #[test]
    fn a_reopen_keeps_the_key_and_no_output_shows_it() {
        let key = FileKey::given(secrecy::SecretString::from("s3cret"));
        let created = FileEndpoint::create_new(absolute("/srv/new.db"))
            .unwrap()
            .with_key(key.clone());

        assert_eq!(created.for_reopen().key(), Some(&key));
        assert!(!format!("{created:?}").contains("s3cret"));
    }
}
