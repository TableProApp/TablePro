use live_text::{EditError, JoinError, StateError, TextError};
use tablepro_keys::KeysError;

use crate::api::error::SyncError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LiveError {
    #[error("the text can't be edited together")]
    Text(TextError),
    #[error("the log can't be joined")]
    Join(JoinError),
    // The one that is there for everyone who joins, until a later mark. An Owner or Admin can start over.
    #[error("the log's snapshot does not open or read")]
    Snapshot,
    // `UnknownFormat` is a later build's, and is kept.
    #[error("the stored draft does not read")]
    Draft(StateError),
    #[error("the change does not fit the text")]
    Edit(EditError),
    // The server's code, and how long it asks to wait.
    #[error("the query can't be edited together now ({code})")]
    NotJoined { code: &'static str, wait: Option<u64> },
    // Another tab of this app edits it. Two sessions would send what the draft holds twice.
    #[error("the query is being edited together here already")]
    OpenHere,
    #[error(transparent)]
    Sync(#[from] SyncError),
}

impl LiveError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Text(error) => error.code(),
            Self::Join(error) => error.code(),
            Self::Snapshot => "sync.live.snapshot",
            Self::Draft(error) => error.code(),
            Self::Edit(error) => error.code(),
            Self::NotJoined { code, .. } => code,
            Self::OpenHere => "sync.live.open_here",
            Self::Sync(error) => error.code(),
        }
    }
}

impl From<KeysError> for LiveError {
    fn from(error: KeysError) -> Self {
        Self::Sync(error.into())
    }
}
