/// Something the user should know about a connection that did open.
///
/// The app writes the sentence. A session keeps its warnings for as long
/// as the connection, so an app can read them whenever its window is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionWarning {
    /// The file is not encrypted, so the key given for it protects
    /// nothing.
    EncryptionKeyNotUsed,
    /// The connection was to use TLS where the server has it, and the
    /// engine cannot ask, so nothing encrypts it.
    TlsNotUsed,
    /// The password is in its last days, and the server said how many
    /// are left. `None` when it has expired and the server still lets the
    /// account in, with no last day.
    PasswordExpires { days: Option<u32> },
}
