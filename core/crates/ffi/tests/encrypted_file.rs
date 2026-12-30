//! An encrypted SQLite file through the API the apps call: the errors that ask for a key, the key as a connection's
//! password, and the warning for a key the file did not need.
#![cfg(all(feature = "engines", any(not(target_vendor = "apple"), feature = "sqlcipher")))]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use secrecy::{ExposeSecret, SecretString};
use tablepro_ffi::{
    AuthModeTag, ConnectionRecord, ConnectionSecrets, ConnectionWarningTag, Core, CoreError, DatabaseSession,
    EndpointInfo, FileOpenRequest, HostConfig, HostSecretError, HostSecrets, ProfileKindTag, RunListener, RunOutcome,
    RunSettings, SafeModeTag, SecretDeletionTag, SecretItemTag, SecretKindTag, TlsModeTag, TlsSettings,
};

#[derive(Default, Clone)]
struct MemorySecrets(Arc<Mutex<HashMap<(String, SecretKindTag), SecretString>>>);

impl HostSecrets for MemorySecrets {
    fn load(&self, connection_id: String, kind: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(self.0.lock().unwrap().get(&(connection_id, kind)).cloned())
    }

    fn store(
        &self,
        connection_id: String,
        kind: SecretKindTag,
        secret: SecretString,
        _: String,
    ) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().insert((connection_id, kind), secret);
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, connection_id: String, kind: SecretKindTag) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().remove(&(connection_id, kind));
        Ok(())
    }

    fn delete_connection(&self, connection_id: String) -> Result<(), HostSecretError> {
        self.0.lock().unwrap().retain(|(id, _), _| *id != connection_id);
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

fn core(dir: &Path, secrets: MemorySecrets) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: Some(dir.join("library").display().to_string()),
        },
        Box::new(secrets),
    )
    .unwrap()
}

async fn open(core: &Core, path: &Path, create: bool, key: Option<&str>) -> Result<Arc<DatabaseSession>, CoreError> {
    let request = FileOpenRequest {
        path: path.display().to_string(),
        // As a file opened from Files or Explorer comes: nothing says which engine reads it.
        driver_id: None,
        read_only: false,
        create,
        key: key.map(SecretString::from),
    };
    core.open_file(request, None).await
}

async fn notes(core: &Core, path: &Path, key: Option<&str>) {
    let session = open(core, path, true, key).await.unwrap();
    let editor = session.open_editor(None, None).await.unwrap();
    let sql = "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('kept')";
    let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
    assert!(matches!(run.outcome().await.unwrap(), RunOutcome::Completed { .. }));
    editor.close().await.unwrap();
    session.close().await.unwrap();
}

fn refusal(opened: Result<Arc<DatabaseSession>, CoreError>) -> (String, Option<String>) {
    match opened {
        Err(CoreError::Failed { info }) => {
            assert!(!format!("{info:?}").contains("horse"), "{info:?}");
            (info.code.clone(), info.path.clone())
        }
        Err(CoreError::Cancelled) => panic!("cancelled"),
        Ok(_) => panic!("the file must not open"),
    }
}

// Without this, SQLCipher would encrypt the new file with the PostgreSQL password.
#[tokio::test]
async fn a_server_s_password_is_no_key_for_the_file_its_connection_becomes() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::default();
    let core = core(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    let path = dir.path().join("new.db");
    std::fs::write(&path, b"").unwrap();
    let mut server = saved(&path);
    server.driver_id = "postgres".to_owned();
    server.host = "db.internal".to_owned();
    server.database = "shop".to_owned();
    let server = library
        .save(
            server,
            ConnectionSecrets {
                database_password: Some(SecretString::from("horse")),
                ..ConnectionSecrets::default()
            },
        )
        .await
        .unwrap();
    let mut file = saved(&path);
    file.id.clone_from(&server.id);

    library.save(file, ConnectionSecrets::default()).await.unwrap();
    let session = core
        .connect_saved(
            server.id,
            None,
            ConnectionSecrets::default(),
            ConnectionSecrets::default(),
            None,
            None,
        )
        .await
        .unwrap();
    let editor = session.open_editor(None, None).await.unwrap();
    let run = editor.run(
        "CREATE TABLE notes (body TEXT)".to_owned(),
        RunSettings::default(),
        Box::new(Quiet),
    );
    assert!(matches!(run.outcome().await.unwrap(), RunOutcome::Completed { .. }));
    editor.close().await.unwrap();
    session.close().await.unwrap();

    assert!(secrets.0.lock().unwrap().is_empty());
    assert!(std::fs::read(&path).unwrap().starts_with(b"SQLite format 3\0"));
}

fn saved(path: &Path) -> ConnectionRecord {
    ConnectionRecord {
        id: String::new(),
        name: "Notes".to_owned(),
        driver_id: "sqlite".to_owned(),
        host: String::new(),
        port: 0,
        database: path.display().to_string(),
        username: String::new(),
        auth_mode: AuthModeTag::Password,
        tls: TlsSettings {
            mode: TlsModeTag::Disable,
            ca_file: None,
            client_certificate: None,
            client_key: None,
            server_name: None,
        },
        ssh: None,
        safe_mode: SafeModeTag::Silent,
        query_timeout_secs: None,
        color: None,
        group_id: None,
        last_opened_ms: None,
        tags: Vec::new(),
        ai_policy: None,
        external_access: None,
        project_id: None,
        icon: None,
        order: 0,
        local_only: None,
        connect_timeout_secs: None,
        allows_file_access: None,
        edited_from: None,
        oracle: None,
    }
}

fn password(key: &str) -> ConnectionSecrets {
    ConnectionSecrets {
        database_password: Some(SecretString::from(key)),
        ..ConnectionSecrets::default()
    }
}

#[tokio::test]
async fn a_file_opened_on_its_own_says_that_it_needs_a_key_then_that_the_key_is_wrong() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());
    let path = dir.path().join("notes.db");
    notes(&core, &path, Some("correct horse")).await;
    let named = Some(path.display().to_string());

    let missing = refusal(open(&core, &path, false, None).await);
    let wrong = refusal(open(&core, &path, false, Some("battery horse")).await);
    let session = open(&core, &path, false, Some("correct horse")).await.unwrap();

    assert_eq!(missing, ("driver.file_key_required".to_owned(), named.clone()));
    assert_eq!(wrong, ("driver.file_key_refused".to_owned(), named));
    assert_eq!(session.warnings(), []);
    session.close().await.unwrap();
}

#[tokio::test]
async fn a_key_for_a_file_without_encryption_opens_it_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());
    let path = dir.path().join("plain.db");
    notes(&core, &path, None).await;

    let session = open(&core, &path, false, Some("correct horse")).await.unwrap();

    assert_eq!(session.warnings(), [ConnectionWarningTag::EncryptionKeyNotUsed]);
    session.close().await.unwrap();
}

#[tokio::test]
async fn a_saved_connection_opens_with_its_password_as_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::default();
    let core = core(dir.path(), secrets.clone());
    let path = dir.path().join("notes.db");
    notes(&core, &path, Some("correct horse")).await;
    let none = ConnectionSecrets::default;
    let saved = core.library().unwrap().save(saved(&path), none()).await.unwrap();
    let connect = |secrets, keep| core.connect_saved(saved.id.clone(), None, secrets, keep, None, None);

    let missing = refusal(connect(none(), none()).await);
    let wrong = refusal(connect(password("battery horse"), password("battery horse")).await);
    assert!(secrets.0.lock().unwrap().is_empty(), "a refused key was stored");
    let typed = connect(password("correct horse"), password("correct horse"))
        .await
        .unwrap();
    typed.close().await.unwrap();
    let kept = connect(none(), none()).await.unwrap();
    kept.close().await.unwrap();

    assert_eq!(missing.0, "driver.file_key_required");
    assert_eq!(wrong.0, "driver.file_key_refused");
    let stored = secrets.0.lock().unwrap();
    let held = stored
        .get(&(saved.id.clone(), SecretKindTag::DatabasePassword))
        .unwrap();
    assert_eq!(held.expose_secret(), "correct horse");
}

#[tokio::test]
async fn the_key_that_opened_the_file_replaces_a_stored_one_that_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::default();
    let core = core(dir.path(), secrets.clone());
    let path = dir.path().join("notes.db");
    notes(&core, &path, Some("correct horse")).await;
    let saved = core
        .library()
        .unwrap()
        .save(saved(&path), password("battery horse"))
        .await
        .unwrap();
    let connect = |secrets, keep| core.connect_saved(saved.id.clone(), None, secrets, keep, None, None);
    let none = ConnectionSecrets::default;
    let held = || {
        let stored = secrets.0.lock().unwrap();
        let key = (saved.id.clone(), SecretKindTag::DatabasePassword);
        stored.get(&key).unwrap().expose_secret().to_owned()
    };

    let stale = refusal(connect(none(), none()).await);
    let once = connect(password("correct horse"), none()).await.unwrap();
    once.close().await.unwrap();
    let after_once = held();
    let kept = connect(password("correct horse"), password("correct horse"))
        .await
        .unwrap();
    kept.close().await.unwrap();

    assert_eq!(stale.0, "driver.file_key_refused");
    assert_eq!(
        after_once, "battery horse",
        "a key is kept only when the user asked for it"
    );
    assert_eq!(held(), "correct horse");
    connect(none(), none()).await.unwrap().close().await.unwrap();
}

#[tokio::test]
async fn a_key_the_file_did_not_need_replaces_no_stored_one() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = MemorySecrets::default();
    let core = core(dir.path(), secrets.clone());
    let path = dir.path().join("plain.db");
    notes(&core, &path, None).await;
    let saved = core
        .library()
        .unwrap()
        .save(saved(&path), password("battery horse"))
        .await
        .unwrap();

    let typed = || password("correct horse");
    let session = core
        .connect_saved(saved.id.clone(), None, typed(), typed(), None, None)
        .await
        .unwrap();
    session.close().await.unwrap();

    let stored = secrets.0.lock().unwrap();
    let held = stored
        .get(&(saved.id.clone(), SecretKindTag::DatabasePassword))
        .unwrap();
    assert_eq!(held.expose_secret(), "battery horse");
}

#[tokio::test]
async fn a_connection_test_reads_the_key_from_the_form() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());
    let path = dir.path().join("notes.db");
    notes(&core, &path, Some("correct horse")).await;

    let refused = core
        .test_connection(saved(&path), ConnectionSecrets::default(), None, None)
        .await;
    let passed = core
        .test_connection(saved(&path), password("correct horse"), None, None)
        .await;

    assert!(matches!(&refused, Err(CoreError::Failed { info }) if info.code == "driver.file_key_required"));
    assert_eq!(passed.unwrap(), []);
}

#[tokio::test]
async fn a_connection_test_says_that_the_file_did_not_need_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());
    let path = dir.path().join("plain.db");
    notes(&core, &path, None).await;
    let test = |secrets| core.test_connection(saved(&path), secrets, None, None);

    let without = test(ConnectionSecrets::default()).await.unwrap();
    let with = test(password("correct horse")).await.unwrap();

    assert_eq!(without, []);
    assert_eq!(with, [ConnectionWarningTag::EncryptionKeyNotUsed]);
}

#[test]
fn only_sqlite_takes_a_key_for_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());

    let encrypted: Vec<String> = core
        .drivers()
        .into_iter()
        .filter(|driver| {
            matches!(
                driver.endpoint,
                EndpointInfo::File {
                    opens_encrypted_files: true,
                    ..
                }
            )
        })
        .map(|driver| driver.id)
        .collect();

    assert_eq!(encrypted, ["sqlite"]);
}
