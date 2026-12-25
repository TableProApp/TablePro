use tablepro_core::DriverError;
use tablepro_core::dump::DumpError;
use tablepro_core::import::{SqlFileError, SqlImportFault};
use tablepro_core::sql_syntax::script::{RefusedUnit, ScriptReadError};
use tablepro_session::OperationError;

use super::driver::driver_message;
use super::operation::operation_error_message;
use super::statement::browse_reason;
use crate::i18n::{gettext, gettext_f};

/// Why a database backup failed.
pub fn backup_error_message(error: &OperationError) -> String {
    match error {
        OperationError::Driver(DriverError::FileNotFound { path }) => gettext_f(
            "The folder for {path} does not exist.",
            &[("path", &path.display().to_string())],
        ),
        OperationError::Driver(DriverError::FileAccessDenied { path }) => gettext_f(
            "TablePro is not allowed to write {path}.",
            &[("path", &path.display().to_string())],
        ),
        OperationError::Driver(DriverError::FileIo {
            path,
            kind: std::io::ErrorKind::IsADirectory,
        }) => gettext_f(
            "{path} is a folder. Choose a file name.",
            &[("path", &path.display().to_string())],
        ),
        OperationError::Driver(DriverError::FileIo {
            path,
            kind: std::io::ErrorKind::NotADirectory,
        }) => gettext_f(
            "Part of the path {path} is a file, not a folder.",
            &[("path", &path.display().to_string())],
        ),
        OperationError::Driver(DriverError::FileIo {
            path,
            kind: std::io::ErrorKind::InvalidInput,
        }) => gettext_f(
            "Could not use {path} as a backup file. Choose a different valid file path.",
            &[("path", &path.display().to_string())],
        ),
        OperationError::Driver(DriverError::FileIo {
            path,
            kind: std::io::ErrorKind::AlreadyExists,
        }) => gettext_f(
            "A temporary backup file already exists beside {path}. Try again.",
            &[("path", &path.display().to_string())],
        ),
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
    use std::io::ErrorKind;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn backup_error_message_words_destination_errors_for_writing_a_backup() {
        let path = PathBuf::from("/tmp/out/backup.db");
        let io = |kind| {
            OperationError::Driver(DriverError::FileIo {
                path: path.clone(),
                kind,
            })
        };

        assert_eq!(
            backup_error_message(&OperationError::Driver(DriverError::FileNotFound {
                path: path.clone(),
            })),
            "The folder for /tmp/out/backup.db does not exist."
        );
        assert_eq!(
            backup_error_message(&OperationError::Driver(DriverError::FileAccessDenied {
                path: path.clone(),
            })),
            "TablePro is not allowed to write /tmp/out/backup.db."
        );
        assert_eq!(
            backup_error_message(&io(ErrorKind::IsADirectory)),
            "/tmp/out/backup.db is a folder. Choose a file name."
        );
        assert_eq!(
            backup_error_message(&io(ErrorKind::NotADirectory)),
            "Part of the path /tmp/out/backup.db is a file, not a folder."
        );
        assert_eq!(
            backup_error_message(&io(ErrorKind::InvalidInput)),
            "Could not use /tmp/out/backup.db as a backup file. Choose a different valid file path."
        );
        assert_eq!(
            backup_error_message(&io(ErrorKind::AlreadyExists)),
            "A temporary backup file already exists beside /tmp/out/backup.db. Try again."
        );
    }
}
