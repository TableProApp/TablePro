// The API the apps call. One binary, since each one links every engine.

#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

// Every test in it signs in to a local stack, which a release build refuses
// (`a_release_build_refuses_a_development_server_and_test_keys`).
#[cfg(debug_assertions)]
mod account;
#[cfg(feature = "engines")]
mod ai;
#[cfg(feature = "engines")]
mod browse;
#[cfg(feature = "engines")]
mod byte_limit;
#[cfg(feature = "engines")]
mod catalog_change;
mod cloud_library;
#[cfg(feature = "engines")]
mod csv_import;
#[cfg(feature = "engines")]
mod designer;
#[cfg(feature = "engines")]
mod dump;
mod editor_drafts;
#[cfg(all(feature = "engines", any(not(target_vendor = "apple"), feature = "sqlcipher")))]
mod encrypted_file;
#[cfg(feature = "oracle")]
mod engine;
#[cfg(feature = "engines")]
mod export;
mod foreign_import;
#[cfg(feature = "engines")]
mod grid_clipboard;
#[cfg(feature = "engines")]
mod history;
mod host_stores;
mod keymap;
#[cfg(feature = "engines")]
mod library;
#[cfg(feature = "engines")]
mod library_copies;
#[cfg(feature = "engines")]
mod library_details;
#[cfg(feature = "engines")]
mod maintenance;
#[cfg(feature = "engines")]
mod mcp;
#[cfg(feature = "engines")]
mod plan_snapshots;
#[cfg(feature = "engines")]
mod projects;
#[cfg(feature = "engines")]
mod result_edits;
#[cfg(feature = "engines")]
mod row_edits;
#[cfg(feature = "engines")]
mod safe_mode_gate;
#[cfg(feature = "engines")]
mod saved_queries;
#[cfg(feature = "engines")]
mod server_settings;
#[cfg(feature = "engines")]
mod sql_import;
#[cfg(feature = "engines")]
mod sqlite_path;
mod syntax_tokens;
