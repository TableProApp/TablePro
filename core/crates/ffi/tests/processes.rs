#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseSession, FileOpenRequest, HostConfig, HostSecretError, HostSecrets, ProcessActionPlan,
    ProcessActionTag, ProfileKindTag, SecretDeletionTag, SecretItemTag, SecretKindTag,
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

async fn open(dir: &Path) -> (Arc<Core>, Arc<DatabaseSession>) {
    let core = Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: None,
        },
        Box::new(NoSecrets),
    )
    .unwrap();
    let request = FileOpenRequest {
        path: dir.join("app.sqlite").display().to_string(),
        driver_id: None,
        read_only: false,
        create: true,
    };
    let session = core.open_file(request, None).await.unwrap();
    (core, session)
}

// SQLite keeps its sessions inside the file, so it has no list to show and
// the dialog must offer no button rather than one the engine refuses.
#[tokio::test]
async fn an_engine_with_no_process_list_offers_no_action() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    assert!(session.server_process_actions().is_empty());
}

#[tokio::test]
async fn an_engine_with_no_process_list_refuses_the_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let Err(error) = session.server_processes(None).await else {
        panic!("a file session listed server sessions")
    };
    assert_eq!(error.code(), "admin.unsupported", "{error:?}");
}

#[tokio::test]
async fn an_action_is_refused_before_it_is_planned() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let Err(error) = session.plan_process_action(ProcessActionTag::Terminate, 1) else {
        panic!("a file session planned a terminate")
    };
    assert_eq!(error.code(), "admin.unsupported", "{error:?}");
}

// A plan holds no connection of its own, so `run` stays the only way an
// action reaches the server.
#[tokio::test]
async fn the_plan_type_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Arc<ProcessActionPlan>>();
}
