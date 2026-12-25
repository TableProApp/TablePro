//! A window's workspace: which tabs were open and what the editor ones
//! held, kept between sessions, and the saves its tabs run and the
//! prompts that decide whether they may close. Also which sessions the
//! windows show, so a launch opens them again.

mod catalog_run;
mod close_blocker;
mod close_blocker_dialog;
mod close_decision;
mod close_guard;
mod close_guards;
mod close_reason;
mod close_scope;
mod close_step;
mod completed_work;
mod diagram_place;
pub(crate) mod dialog_response;
mod dirty_kind;
mod dirty_tab;
mod draft_writer;
mod editor_file_record;
mod engine_profile;
mod inhibit_reason;
mod open_sessions;
mod open_sessions_load;
mod open_sessions_record;
mod open_transaction_dialog;
mod pending_catalog;
mod pending_state;
mod persist_debouncer;
mod ran_statements;
mod restored_drafts;
mod rollback_cause;
mod save_changes_dialog;
mod save_id;
mod save_ledger;
mod save_outcome;
mod save_rejection;
mod save_settled;
mod save_snapshot;
mod save_start;
mod save_ticket;
mod schema_write;
mod session_key_record;
mod sort_record;
mod tab_directory;
mod tab_entry;
mod tab_record;
mod tab_snapshot;
#[cfg(feature = "terminal")]
mod terminal_notice;
#[cfg(test)]
pub(crate) mod test_workspace;
#[cfg(test)]
mod tests;
mod unknown_cause;
mod unknown_outcome_dialog;
mod waiting_dialog;
mod window_inhibitor;
mod work_kind;
mod work_outcome;
mod workspace_event;
mod workspace_file_name;
mod workspace_handle;
mod workspace_load;
mod workspace_load_error;
mod workspace_record;
mod workspace_record_builder;
mod workspace_save_error;
mod workspace_store;
mod write_job;
mod writes_in_flight;

pub use catalog_run::CatalogRun;
pub use close_blocker::{CloseBlockPrompt, CloseBlocker};
pub use close_decision::CloseDecision;
pub(crate) use close_guard::CloseGuard;
pub(crate) use close_guards::CloseGuards;
pub use close_reason::CloseReason;
pub use close_scope::CloseScope;
pub use close_step::{CloseStep, next_close_step};
pub use completed_work::CompletedWork;
pub use diagram_place::DiagramPlace;
pub(crate) use dialog_response::{WindowWatch, respond};
#[cfg(test)]
pub(crate) use dialog_response::{answer, visible_alert, visible_dialog};
pub use dirty_kind::DirtyKind;
pub use dirty_tab::DirtyTab;
pub use draft_writer::DraftWriter;
pub use editor_file_record::EditorFileRecord;
pub use engine_profile::EngineProfile;
pub use inhibit_reason::InhibitReason;
pub use open_sessions::OpenSessions;
pub use open_sessions_load::OpenSessionsLoad;
pub use open_sessions_record::OpenSessionsRecord;
pub use pending_catalog::{
    PendingCatalogChanges, PendingCatalogHandle, PendingCatalogKind, PendingCatalogOp, PendingCatalogOutcome,
    PendingCatalogStep, PendingContainerDrop,
};
pub use pending_state::PendingState;
pub use persist_debouncer::PersistDebouncer;
pub(crate) use ran_statements::RanStatements;
pub use restored_drafts::RestoredDrafts;
pub use rollback_cause::RollbackCause;
pub use save_id::SaveId;
pub use save_ledger::SaveLedger;
pub use save_outcome::SaveOutcome;
pub use save_rejection::SaveRejection;
pub use save_settled::SaveSettled;
pub use save_snapshot::SaveSnapshot;
pub use save_start::SaveStart;
pub use save_ticket::SaveTicket;
pub(crate) use schema_write::{CatalogChange, database_target, run_catalog_change};
pub use session_key_record::SessionKeyRecord;
pub use sort_record::SortRecord;
pub use tab_directory::TabDirectory;
pub use tab_entry::TabEntry;
pub use tab_record::TabRecord;
pub(crate) use tab_record::normalized_tab_name;
pub use tab_snapshot::TabSnapshot;
#[cfg(feature = "terminal")]
pub use terminal_notice::TerminalNotice;
pub use unknown_cause::UnknownCause;
#[cfg(test)]
pub use window_inhibitor::InhibitTarget;
pub use window_inhibitor::{ApplicationInhibit, WindowInhibitor};
pub use work_kind::WorkKind;
pub use work_outcome::WorkOutcome;
pub use workspace_event::WorkspaceEvent;
pub use workspace_file_name::WorkspaceFileName;
pub use workspace_handle::{WorkspaceDeps, WorkspaceHandle};
pub use workspace_load::WorkspaceLoad;
pub use workspace_load_error::WorkspaceLoadError;
pub use workspace_record::WorkspaceRecord;
pub use workspace_record_builder::workspace_record;
pub use workspace_save_error::WorkspaceSaveError;
pub use workspace_store::WorkspaceStore;
