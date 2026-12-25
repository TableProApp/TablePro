/// Something the user should know about a connection that did open.
///
/// The app writes the sentence. A session keeps its warnings for as long
/// as the connection, so an app can read them whenever its window is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionWarning {
    /// The file is not encrypted, so the key given for it protects
    /// nothing.
    EncryptionKeyNotUsed,
}
