use tablepro_core::{AuthMode, DriverCapabilities};

/// What the form's password row holds for an engine.
///
/// No two are ever each other: a server's password carried to a file
/// would be tried as its key, or make a new file encrypted with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoginSecret {
    Password,
    // The keyring keeps it as the connection's password.
    AccessToken,
    /// The key of an encrypted file, which the keyring keeps as the
    /// connection's password.
    FileKey,
}

impl LoginSecret {
    /// `None` for an engine that opens a file and reads no encrypted one.
    pub fn of(caps: &DriverCapabilities, auth: AuthMode) -> Option<Self> {
        match (caps.is_file_based(), caps.opens_encrypted_files()) {
            (false, _) if auth == AuthMode::EntraToken => Some(Self::AccessToken),
            (false, _) => Some(Self::Password),
            (true, true) => Some(Self::FileKey),
            (true, false) => None,
        }
    }

    // Whether an empty row may keep what the keyring holds for a connection saved with `stored`. A login that stores
    // nothing can still have an older password there, which must not go out as a token.
    pub fn keeps(self, stored: Option<Self>) -> bool {
        match stored {
            Some(stored) => stored == self,
            None => self != Self::AccessToken,
        }
    }
}
