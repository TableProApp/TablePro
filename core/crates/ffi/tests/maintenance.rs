#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseSession, FileOpenRequest, HostConfig, HostSecretError, HostSecrets, MaintenanceOperationTag,
    MaintenanceOutcome, MaintenancePlan, MaintenanceScopeTag, MaintenanceTargetArg, ObjectKindTag, ProfileKindTag,
    RunListener, RunOutcome, RunSettings, SaveGate, SecretDeletionTag, SecretItemTag, SecretKindTag,
};

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

async fn run(session: &DatabaseSession, sql: &str) {
    let editor = session.open_editor(None, None).await.unwrap();
    let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
    let outcome = run.outcome().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
    editor.close().await.unwrap();
}

async fn open(dir: &Path, file: &str, read_only: bool) -> (Arc<Core>, Arc<DatabaseSession>) {
    let core = Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: None,
        },
        Box::new(NoSecrets),
    )
    .unwrap();
    let request = FileOpenRequest {
        path: dir.join(file).display().to_string(),
        driver_id: None,
        read_only,
        create: !read_only,
    };
    let session = core.open_file(request, None).await.unwrap();
    (core, session)
}

fn target(table: Option<&str>) -> MaintenanceTargetArg {
    MaintenanceTargetArg {
        database: None,
        schema: None,
        table: table.map(str::to_owned),
    }
}

fn no_options() -> HashMap<String, String> {
    HashMap::new()
}

fn operation_of(
    offered: &[tablepro_ffi::MaintenanceOpInfo],
    wanted: MaintenanceOperationTag,
) -> &tablepro_ffi::MaintenanceOpInfo {
    offered
        .iter()
        .find(|info| info.operation == wanted)
        .unwrap_or_else(|| panic!("{wanted:?} is not offered"))
}

#[tokio::test]
async fn maintenance_lists_what_the_engine_offers() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    let offered = session.maintenance_operations();
    assert_eq!(offered.len(), 4, "{offered:?}");
    assert_eq!(
        operation_of(&offered, MaintenanceOperationTag::Vacuum).scope,
        MaintenanceScopeTag::Database
    );
    assert!(
        operation_of(&offered, MaintenanceOperationTag::Vacuum)
            .applies_to
            .is_empty()
    );
    assert_eq!(
        operation_of(&offered, MaintenanceOperationTag::IntegrityCheck).scope,
        MaintenanceScopeTag::Database
    );
    let analyze = operation_of(&offered, MaintenanceOperationTag::Analyze);
    assert_eq!(analyze.scope, MaintenanceScopeTag::ObjectOrDatabase);
    assert_eq!(analyze.applies_to, vec![ObjectKindTag::Table]);
    assert_eq!(
        operation_of(&offered, MaintenanceOperationTag::Reindex).applies_to,
        vec![ObjectKindTag::Table]
    );
}

#[tokio::test]
async fn the_statements_shown_are_what_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    run(
        &session,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO items (name) VALUES ('pen'), ('ink')",
    )
    .await;

    let vacuum = session
        .plan_maintenance(MaintenanceOperationTag::Vacuum, no_options(), target(None))
        .unwrap();
    assert_eq!(vacuum.statements(), vec!["VACUUM".to_owned()]);
    assert_eq!(vacuum.gate(), SaveGate::Run);

    let reindex = session
        .plan_maintenance(MaintenanceOperationTag::Reindex, no_options(), target(Some("items")))
        .unwrap();
    assert_eq!(reindex.statements(), vec!["REINDEX \"items\"".to_owned()]);

    let check = session
        .plan_maintenance(MaintenanceOperationTag::IntegrityCheck, no_options(), target(None))
        .unwrap();
    assert_eq!(check.statements(), vec!["PRAGMA integrity_check".to_owned()]);
}

#[tokio::test]
async fn a_vacuum_runs_and_reports_what_a_clean_check_answers_as_no_news() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    run(
        &session,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO items (name) VALUES ('pen'), ('ink')",
    )
    .await;

    let vacuum = session
        .plan_maintenance(MaintenanceOperationTag::Vacuum, no_options(), target(None))
        .unwrap();
    assert!(matches!(
        vacuum.run(true, None).await.unwrap(),
        MaintenanceOutcome::Done { notes } if notes.is_empty()
    ));

    // The integrity check answers one row of `ok`, which is not news.
    let check = session
        .plan_maintenance(MaintenanceOperationTag::IntegrityCheck, no_options(), target(None))
        .unwrap();
    assert!(matches!(
        check.run(true, None).await.unwrap(),
        MaintenanceOutcome::Done { notes } if notes.is_empty()
    ));

    // The rows survived the vacuum.
    let editor = session.open_editor(None, None).await.unwrap();
    let ran = editor.run(
        "SELECT count(*) FROM items".to_owned(),
        RunSettings::default(),
        Box::new(Quiet),
    );
    let outcome = ran.outcome().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
    let set = ran.result_set(0).unwrap();
    assert_eq!(set.cell_text(0, 0).unwrap().as_deref(), Some("2"));
    editor.close().await.unwrap();
}

#[tokio::test]
async fn a_vacuum_runs_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    let vacuum = session
        .plan_maintenance(MaintenanceOperationTag::Vacuum, no_options(), target(None))
        .unwrap();
    vacuum.run(true, None).await.unwrap();
    let again = vacuum.run(true, None).await;
    let error = again.unwrap_err();
    assert_eq!(error.code(), "catalog.already_run", "{error:?}");
}

#[tokio::test]
async fn a_file_opened_read_only_refuses_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let (core, session) = open(dir.path(), "app.sqlite", false).await;
    drop(session);
    let request = FileOpenRequest {
        path: dir.path().join("app.sqlite").display().to_string(),
        driver_id: None,
        read_only: true,
        create: false,
    };
    let session = core.open_file(request, None).await.unwrap();
    let vacuum = session
        .plan_maintenance(MaintenanceOperationTag::Vacuum, no_options(), target(None))
        .unwrap();
    assert_eq!(vacuum.gate(), SaveGate::Refuse);
    let error = vacuum.run(true, None).await.unwrap_err();
    assert_eq!(error.code(), "edit.read_only_connection", "{error:?}");
}

#[tokio::test]
async fn an_option_the_operation_does_not_take_is_refused_before_anything_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    let mut options = no_options();
    options.insert("mode".to_owned(), "QUICK".to_owned());
    let Err(error) = session.plan_maintenance(MaintenanceOperationTag::Vacuum, options, target(None)) else {
        panic!("the vacuum planned with an option it does not take")
    };
    assert_eq!(error.code(), "catalog.invalid_option", "{error:?}");
}

#[tokio::test]
async fn an_operation_the_engine_does_not_offer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path(), "app.sqlite", false).await;
    let Err(error) = session.plan_maintenance(MaintenanceOperationTag::Optimize, no_options(), target(Some("items")))
    else {
        panic!("optimize planned where the engine offers none")
    };
    assert_eq!(error.code(), "catalog.unsupported", "{error:?}");
}

// The plan carries no connection of its own: a MaintenancePlan value the tests hold is only the statements and the
// gate, so the typecheck keeps `run` the only way a statement is sent.
#[tokio::test]
async fn the_plan_type_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Arc<MaintenancePlan>>();
}
