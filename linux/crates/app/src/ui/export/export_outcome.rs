use gtk4::glib;
use tablepro_session::OperationError;
use tablepro_session::runtime::TaskFailure;
use thiserror::Error;

use super::{AbortOutcome, ExportStreamFailure, OpenError};
use crate::workspace::WorkOutcome;

/// How an export ended.
#[derive(Debug)]
pub(crate) enum ExportOutcome {
    Exported {
        rows: u64,
    },
    /// A file made whole before it was written, such as an image, which
    /// has no rows to count.
    Saved,
    /// A whole database or schema, with what it could not carry.
    Dumped(Box<tablepro_core::dump::DumpReport>),
    /// A consistent copy of a database file written atomically into place.
    BackedUp,
    StoppedBackup,
    Stopped(AbortOutcome),
    /// `file` says what became of the file, when the export had opened
    /// it.
    Failed {
        failure: ExportFailure,
        file: Option<AbortOutcome>,
    },
}

impl From<&ExportOutcome> for WorkOutcome {
    fn from(outcome: &ExportOutcome) -> Self {
        match outcome {
            ExportOutcome::Exported { .. }
            | ExportOutcome::Saved
            | ExportOutcome::Dumped(_)
            | ExportOutcome::BackedUp => Self::Succeeded,
            ExportOutcome::Stopped(_) | ExportOutcome::StoppedBackup => Self::Cancelled,
            ExportOutcome::Failed { .. } => Self::Failed,
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ExportFailure {
    #[error(transparent)]
    Stream(#[from] ExportStreamFailure),
    #[error(transparent)]
    File(#[from] glib::Error),
    #[error(transparent)]
    Task(#[from] TaskFailure),
    /// Reading the table failed.
    #[error("reading the table failed: {0}")]
    Table(OperationError),
    /// Running an editor's statement again failed. It ran on a
    /// connection of its own, which the alert has to explain.
    #[error("running the statement again failed: {0}")]
    Statement(OperationError),
    #[error("another export is writing to this file")]
    InUse,
    /// The image could not be drawn or encoded.
    #[error("the image could not be made: {0}")]
    Image(String),
    /// Reading the database for a dump failed.
    #[error("the database could not be read: {0}")]
    Dump(tablepro_core::dump::DumpError),
    /// The session the dump read through failed.
    #[error("the database could not be read: {0}")]
    DumpSession(OperationError),
    /// Backing up the database file failed.
    #[error("the database could not be backed up: {0}")]
    Backup(OperationError),
    /// The backup task panicked or was aborted before completing.
    #[error("the backup stopped unexpectedly: {0}")]
    BackupTask(TaskFailure),
}

impl From<OpenError> for ExportFailure {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::InUse => Self::InUse,
            OpenError::File(error) => Self::File(error),
        }
    }
}
