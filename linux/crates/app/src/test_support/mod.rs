mod accept_loop;
mod access_keys;
mod accessible_label;
mod account_fakes;
mod alert_response;
mod application_end;
mod cloud_stub;
mod connection_groups;
mod fake_clocks;
mod fake_reachability;
mod fake_session;
mod focus_thief;
mod icon_buttons;
mod key_injection_error;
mod key_injector;
mod keyword_queries;
mod log_lines;
mod main_loop;
mod memory_settings;
mod owned_window;
mod posthog_collector;
#[path = "../../tests/support/settings_schema.rs"]
pub(crate) mod settings_schema;
pub(crate) mod shortcut_keys;
mod signal_log;
mod source_files;
mod stall_probe;
mod tests;
mod unlabelled_widget;
mod wait_timed_out;
mod widget_lookup;

pub(crate) use access_keys::{
    access_key_problems, access_keys, assert_access_keys, assert_button_access_keys, menu_pages,
};
pub(crate) use accessible_label::{assert_labelled, test_backend_records_properties};
pub(crate) use account_fakes::{Approving, MemoryKeyring, deliver, development_account, licensed_sign_in};
pub(crate) use alert_response::{click_response, respond};
pub(crate) use application_end::end_application;
pub(crate) use cloud_stub::CloudStub;
pub(crate) use connection_groups::{
    NestedLibrary, detached_list, group_id, library, project_named, save_filed, saved_connection, seed_library,
    show_projects,
};
pub(crate) use fake_clocks::FakeClocks;
pub(crate) use fake_reachability::{Attached, FakeProbe, attach_remote};
pub(crate) use fake_session::FakeSession;
#[cfg(feature = "terminal")]
pub(crate) use fake_session::session_through;
pub(crate) use focus_thief::FocusThief;
pub(crate) use icon_buttons::{
    ButtonFace, button_face, has_accessible_label, tooltips_with_keys, unlabelled_icon_buttons,
};
pub(crate) use key_injection_error::KeyInjectionError;
pub(crate) use key_injector::KeyInjector;
pub(crate) use keyword_queries::KeywordQueries;
pub(crate) use log_lines::LogLines;
pub(crate) use main_loop::{after_next_frame, drain_main_context, finish_on_main, wait_until};
pub(crate) use memory_settings::MemorySettings;
pub(crate) use owned_window::{OwnedWindow, drop_focus};
pub(crate) use posthog_collector::PostHogCollector;
pub(crate) use signal_log::SignalLog;
pub(crate) use source_files::rust_sources;
pub(crate) use stall_probe::StallProbe;
pub(crate) use unlabelled_widget::UnlabelledWidget;
pub(crate) use wait_timed_out::WaitTimedOut;
pub(crate) use widget_lookup::{descendants, find_by_action_name, first_descendant_of_type, status_page_description};

/// `Tasks` bound to the current test runtime.
///
/// A test already runs inside `#[tokio::test]`, so taking the ambient
/// handle here is the one place it is correct.
#[expect(
    clippy::disallowed_methods,
    reason = "a test is already inside its own runtime; production code takes the handle from AppRuntime"
)]
pub(crate) fn paused_tasks() -> tablepro_session::runtime::Tasks {
    tablepro_session::runtime::Tasks::new(tokio::runtime::Handle::current())
}

/// Write a file a test opens. Kept here because CI's check for blocking
/// file I/O reads every UI file not named `tests.rs`.
pub(crate) fn write_text_file(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).expect("write the test's file");
}

pub(crate) fn read_text_file(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).expect("read the test's file")
}

/// A snippet library with no saved queries, for a test that needs the
/// built-in snippets alone.
pub(crate) fn builtin_snippets_only() -> std::rc::Rc<crate::services::snippet_library::SnippetLibrary> {
    crate::services::snippet_library::SnippetLibrary::new()
}

/// A runtime a GTK test can borrow `Tasks` from.
///
/// A `#[gtk4::test]` has no ambient tokio runtime, so it owns one for
/// the length of the test and drops it at the end.
pub(crate) fn test_runtime() -> crate::runtime::AppRuntime {
    crate::runtime::AppRuntime::build().expect("a runtime")
}
