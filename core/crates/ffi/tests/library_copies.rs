#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use secrecy::{ExposeSecret, SecretString};
use tablepro_ffi::{
    ConnectionRecord, ConnectionSecrets, Core, HostConfig, HostSecretError, HostSecrets, ProfileKindTag, SafeModeTag,
    SecretDeletionTag, SecretItemTag, SecretKindTag, SshAuthTag, SshSettings, TlsModeTag, TlsSettings,
};

type Stored = Arc<Mutex<HashMap<(String, SecretKindTag), SecretString>>>;

// Refuses every store while `locked` is set, as a locked keychain does.
#[derive(Default, Clone)]
struct MemorySecrets {
    held: Stored,
    locked: Arc<AtomicBool>,
}

impl MemorySecrets {
    fn value(&self, id: &str, kind: SecretKindTag) -> Option<String> {
        self.held
            .lock()
            .unwrap()
            .get(&(id.to_owned(), kind))
            .map(|secret| secret.expose_secret().to_owned())
    }

    fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.held.lock().unwrap().keys().map(|(id, _)| id.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

impl HostSecrets for MemorySecrets {
    fn load(&self, connection_id: String, kind: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(self.held.lock().unwrap().get(&(connection_id, kind)).cloned())
    }

    fn store(
        &self,
        connection_id: String,
        kind: SecretKindTag,
        secret: SecretString,
        _: String,
    ) -> Result<(), HostSecretError> {
        if self.locked.load(Ordering::SeqCst) {
            return Err(HostSecretError::Locked);
        }
        self.held.lock().unwrap().insert((connection_id, kind), secret);
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, connection_id: String, kind: SecretKindTag) -> Result<(), HostSecretError> {
        self.held.lock().unwrap().remove(&(connection_id, kind));
        Ok(())
    }

    fn delete_connection(&self, connection_id: String) -> Result<(), HostSecretError> {
        self.held.lock().unwrap().retain(|(id, _), _| *id != connection_id);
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

fn core(dir: &Path, secrets: MemorySecrets) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: Some(dir.display().to_string()),
        },
        Box::new(secrets),
    )
    .unwrap()
}

fn record(name: &str) -> ConnectionRecord {
    ConnectionRecord {
        id: String::new(),
        name: name.to_owned(),
        driver_id: "postgres".to_owned(),
        host: "db.example.com".to_owned(),
        port: 5432,
        database: "shop".to_owned(),
        username: "app".to_owned(),
        integrated_auth: false,
        tls: TlsSettings {
            mode: TlsModeTag::Require,
            ca_file: None,
            client_certificate: None,
            client_key: None,
            server_name: None,
        },
        ssh: Some(SshSettings {
            host: "bastion.example.com".to_owned(),
            port: Some(22),
            username: Some("ops".to_owned()),
            jump_hosts: Vec::new(),
            auth: SshAuthTag::Password,
            enabled: None,
            options: None,
        }),
        safe_mode: SafeModeTag::Alert,
        query_timeout_secs: Some(30),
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
    }
}

fn secrets() -> ConnectionSecrets {
    ConnectionSecrets {
        database_password: Some(SecretString::from("hunter2")),
        ssh_password: Some(SecretString::from("tunnel")),
        ..ConnectionSecrets::default()
    }
}

#[tokio::test]
async fn a_copy_lands_after_its_original_with_a_new_id_and_every_secret() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemorySecrets::default();
    let library = core(dir.path(), vault.clone()).library().unwrap();
    let group = library.create_group("Work".to_owned(), None, None).await.unwrap();
    let mut shop = record("Shop");
    shop.group_id = Some(group.id.clone());
    let shop = library.save(shop, secrets()).await.unwrap();
    let mut after = record("After");
    after.group_id = Some(group.id.clone());
    let after = library.save(after, ConnectionSecrets::default()).await.unwrap();
    library.set_favorite(shop.id.clone(), true).await.unwrap();

    let copy = library
        .duplicate(shop.id.clone(), " Shop (Copy) ".to_owned())
        .await
        .unwrap();
    let snapshot = library.snapshot().await.unwrap();

    assert_ne!(copy.id, shop.id);
    assert_eq!(copy.name, "Shop (Copy)");
    assert_eq!(copy.group_id.as_deref(), Some(group.id.as_str()));
    assert_eq!((copy.host.as_str(), copy.port), ("db.example.com", 5432));
    assert_eq!(copy.ssh, shop.ssh);
    assert_eq!(copy.safe_mode, SafeModeTag::Alert);
    assert_eq!(copy.last_opened_ms, None);
    let order: Vec<&str> = snapshot.connections.iter().map(|saved| saved.id.as_str()).collect();
    assert_eq!(order, [shop.id.as_str(), copy.id.as_str(), after.id.as_str()]);
    assert_eq!(snapshot.favorites, std::slice::from_ref(&shop.id));
    for kind in [SecretKindTag::DatabasePassword, SecretKindTag::SshPassword] {
        assert_eq!(vault.value(&copy.id, kind), vault.value(&shop.id, kind), "{kind:?}");
    }
    assert_eq!(
        vault.value(&copy.id, SecretKindTag::DatabasePassword).as_deref(),
        Some("hunter2")
    );

    library.delete(shop.id.clone()).await.unwrap();
    assert_eq!(
        vault.value(&copy.id, SecretKindTag::SshPassword).as_deref(),
        Some("tunnel")
    );
}

#[tokio::test]
async fn a_copy_whose_secrets_are_refused_is_not_saved_and_leaves_none_behind() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemorySecrets::default();
    let library = core(dir.path(), vault.clone()).library().unwrap();
    let shop = library.save(record("Shop"), secrets()).await.unwrap();
    vault.locked.store(true, Ordering::SeqCst);

    let refused = library
        .duplicate(shop.id.clone(), "Shop (Copy)".to_owned())
        .await
        .unwrap_err();
    let unnamed = library.duplicate(shop.id.clone(), "  ".to_owned()).await.unwrap_err();
    let unknown = library
        .duplicate("6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11".to_owned(), "Gone".to_owned())
        .await
        .unwrap_err();

    assert_eq!(refused.code(), "secret.locked");
    assert_eq!(unnamed.code(), "library.name_required");
    assert_eq!(unknown.code(), "storage.connection_not_found");
    assert_eq!(library.snapshot().await.unwrap().connections.len(), 1);
    assert_eq!(vault.ids(), [shop.id]);
}

#[tokio::test]
async fn a_connect_timeout_is_saved_read_back_cleared_and_kept_by_the_connections_file() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(&dir.path().join("one"), MemorySecrets::default())
        .library()
        .unwrap();
    let mut shop = record("Shop");
    shop.connect_timeout_secs = Some(45);

    let saved = library.save(shop, ConnectionSecrets::default()).await.unwrap();
    let file = dir.path().join("connections.json");
    library.export_file(file.display().to_string(), None).await.unwrap();
    let elsewhere = core(&dir.path().join("two"), MemorySecrets::default())
        .library()
        .unwrap();
    elsewhere.import_file(file.display().to_string(), None).await.unwrap();
    let imported = elsewhere.snapshot().await.unwrap().connections[0].connect_timeout_secs;
    let cleared = library
        .save(
            ConnectionRecord {
                connect_timeout_secs: None,
                ..saved.clone()
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();
    let refused = library
        .save(
            ConnectionRecord {
                connect_timeout_secs: Some(601),
                ..saved.clone()
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();

    assert_eq!(saved.connect_timeout_secs, Some(45));
    assert_eq!(imported, Some(45));
    assert_eq!(cleared.connect_timeout_secs, None);
    assert_eq!(refused.connect_timeout_secs, None);
}

fn duckdb(name: &str, allows_file_access: Option<bool>) -> ConnectionRecord {
    ConnectionRecord {
        driver_id: "duckdb".to_owned(),
        host: String::new(),
        port: 0,
        database: "/data/shop.duckdb".to_owned(),
        username: String::new(),
        ssh: None,
        allows_file_access,
        ..record(name)
    }
}

#[tokio::test]
async fn a_duckdb_connection_s_file_access_is_saved_kept_for_its_file_and_never_exported() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(&dir.path().join("one"), MemorySecrets::default())
        .library()
        .unwrap();
    let save = |record| library.save(record, ConnectionSecrets::default());

    let untouched = save(duckdb("Untouched", None)).await.unwrap();
    let allowed = save(duckdb("Shop", Some(true))).await.unwrap();
    let renamed = save(ConnectionRecord {
        name: "Store".to_owned(),
        allows_file_access: None,
        ..allowed.clone()
    })
    .await
    .unwrap();
    let file = dir.path().join("connections.json");
    library.export_file(file.display().to_string(), None).await.unwrap();
    let elsewhere = core(&dir.path().join("two"), MemorySecrets::default())
        .library()
        .unwrap();
    elsewhere.import_file(file.display().to_string(), None).await.unwrap();
    let imported = elsewhere.snapshot().await.unwrap().connections;
    let taken_back = save(ConnectionRecord {
        allows_file_access: Some(false),
        ..renamed.clone()
    })
    .await
    .unwrap();
    save(renamed.clone()).await.unwrap();
    let moved = save(ConnectionRecord {
        database: "/data/other.duckdb".to_owned(),
        allows_file_access: None,
        ..renamed.clone()
    })
    .await
    .unwrap();

    assert_eq!(untouched.allows_file_access, Some(false));
    assert_eq!(allowed.allows_file_access, Some(true));
    assert_eq!(renamed.allows_file_access, Some(true));
    assert_eq!(imported.len(), 2);
    assert!(imported.iter().all(|each| each.allows_file_access == Some(false)));
    assert_eq!(taken_back.allows_file_access, Some(false));
    assert_eq!(moved.allows_file_access, Some(false));
}

#[tokio::test]
async fn allowing_file_access_writes_it_alone_and_only_for_the_file_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let save = |record| library.save(record, ConnectionSecrets::default());
    let seen = save(duckdb("Shop", None)).await.unwrap();
    let edited = save(ConnectionRecord {
        safe_mode: SafeModeTag::ReadOnly,
        ..seen.clone()
    })
    .await
    .unwrap();
    let shop = save(record("Shop")).await.unwrap();

    let other = library.allow_file_access(seen.id.clone(), "/data/other.duckdb".to_owned());
    assert_eq!(other.await.unwrap(), None);
    let allowed = library.allow_file_access(seen.id.clone(), seen.database.clone());
    assert_eq!(
        allowed.await.unwrap(),
        Some(ConnectionRecord {
            allows_file_access: Some(true),
            ..edited
        })
    );
    let another_engine = library.allow_file_access(shop.id.clone(), shop.database.clone());
    assert_eq!(another_engine.await.unwrap(), None);
    let gone = library.allow_file_access(uuid::Uuid::new_v4().to_string(), seen.database.clone());
    assert!(gone.await.is_err());
}

#[tokio::test]
async fn an_engine_without_the_choice_neither_takes_nor_shows_file_access() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();

    let shop = library
        .save(
            ConnectionRecord {
                allows_file_access: Some(true),
                ..record("Shop")
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();
    let details = library.connection_details(shop.id.clone()).await.unwrap();

    assert_eq!(shop.allows_file_access, None);
    assert!(!details.additional_fields.contains_key("duckdbAllowFileAccess"));
}

#[tokio::test]
async fn an_exported_file_holds_every_connection_and_no_secret_and_imports_back() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(&dir.path().join("one"), MemorySecrets::default())
        .library()
        .unwrap();
    library.save(record("Shop"), secrets()).await.unwrap();
    library
        .save(record("Warehouse"), ConnectionSecrets::default())
        .await
        .unwrap();
    let file = dir.path().join("connections.json");

    let count = library.export_file(file.display().to_string(), None).await.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let elsewhere = core(&dir.path().join("two"), MemorySecrets::default())
        .library()
        .unwrap();
    let imported = elsewhere.import_file(file.display().to_string(), None).await.unwrap();
    let relative = library
        .export_file("connections.json".to_owned(), None)
        .await
        .unwrap_err();

    assert_eq!(count, 2);
    assert!(text.contains("db.example.com") && text.contains("Warehouse"), "{text}");
    assert!(!text.contains("hunter2") && !text.contains("tunnel"), "{text}");
    assert_eq!((imported.added, imported.updated), (2, 0));
    assert_eq!(relative.code(), "ffi.export_bad_path");
    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".part"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn an_imported_file_names_each_connection_it_wrote_in_file_order() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(&dir.path().join("one"), MemorySecrets::default())
        .library()
        .unwrap();
    let shop = library
        .save(record("Shop"), ConnectionSecrets::default())
        .await
        .unwrap();
    let warehouse = library
        .save(record("Warehouse"), ConnectionSecrets::default())
        .await
        .unwrap();
    let file = dir.path().join("connections.json");
    library.export_file(file.display().to_string(), None).await.unwrap();
    let elsewhere = core(&dir.path().join("two"), MemorySecrets::default())
        .library()
        .unwrap();
    let mine = elsewhere
        .save(record("Mine"), ConnectionSecrets::default())
        .await
        .unwrap();

    let first = elsewhere.import_file(file.display().to_string(), None).await.unwrap();
    let again = elsewhere.import_file(file.display().to_string(), None).await.unwrap();

    assert_eq!((first.added, first.updated), (2, 0));
    assert_eq!(first.connection_ids, [shop.id, warehouse.id]);
    assert_eq!((again.added, again.updated), (0, 2));
    assert_eq!(again.connection_ids, first.connection_ids);
    assert!(!first.connection_ids.contains(&mine.id));
}
