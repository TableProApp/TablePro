use std::path::PathBuf;
use std::sync::Arc;

use gtk4::gio;
use tablepro_session::Session;

/// A copy of the session's whole database in a file of its own.
#[derive(Debug)]
pub(crate) struct BackupJob {
    pub destination: gio::File,
    /// `destination` on this computer, where the engine writes it.
    pub path: PathBuf,
    pub session: Arc<Session>,
}
