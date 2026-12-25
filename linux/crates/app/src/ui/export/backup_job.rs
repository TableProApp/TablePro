use std::path::PathBuf;
use std::sync::Arc;

use gtk4::gio;
use tablepro_session::runtime::{TaskResult, Tasks};
use tablepro_session::{OperationError, Session};
use tokio_util::sync::CancellationToken;

/// A consistent copy of a database written straight to a local file.
#[derive(Debug)]
pub(crate) struct BackupJob {
    pub destination: gio::File,
    pub path: PathBuf,
    pub session: Arc<Session>,
}

pub(super) type BackupTask = TaskResult<Result<(), OperationError>>;

/// Write a consistent backup of `session`'s database to `job.path` off the GTK
/// thread, stopping early when `cancel` fires.
pub(super) fn start_backup(tasks: &Tasks, job: &BackupJob, cancel: CancellationToken) -> BackupTask {
    let session = Arc::clone(&job.session);
    let path = job.path.clone();
    tasks.spawn_task(async move { session.backup_to_file(&path, &cancel).await })
}
