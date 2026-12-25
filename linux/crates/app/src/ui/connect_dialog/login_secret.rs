use tablepro_core::DriverCapabilities;

/// What the form's password row holds for an engine.
///
/// The two are never each other: a server's password carried to a file
/// would be tried as its key, or make a new file encrypted with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginSecret {
    Password,
    /// The key of an encrypted file, which the keyring keeps as the
    /// connection's password.
    FileKey,
}

impl LoginSecret {
    /// `None` for an engine that opens a file and reads no encrypted one.
    pub fn of(caps: &DriverCapabilities) -> Option<Self> {
        match (caps.is_file_based(), caps.opens_encrypted_files()) {
            (false, _) => Some(Self::Password),
            (true, true) => Some(Self::FileKey),
            (true, false) => None,
        }
    }
}
