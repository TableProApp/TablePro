//! The sentence the user sees for each error, chosen by what kind of
//! problem it is rather than by which driver raised it.
//!
//! `DriverError::category` decides the branch, so an error a driver
//! adds later still lands in a branch that says what to do next; the
//! variant only adds detail.

mod account;
mod connection_url;
mod connection_warning;
mod ddl;
mod driver;
mod edit;
mod files;
mod operation;
mod process;
mod reference;
mod saved_connection;
mod script;
mod secret;
mod session_state;
mod ssh;
mod statement;
mod syntax;
#[cfg(test)]
mod tests;
mod tls;
mod tls_remedy;
mod transfer;
mod unsupported;

pub use account::{
    account_error_message, account_unavailable_message, offline_file_message, share_error_message, shared_link_message,
};
pub use connection_url::connection_url_message;
pub use connection_warning::connection_warning_message;
pub use ddl::{build_error_text, refusal_text, save_blocker_text, unseen_text};
pub use driver::{config_message, driver_message};
pub use edit::{edit_parse_message, row_error_message};
pub use files::{path_not_text_message, storage_io_message};
pub use operation::{connect_error_message, operation_error_message, task_failure_message};
pub use process::process_error_message;
pub use reference::reference_message;
pub use saved_connection::saved_connection_error_message;
pub use script::script_diagnostic_message;
pub use session_state::session_state_names;
pub use ssh::ssh_destination_problem_text;
pub use syntax::{expression_syntax_message, type_syntax_message};
pub use tls_remedy::{TlsRemedy, connect_remedy};
pub use transfer::{
    backup_error_message, dump_error_message, restore_error_message, sql_file_message, sql_import_fault_message,
};
