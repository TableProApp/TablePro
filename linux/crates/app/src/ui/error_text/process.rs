use tablepro_session::processes::ProcessError;

use super::driver::driver_message;
use super::operation::operation_error_message;

/// Why the server's sessions could not be read, or an action on one could
/// not run.
pub fn process_error_message(error: &ProcessError) -> String {
    match error {
        ProcessError::NotConnected => crate::i18n::gettext("The connection is closed."),
        ProcessError::NoProcessList => crate::i18n::gettext("This engine has no process list."),
        ProcessError::Unsupported(_) => crate::i18n::gettext("This engine can’t do that to a session."),
        ProcessError::SafeModeChanged => {
            crate::i18n::gettext("Safe Mode changed after you were asked, so nothing was sent. Try again.")
        }
        ProcessError::Unreadable => crate::i18n::gettext("The server’s list has no session IDs."),
        ProcessError::ReadOnly => crate::i18n::gettext("This connection is read-only."),
        ProcessError::NotConfirmed | ProcessError::AlreadyRun => {
            crate::i18n::gettext("This was not confirmed, so nothing was sent. Try again.")
        }
        ProcessError::NotAsPlanned => {
            crate::i18n::gettext("The connection changed after you were asked, so nothing was sent. Try again.")
        }
        ProcessError::TimedOut => crate::i18n::gettext("The server did not answer in time."),
        ProcessError::Cancelled => crate::i18n::gettext("Stopped."),
        ProcessError::Operation(error) => operation_error_message(error),
        ProcessError::Driver(error) => driver_message(error),
    }
}
