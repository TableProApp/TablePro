use std::path::PathBuf;

use crate::credentials::PromptReason;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptPurpose {
    DatabasePassword {
        reason: PromptReason,
    },
    // A Microsoft Entra ID access token, stored as the connection's password.
    AccessToken {
        reason: PromptReason,
    },
    /// The key of an encrypted database file, which is stored as the
    /// connection's password.
    FileKey {
        path: PathBuf,
        reason: PromptReason,
    },
    SshPassword {
        reason: PromptReason,
    },
    SshPassphrase {
        path: PathBuf,
        reason: PromptReason,
    },
    SshKeyboardInteractive {
        name: String,
        instructions: String,
    },
    SshHostKeyConfirmation {
        host: String,
        algorithm: String,
        fingerprint: String,
    },
    SshConfirmation {
        text: String,
    },
}
