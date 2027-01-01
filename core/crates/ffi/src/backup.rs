use std::path::PathBuf;
use std::sync::Arc;

use tablepro_session::OperationKind;

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::export::destination;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

fn source_path(path: &str) -> Result<PathBuf, CoreError> {
    let source = PathBuf::from(path);
    match source.is_absolute() && source.file_name().is_some() {
        true => Ok(source),
        false => Err(CoreError::failed(
            "ffi.restore_bad_path",
            format!("{} is not an absolute file path", source.display()),
        )),
    }
}

#[uniffi::export]
impl DatabaseSession {
    // The whole database file as it is at one moment, with what its write-ahead log still holds, copied to `path`. An
    // encrypted one keeps its key. The file there is replaced once the copy is whole. An engine without files refuses.
    pub async fn back_up_file(&self, path: String, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let target = destination(&path)?;
            session
                .run_cancellable(OperationKind::Export, &cancel, |lease, options| {
                    let target = target.clone();
                    async move { Ok(lease.backup_to_file(&target, options).await?) }
                })
                .await?;
            Ok(())
        })
        .await
    }

    // Replaces what the database holds with the backup file at `path`. Refused on a read-only connection, under a Safe
    // Mode that blocks writes, or for an engine without file restore.
    pub async fn restore_from_file(&self, path: String, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let source = source_path(&path)?;
            session.restore_from_file(&source, &cancel).await?;
            Ok(())
        })
        .await
    }
}
