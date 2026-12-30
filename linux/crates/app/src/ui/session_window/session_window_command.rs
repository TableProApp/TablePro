use tablepro_core::credentials::SecretKind;
use tablepro_session::PendingSession;
use tablepro_storage::SavedConnection;

use super::secret_retry::RefusedSecret;
use crate::services::secret_save_report::SecretSaveOutcome;
use crate::ui::error_text::TlsRemedy;

/// What background work a window started brings back to it.
#[derive(Debug)]
pub(crate) enum SessionWindowCommand {
    /// The connect `id` ended. A result for a connect the window no
    /// longer runs is discarded.
    Attempt {
        id: u64,
        result: Result<Connected, AttemptError>,
    },
}

/// A connect that worked, waiting for the window to adopt it.
#[derive(Debug)]
pub(crate) struct Connected {
    pub pending: PendingSession,
    /// The saved entry it connected to, as saved, which a reconnect
    /// reads its secrets for. `None` for a file nobody saved.
    pub saved: Option<SavedConnection>,
    pub secrets: Option<SecretSaveOutcome>,
    /// Secrets typed for this login that the keyring does not hold. The
    /// session reconnects with them rather than with the keyring's copy.
    pub session_only: Vec<SecretKind>,
}

#[derive(Debug)]
pub(crate) enum AttemptError {
    /// The user stopped it, which needs no error.
    Cancelled,
    /// The database file is on a filesystem whose locking the engines cannot
    /// trust, so the user is asked how to open it first.
    AskLocation(crate::services::file_location::FileLocationKind),
    Failed(ConnectFailure),
}

/// What the failed page says, and the setting that would fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectFailure {
    pub message: String,
    pub remedy: Option<TlsRemedy>,
    /// The secret the server refused, which the user can type again in
    /// place of the keyring's copy.
    pub reenter: Option<RefusedSecret>,
    /// The database file the driver could not find, which the user can
    /// locate again for a saved connection.
    pub missing_file: Option<std::path::PathBuf>,
    /// The page's title when the connect itself worked and what came
    /// after it failed.
    pub heading: Option<String>,
}

impl ConnectFailure {
    pub(crate) fn new(message: String) -> Self {
        Self {
            message,
            remedy: None,
            reenter: None,
            missing_file: None,
            heading: None,
        }
    }
}
