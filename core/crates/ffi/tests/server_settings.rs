#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseSession, FileOpenRequest, HostConfig, HostSecretError, HostSecrets, ProfileKindTag,
    SecretDeletionTag, SecretItemTag, SecretKindTag,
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
        key: None,
    };
    let session = core.open_file(request, None).await.unwrap();
    (core, session)
}

#[tokio::test]
async fn an_engine_with_no_settings_offers_neither_list() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let support = session.server_settings_support();
    assert!(!support.variables);
    assert!(!support.status);
}

#[tokio::test]
async fn an_engine_with_no_settings_refuses_the_variables_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let Err(error) = session.server_variables(None).await else {
        panic!("a file session listed server variables")
    };
    assert_eq!(error.code(), "settings.unsupported", "{error:?}");
}

#[tokio::test]
async fn an_engine_with_no_settings_refuses_the_status_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let Err(error) = session.server_status(None).await else {
        panic!("a file session listed server status")
    };
    assert_eq!(error.code(), "settings.unsupported", "{error:?}");
}
