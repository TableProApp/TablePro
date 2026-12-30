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
    AuthModeTag, ConnectionRecord, ConnectionSecrets, Core, HostConfig, HostSecretError, HostSecrets,
    LibraryWriteRecord, ProfileKindTag, SafeModeTag, SecretDeletionTag, SecretItemTag, SecretKindTag, SshAuthTag,
    SshSettings, TlsModeTag, TlsSettings,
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
        auth_mode: AuthModeTag::Password,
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
        edited_from: None,
        oracle: None,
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
async fn an_edit_to_another_file_moves_the_path_the_mac_opens_and_a_rename_moves_neither() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connections.json");
    let id = uuid::Uuid::new_v4().to_string();
    let from_the_mac = r#"{"version": 1, "connections": [{
        "id": "ID", "name": "Sales", "driver_id": "duckdb", "host": "", "port": 0, "username": "",
        "database": "/var/mobile/sales.duckdb", "tls": {"mode": "disable"}, "ssh": null,
        "safe_mode": "off", "external_access": "read_only", "ai_policy": "ask",
        "additional_fields": {"duckdbFilePath": "/data/sales.duckdb", "duckdbAllowFileAccess": "true",
            "duckdbFileAccessPath": "/var/mobile/sales.duckdb"}
    }]}"#;
    std::fs::write(&path, from_the_mac.replace("ID", &id)).unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let on_disk = || {
        let file: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        [
            "/database",
            "/additional_fields/duckdbFilePath",
            "/additional_fields/duckdbFileAccessPath",
        ]
        .map(|member| file["connections"][0].pointer(member)?.as_str().map(str::to_owned))
    };

    let held = library.snapshot().await.unwrap().connections[0].clone();
    let renamed = library
        .save(
            ConnectionRecord {
                name: "Store".to_owned(),
                allows_file_access: None,
                ..held.clone()
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();
    let after_rename = on_disk();
    library
        .save(
            ConnectionRecord {
                database: "/data/other.duckdb".to_owned(),
                allows_file_access: None,
                ..renamed
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();

    assert_eq!(held.database, "/data/sales.duckdb");
    assert_eq!(
        held.allows_file_access,
        Some(false),
        "it was given for another device's file"
    );
    assert_eq!(
        after_rename.each_ref().map(Option::as_deref),
        [
            Some("/var/mobile/sales.duckdb"),
            Some("/data/sales.duckdb"),
            Some("/var/mobile/sales.duckdb")
        ]
    );
    assert_eq!(
        on_disk().each_ref().map(Option::as_deref),
        [Some("/data/other.duckdb"), Some("/data/other.duckdb"), None]
    );
}

#[tokio::test]
async fn a_form_left_on_its_file_keeps_one_that_moved_since_and_refuses_access_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let save = |record| library.save(record, ConnectionSecrets::default());
    let shown = save(duckdb("Shop", None)).await.unwrap();
    let moved = save(ConnectionRecord {
        database: "/data/moved.duckdb".to_owned(),
        allows_file_access: Some(true),
        ..shown.clone()
    })
    .await
    .unwrap();
    let form = ConnectionRecord {
        name: "Store".to_owned(),
        allows_file_access: None,
        edited_from: Some(shown.database.clone()),
        ..shown.clone()
    };

    let renamed = save(form.clone()).await.unwrap();
    let refused = save(ConnectionRecord {
        name: "Depot".to_owned(),
        allows_file_access: Some(true),
        ..form.clone()
    })
    .await
    .unwrap_err();
    let after_refusal = library.snapshot().await.unwrap().connections;
    let chosen = save(ConnectionRecord {
        database: "/data/chosen.duckdb".to_owned(),
        allows_file_access: Some(true),
        ..form
    })
    .await
    .unwrap();

    assert_eq!(
        renamed,
        ConnectionRecord {
            name: "Store".to_owned(),
            ..moved
        }
    );
    assert_eq!(refused.code(), "storage.connection_file_moved");
    assert_eq!(after_refusal, [renamed]);
    assert_eq!(
        (chosen.database.as_str(), chosen.allows_file_access, chosen.edited_from),
        ("/data/chosen.duckdb", Some(true), None)
    );
}

// Access given to a file goes once a whole-library write moves the connection off it, and stays gone on the way back.
#[tokio::test]
async fn a_whole_library_write_that_moves_a_connection_off_its_file_takes_its_access_back() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let shown = library
        .save(duckdb("Shop", Some(true)), ConnectionSecrets::default())
        .await
        .unwrap();
    let write_on = |database: &'static str| {
        let library = library.clone();
        async move {
            let read = library.library_contents().await.unwrap();
            let mut connections = read.connections;
            connections[0].connection.database = database.to_owned();
            library
                .replace_library(
                    LibraryWriteRecord {
                        connections,
                        groups: Vec::new(),
                        tags: Vec::new(),
                        favorites: Vec::new(),
                        projects: Vec::new(),
                        ssh_profiles: Vec::new(),
                        credential_profiles: Vec::new(),
                        removing: Vec::new(),
                    },
                    read.digest,
                )
                .await
                .unwrap();
            library.snapshot().await.unwrap().connections[0].clone()
        }
    };

    let moved = write_on("/data/other.duckdb").await;
    let back = write_on("/data/shop.duckdb").await;

    assert_eq!(shown.allows_file_access, Some(true));
    assert_eq!(moved.allows_file_access, Some(false));
    assert_eq!(
        (back.database.as_str(), back.allows_file_access),
        ("/data/shop.duckdb", Some(false))
    );
}

// A new entry is read as a stored one: the Mac's file is the one it opens, and nothing it carries is a file edit.
#[tokio::test]
async fn a_new_whole_library_entry_opens_the_mac_s_file_and_keeps_its_own_database() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    library
        .save(duckdb("Shop", None), ConnectionSecrets::default())
        .await
        .unwrap();
    let read = library.library_contents().await.unwrap();
    let mut entry = read.connections[0].clone();
    entry.connection.id = uuid::Uuid::new_v4().to_string();
    entry.connection.database = String::new();
    entry.device.recorded_database = None;
    entry
        .details
        .additional_fields
        .insert("duckdbFilePath".to_owned(), "/srv/sales.duckdb".to_owned());

    library
        .replace_library(
            LibraryWriteRecord {
                connections: vec![entry],
                groups: Vec::new(),
                tags: Vec::new(),
                favorites: Vec::new(),
                projects: Vec::new(),
                ssh_profiles: Vec::new(),
                credential_profiles: Vec::new(),
                removing: Vec::new(),
            },
            read.digest,
        )
        .await
        .unwrap();

    let opened = library.snapshot().await.unwrap().connections[0].clone();
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("connections.json")).unwrap()).unwrap();
    assert_eq!(opened.database, "/srv/sales.duckdb");
    assert_eq!(file["connections"][0]["database"], "");
    assert_eq!(
        file["connections"][0]["additional_fields"]["duckdbFilePath"],
        "/srv/sales.duckdb"
    );
}

// A test answers for the file the form shows, never for one a sync moved the connection to since.
#[tokio::test]
async fn a_test_of_a_form_left_on_its_file_refuses_one_that_moved_since() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(dir.path(), MemorySecrets::default());
    let library = core.library().unwrap();
    let save = |record| library.save(record, ConnectionSecrets::default());
    let shown = save(duckdb("Shop", Some(false))).await.unwrap();
    save(ConnectionRecord {
        database: dir.path().join("moved.duckdb").display().to_string(),
        allows_file_access: Some(true),
        ..shown.clone()
    })
    .await
    .unwrap();
    let form = ConnectionRecord {
        allows_file_access: None,
        edited_from: Some(shown.database.clone()),
        ..shown.clone()
    };
    let test = |record| core.test_connection(record, ConnectionSecrets::default(), None, None);

    let left_alone = test(form.clone()).await.unwrap_err();
    let chosen = test(ConnectionRecord {
        database: dir.path().join("chosen.duckdb").display().to_string(),
        ..form
    })
    .await
    .unwrap_err();

    assert_eq!(left_alone.code(), "storage.connection_file_moved");
    assert_ne!(chosen.code(), "storage.connection_file_moved", "{chosen:?}");
}

#[tokio::test]
async fn a_file_keeps_the_spaces_around_its_name_and_a_server_s_database_loses_them() {
    let dir = tempfile::tempdir().unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let save = |record| library.save(record, ConnectionSecrets::default());

    for (driver_id, path) in [
        ("duckdb", "/data/sales.duckdb\u{a0}"),
        ("sqlite", " sales.db "),
        ("duckdb", "/data/sales.duckdb\u{3000}"),
    ] {
        let saved = save(ConnectionRecord {
            driver_id: driver_id.to_owned(),
            database: path.to_owned(),
            ..duckdb("Sales", Some(true))
        })
        .await
        .unwrap();

        assert_eq!(saved.database, path);
        assert_eq!(saved.allows_file_access, (driver_id == "duckdb").then_some(true));
    }
    let shop = save(ConnectionRecord {
        database: " shop ".to_owned(),
        ..record("Shop")
    })
    .await
    .unwrap();
    assert_eq!(shop.database, "shop");
}

#[tokio::test]
async fn details_without_the_mac_s_file_open_the_recorded_one_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let from_the_mac = r#"{"version": 1, "connections": [{
        "id": "ID", "name": "Sales", "driver_id": "duckdb", "host": "", "port": 0, "username": "",
        "database": "/home/me/sales.duckdb", "tls": {"mode": "disable"}, "ssh": null,
        "safe_mode": "off", "external_access": "read_only", "ai_policy": "ask",
        "additional_fields": {"duckdbFilePath": "/srv/sales.duckdb", "duckdbAllowFileAccess": "true",
            "duckdbFileAccessPath": "/srv/sales.duckdb"}
    }]}"#;
    std::fs::write(dir.path().join("connections.json"), from_the_mac.replace("ID", &id)).unwrap();
    let library = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let before = library.snapshot().await.unwrap().connections[0].clone();

    let mut details = library.connection_details(id.clone()).await.unwrap();
    details.additional_fields.remove("duckdbFilePath");
    library.set_connection_details(id, details).await.unwrap();
    let after = library.snapshot().await.unwrap().connections[0].clone();
    let reread = core(dir.path(), MemorySecrets::default()).library().unwrap();
    let reread = reread.snapshot().await.unwrap().connections[0].clone();

    assert_eq!(
        (before.database.as_str(), before.allows_file_access),
        ("/srv/sales.duckdb", Some(true))
    );
    assert_eq!(
        (after.database.as_str(), after.allows_file_access),
        ("/home/me/sales.duckdb", Some(false))
    );
    assert_eq!(after, reread);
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
