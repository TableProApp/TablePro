use std::io::ErrorKind;
use std::path::Path;

use tablepro_core::dump::DumpError;
use tablepro_core::import::{SqlFileError, SqlImportFault};
use tablepro_core::sql_syntax::script::{RefusedUnit, ScriptReadError};
use tablepro_core::{BusyReason, DriverError};
use tablepro_session::OperationError;

use super::driver::driver_message;
use super::files::file_io_message;
use super::operation::operation_error_message;
use super::statement::browse_reason;
use crate::i18n::{gettext, gettext_f};

/// Why a database could not be backed up to `destination`. An error that
/// names another file is about the database, as when it was moved.
pub fn backup_error_message(error: &OperationError, destination: &Path) -> String {
    let path = [("path", &*destination.display().to_string())];
    match error {
        OperationError::Driver(DriverError::FileNotFound { path: missing }) if missing == destination => {
            gettext_f("The folder for {path} does not exist.", &path)
        }
        OperationError::Driver(DriverError::FileAccessDenied { path: denied }) if denied == destination => {
            file_io_message(destination, ErrorKind::PermissionDenied)
        }
        OperationError::Driver(DriverError::FileIo {
            kind: ErrorKind::ResourceBusy,
            ..
        }) => gettext_f("{path} is open in TablePro. Choose another file.", &path),
        _ => operation_error_message(error),
    }
}

/// Why a database could not be restored from `source`.
pub fn restore_error_message(error: &OperationError, source: &Path) -> String {
    let path = [("path", &*source.display().to_string())];
    match error {
        OperationError::Driver(DriverError::FileNotFound { path: missing }) if missing == source => {
            gettext_f("No file at {path}.", &path)
        }
        OperationError::Driver(DriverError::FileAccessDenied { path: denied }) if denied == source => {
            gettext_f("TablePro is not allowed to read {path}.", &path)
        }
        OperationError::Driver(DriverError::FileIo {
            kind: ErrorKind::ResourceBusy,
            ..
        }) => gettext_f(
            "{path} is the open database or one of its files. Choose another file.",
            &path,
        ),
        OperationError::Driver(DriverError::Busy(BusyReason::FileLocked)) => {
            gettext("The database is open elsewhere. Close other connections and try again.")
        }
        _ => operation_error_message(error),
    }
}

/// Why a database export stopped reading the database.
pub fn dump_error_message(error: &DumpError) -> String {
    match error {
        DumpError::Driver(error) => driver_message(error),
        DumpError::Read(error) => gettext_f(
            "A table cannot be read: {reason}.",
            &[("reason", &browse_reason(error))],
        ),
        DumpError::OutputClosed => gettext("The file stopped taking data."),
    }
}

/// Why a SQL file could not be read on.
pub fn sql_file_message(error: &SqlFileError) -> String {
    match error {
        SqlFileError::Read(detail) => gettext_f("The file cannot be read: {detail}", &[("detail", detail)]),
        SqlFileError::NotUtf8 { line } => gettext_f(
            "Line {line} is not UTF-8 text. A dump with binary values has to write them as hex, as mysqldump does with --hex-blob.",
            &[("line", &line.to_string())],
        ),
        SqlFileError::Script(ScriptReadError::TooLong { line }) => gettext_f(
            "The statement starting on line {line} is longer than 128 MB.",
            &[("line", &line.to_string())],
        ),
    }
}

/// Why one statement of a SQL file did not run.
pub fn sql_import_fault_message(fault: &SqlImportFault) -> String {
    match fault {
        SqlImportFault::Statement(error) => statement_failure(error),
        SqlImportFault::Refused(RefusedUnit::ClientCommand { command }) => gettext_f(
            "{command} is a psql command, which only psql runs.",
            &[("command", command)],
        ),
        SqlImportFault::Refused(RefusedUnit::CopyBinary) => {
            gettext("A SQL file cannot hold COPY rows in the binary format, so these rows were skipped.")
        }
        SqlImportFault::FileEndsTransaction => gettext(
            "The file ends its own transaction, which would end the one the import runs it in. Turn off Run as One Transaction to run it as written.",
        ),
    }
}

/// The server's context names where in a long statement it failed, such
/// as the row of a COPY block, which the statement's line alone does not.
fn statement_failure(error: &DriverError) -> String {
    let mut message = driver_message(error);
    if let DriverError::Server(diagnostics) = error
        && let Some(context) = diagnostics
            .where_context
            .as_deref()
            .filter(|context| !context.is_empty())
    {
        message.push('\n');
        message.push_str(&gettext_f("Context: {context}", &[("context", context)]));
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_backup_names_the_file_that_failed_it() {
        let destination = Path::new("/srv/backup.db");
        let message = |error| backup_error_message(&OperationError::Driver(error), destination);

        assert_eq!(
            message(DriverError::FileNotFound {
                path: destination.into()
            }),
            "The folder for /srv/backup.db does not exist."
        );
        assert_eq!(
            message(DriverError::FileAccessDenied {
                path: destination.into()
            }),
            "TablePro is not allowed to write /srv/backup.db."
        );
        assert_eq!(
            message(DriverError::FileIo {
                path: destination.into(),
                kind: ErrorKind::ResourceBusy,
            }),
            "/srv/backup.db is open in TablePro. Choose another file."
        );
        assert_eq!(
            message(DriverError::FileNotFound {
                path: "/srv/moved.db".into()
            }),
            "No database file at /srv/moved.db."
        );
    }

    #[test]
    fn a_failed_restore_names_the_file_that_failed_it() {
        let source = Path::new("/srv/backup.db");
        let message = |error| restore_error_message(&OperationError::Driver(error), source);

        assert_eq!(
            message(DriverError::FileNotFound { path: source.into() }),
            "No file at /srv/backup.db."
        );
        assert_eq!(
            message(DriverError::FileAccessDenied { path: source.into() }),
            "TablePro is not allowed to read /srv/backup.db."
        );
        assert_eq!(
            message(DriverError::FileIo {
                path: source.into(),
                kind: ErrorKind::ResourceBusy,
            }),
            "/srv/backup.db is the open database or one of its files. Choose another file."
        );
        assert_eq!(
            message(DriverError::Busy(BusyReason::FileLocked)),
            "The database is open elsewhere. Close other connections and try again."
        );
        assert_eq!(
            message(DriverError::NotADatabase { path: source.into() }),
            "/srv/backup.db is not a database file."
        );
    }
}
