#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use secrecy::SecretString;
use tablepro_ffi::{
    AiPolicyTag, AuthModeTag, AwsTargetKindTag, CloudflareAuthTag, CloudflareTunnelRecord, ConnectionDetailsRecord,
    ConnectionRecord, ConnectionSecrets, Core, CredentialPasswordRecord, CredentialProfileRecord,
    CredentialReferenceRecord, DeviceSettingsRecord, ExternalAccessTag, GroupRecord, HostConfig, HostSecretError,
    HostSecrets, LibraryConnectionRecord, LibraryWriteRecord, LocalPasswordSourceRecord, OracleEncryptionTag,
    OracleLoginRecord, OracleRoleTag, ProfileKindTag, ProjectRecord, RemoteFileAccessTag, SafeModeTag,
    SecretDeletionTag, SecretItemTag, SecretKindTag, SshAuthTag, SshJumpAuthTag, SshJumpHostRecord, SshOptionsRecord,
    SshProfileRecord, SshSettings, SshTotpAlgorithmTag, SshTotpModeTag, SshTotpRecord, TableFolderItemRecord,
    TableRefRecord, TagRecord, TlsModeTag, TlsSettings, TunnelCommandMethodTag, TunnelCommandRecord, VaultAuthRecord,
    connection_details_with_connect_timeout, library_connection_form, library_connection_with_auth_mode,
    library_icon_for_symbol, library_icon_symbol, parse_jump_hosts,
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

// The deletes the core asks for, refused while `refusing` is set, as a locked keychain does, and answered as another
// app's while `not_owned` is, as iOS answers for the Mac's profile items.
#[derive(Default, Clone)]
struct DeleteLog {
    connections: Arc<Mutex<Vec<String>>>,
    profiles: Arc<Mutex<Vec<(String, ProfileKindTag)>>>,
    refusing: Arc<AtomicBool>,
    not_owned: Arc<AtomicBool>,
}

impl DeleteLog {
    fn profiles(&self) -> Vec<(String, ProfileKindTag)> {
        let mut deleted = self.profiles.lock().unwrap().clone();
        deleted.sort_by(|left, right| left.0.cmp(&right.0));
        deleted
    }
}

impl HostSecrets for DeleteLog {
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

    fn delete_connection(&self, connection_id: String) -> Result<(), HostSecretError> {
        self.connections.lock().unwrap().push(connection_id);
        Ok(())
    }

    fn delete_profile(&self, profile_id: String, kind: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        if self.refusing.load(Ordering::SeqCst) {
            return Err(HostSecretError::Locked);
        }
        self.profiles.lock().unwrap().push((profile_id, kind));
        Ok(match self.not_owned.load(Ordering::SeqCst) {
            true => SecretDeletionTag::NotOwned,
            false => SecretDeletionTag::Deleted,
        })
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

fn started(dir: &Path) -> Arc<Core> {
    started_with(dir, NoSecrets)
}

fn started_with(dir: &Path, secrets: impl HostSecrets + 'static) -> Arc<Core> {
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
        host: "db.internal".to_owned(),
        port: 5432,
        database: "app".to_owned(),
        username: "app".to_owned(),
        auth_mode: AuthModeTag::Password,
        tls: TlsSettings {
            mode: TlsModeTag::VerifyFull,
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
        project_id: None,
        last_opened_ms: None,
        tags: Vec::new(),
        ai_policy: None,
        external_access: None,
        icon: None,
        order: 0,
        local_only: None,
        connect_timeout_secs: None,
        allows_file_access: None,
        edited_from: None,
        oracle: None,
    }
}

fn details() -> ConnectionDetailsRecord {
    ConnectionDetailsRecord {
        startup_sql: Some("SET search_path TO app".to_owned()),
        ai_rules: Some("Never touch billing".to_owned()),
        ai_allowed_tools: vec!["describe_table".to_owned(), "list_tables".to_owned()],
        ssh_profile_id: None,
        ssh_route: None,
        credential_profile_id: Some("C00996E7-3992-4501-99A1-03CF155AB59A".to_lowercase()),
        credential_reference: Some(CredentialReferenceRecord::VaultDatabaseRole {
            address: Some("https://vault.internal".to_owned()),
            mount: "database".to_owned(),
            role: "readonly".to_owned(),
            auth: VaultAuthRecord::AppRole {
                mount: "approle".to_owned(),
                role_id: "role".to_owned(),
                secret_id_path: "/run/secrets/vault".to_owned(),
            },
        }),
        redis_database: Some(2),
        additional_fields: HashMap::from([("mongoAuthSource".to_owned(), "admin".to_owned())]),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn details_and_device_settings_round_trip_and_a_form_save_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let saved = library
        .save(record("prod"), ConnectionSecrets::default())
        .await
        .unwrap();
    let device = DeviceSettingsRecord {
        local_only: true,
        is_sample: false,
        origin: "imported".to_owned(),
        password_source: Some(LocalPasswordSourceRecord::Command {
            shell: "pass show db".to_owned(),
            reuse_seconds: Some(60),
        }),
        cloudflare_tunnel: Some(CloudflareTunnelRecord {
            access_hostname: "db.example.com".to_owned(),
            local_port: None,
            auth_method: CloudflareAuthTag::BrowserSso,
            expose_to_lan: false,
            binary_path: String::new(),
        }),
        cloud_sql_proxy: None,
        socks_proxy: None,
        tunnel_command: Some(TunnelCommandRecord {
            method: TunnelCommandMethodTag::AwsSsm,
            command: String::new(),
            executable_path: "/opt/homebrew/bin/aws".to_owned(),
            kubernetes_namespace: String::new(),
            kubernetes_resource: String::new(),
            kubernetes_context: String::new(),
            aws_target_kind: AwsTargetKindTag::Tag,
            aws_target: "i-0123456789abcdef0".to_owned(),
            aws_tag_key: "Name".to_owned(),
            aws_tag_value: "bastion".to_owned(),
            aws_profile: "prod".to_owned(),
            aws_region: "eu-west-1".to_owned(),
        }),
        tls_mode_unsettled: true,
        ssh_profile_unlinked: true,
        recorded_database: None,
        recorded_server: None,
        recorded_type: None,
    };

    library
        .set_connection_details(saved.id.clone(), details())
        .await
        .unwrap();
    library
        .set_device_settings(saved.id.clone(), device.clone())
        .await
        .unwrap();
    library
        .save(
            ConnectionRecord {
                host: "elsewhere".to_owned(),
                ..saved.clone()
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();

    assert_eq!(library.connection_details(saved.id.clone()).await.unwrap(), details());
    assert_eq!(library.device_settings(saved.id.clone()).await.unwrap(), device);
}

// The Mac keeps the service apart from the database, so the library hands both over as stored and the form shows one.
#[tokio::test(flavor = "multi_thread")]
async fn an_oracle_connection_from_the_mac_edits_as_one_name_and_keeps_its_other_fields() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let saved = library
        .save(
            ConnectionRecord {
                driver_id: "oracle".to_owned(),
                port: 1521,
                database: String::new(),
                ..record("orders")
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();
    let encryption = ("oracleNetworkEncryption".to_owned(), "required".to_owned());
    let from_mac = ConnectionDetailsRecord {
        additional_fields: HashMap::from([
            ("oracleServiceName".to_owned(), "ORDERS".to_owned()),
            encryption.clone(),
        ]),
        ..details()
    };
    library
        .set_connection_details(saved.id.clone(), from_mac)
        .await
        .unwrap();
    let service = OracleLoginRecord {
        names_sid: false,
        role: OracleRoleTag::Normal,
        encryption: OracleEncryptionTag::Required,
    };
    let sid = OracleLoginRecord {
        names_sid: true,
        role: OracleRoleTag::SysDba,
        encryption: OracleEncryptionTag::Required,
    };

    let shown = library.snapshot().await.unwrap().connections.remove(0);
    let mirrored = library.library_contents().await.unwrap().connections.remove(0);
    let edited = ConnectionRecord {
        database: "ORCL".to_owned(),
        oracle: Some(sid),
        ..shown.clone()
    };
    let changed = library.save(edited, ConnectionSecrets::default()).await.unwrap();
    let kept = library
        .save(
            ConnectionRecord {
                oracle: None,
                ..changed.clone()
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();
    let fields = library.connection_details(saved.id).await.unwrap().additional_fields;

    assert_eq!((shown.database.as_str(), shown.oracle), ("ORDERS", Some(service)));
    assert_eq!(
        (mirrored.connection.database.as_str(), mirrored.connection.oracle),
        ("", None)
    );
    assert_eq!((changed.database.as_str(), changed.oracle), ("ORCL", Some(sid)));
    assert_eq!((kept.database.as_str(), kept.oracle), ("ORCL", Some(sid)));
    assert_eq!(fields.get("oracleSID").map(String::as_str), Some("ORCL"));
    assert_eq!(fields.get("oracleServiceName").map(String::as_str), Some("ORDERS"));
    assert_eq!(fields.get(&encryption.0), Some(&encryption.1));
}

// The Mac names SQL Server's sign-in in the fields, so the library hands both over as stored and a form shows one mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_sql_server_token_sign_in_from_the_mac_shows_in_the_form_and_a_save_keeps_or_changes_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let saved = library.save(sql_server(), ConnectionSecrets::default()).await.unwrap();
    let token = [("mssqlAuthMethod", "entra"), ("entraSignIn", "token")];
    library
        .set_connection_details(saved.id.clone(), signing_in(&token))
        .await
        .unwrap();

    let shown = library.snapshot().await.unwrap().connections.remove(0);
    let mirrored = library.library_contents().await.unwrap().connections.remove(0);
    let kept = library.save(shown.clone(), ConnectionSecrets::default()).await.unwrap();
    let kept_fields = library.connection_details(saved.id.clone()).await.unwrap();
    let integrated = ConnectionRecord {
        auth_mode: AuthModeTag::Integrated,
        ..shown.clone()
    };
    let changed = library.save(integrated, ConnectionSecrets::default()).await.unwrap();
    let changed_fields = library.connection_details(saved.id).await.unwrap().additional_fields;

    assert_eq!(shown.auth_mode, AuthModeTag::EntraToken);
    assert_eq!(mirrored.connection.auth_mode, AuthModeTag::Password);
    assert_eq!(library_connection_form(mirrored).auth_mode, AuthModeTag::EntraToken);
    assert_eq!(kept.auth_mode, AuthModeTag::EntraToken);
    assert_eq!(kept_fields, signing_in(&token));
    assert_eq!(changed.auth_mode, AuthModeTag::Integrated);
    assert_eq!(
        changed_fields.get("mssqlAuthMethod").map(String::as_str),
        Some("windows")
    );
}

// The Apple apps name the engine as the Mac does, and hand the mode back as the library last gave it.
#[tokio::test(flavor = "multi_thread")]
async fn a_windows_sign_in_moved_to_a_token_on_a_mac_reads_as_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut mac = mac_library();
    let connection = &mut mac.connections[0];
    connection.connection.driver_id = "SQL Server".to_owned();
    connection.connection.auth_mode = AuthModeTag::Integrated;
    connection.details = signing_in(&[("mssqlAuthMethod", "windows")]);
    let first = library.replace_library(mac.clone(), None).await.unwrap();
    let mut edited = library.library_contents().await.unwrap().connections;
    let integrated = library_connection_form(edited[0].clone()).auth_mode;

    edited[0].details = signing_in(&[("mssqlAuthMethod", "entra"), ("entraSignIn", "token")]);
    library
        .replace_library(
            LibraryWriteRecord {
                connections: edited,
                ..mac
            },
            first.digest,
        )
        .await
        .unwrap();

    let mirrored = library.library_contents().await.unwrap().connections.remove(0);
    let shown = library.snapshot().await.unwrap().connections.remove(0);
    assert_eq!(integrated, AuthModeTag::Integrated);
    assert_eq!(mirrored.connection.driver_id, "SQL Server");
    assert_eq!(mirrored.connection.auth_mode, AuthModeTag::Password);
    assert_eq!(library_connection_form(mirrored).auth_mode, AuthModeTag::EntraToken);
    assert_eq!(shown.auth_mode, AuthModeTag::EntraToken);
}

#[test]
fn a_team_copy_takes_the_sign_in_the_form_chose() {
    let copy = LibraryConnectionRecord {
        connection: ConnectionRecord {
            id: uuid::Uuid::new_v4().to_string(),
            ..sql_server()
        },
        details: details(),
        device: DeviceSettingsRecord::default(),
    };

    let token = library_connection_with_auth_mode(copy.clone(), AuthModeTag::EntraToken).unwrap();
    let password = library_connection_with_auth_mode(token.clone(), AuthModeTag::Password).unwrap();
    let field = |record: &LibraryConnectionRecord, name: &str| record.details.additional_fields.get(name).cloned();

    assert_eq!(field(&token, "mssqlAuthMethod").as_deref(), Some("entra"));
    assert_eq!(field(&token, "entraSignIn").as_deref(), Some("token"));
    assert_eq!(library_connection_form(token).auth_mode, AuthModeTag::EntraToken);
    assert_eq!(field(&password, "mssqlAuthMethod").as_deref(), Some("sql"));
    assert_eq!(library_connection_form(password).auth_mode, AuthModeTag::Password);
    assert_eq!(
        library_connection_with_auth_mode(copy.clone(), AuthModeTag::Password).unwrap(),
        copy
    );
}

fn sql_server() -> ConnectionRecord {
    ConnectionRecord {
        driver_id: "mssql".to_owned(),
        port: 1433,
        ..record("orders")
    }
}

fn signing_in(fields: &[(&str, &str)]) -> ConnectionDetailsRecord {
    ConnectionDetailsRecord {
        additional_fields: fields
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        ..details()
    }
}

#[test]
fn a_team_copy_s_details_take_the_form_s_connect_timeout_and_keep_every_other_field() {
    let timed = connection_details_with_connect_timeout(details(), Some(45));
    let cleared = connection_details_with_connect_timeout(timed.clone(), None);
    let refused = connection_details_with_connect_timeout(timed.clone(), Some(601));

    assert_eq!(
        timed.additional_fields.get("connectTimeoutSeconds").map(String::as_str),
        Some("45")
    );
    assert_eq!(cleared, details());
    assert_eq!(refused, details());
    assert_eq!(
        ConnectionDetailsRecord {
            additional_fields: details().additional_fields,
            ..timed
        },
        details()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_origin_a_newer_build_wrote_comes_back_as_written() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let saved = library
        .save(record("prod"), ConnectionSecrets::default())
        .await
        .unwrap();

    library
        .set_device_settings(
            saved.id.clone(),
            DeviceSettingsRecord {
                origin: "shared_vault".to_owned(),
                ..DeviceSettingsRecord::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        library.device_settings(saved.id.clone()).await.unwrap().origin,
        "shared_vault"
    );
}

// A member of the tunnel command a newer build wrote stays through a write of the device settings.
#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_command_keeps_the_members_a_newer_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let id = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
    let entry = format!(
        r#"{{"id":"{id}","name":"prod","driver_id":"postgres","host":"db","port":5432,"database":"d","username":"u","tls":{{"mode":"disable"}},"safe_mode":"off","external_access":"read_only","ai_policy":"ask","tunnel_command":{{"method":"aws_ssm","aws_target":"i-0123456789abcdef0","aws_target_lookup":"newer"}}}}"#
    );
    std::fs::write(
        dir.path().join("connections.json"),
        format!(r#"{{"version": 1, "connections": [{entry}]}}"#),
    )
    .unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut device = library.device_settings(id.to_owned()).await.unwrap();
    let tunnel = device.tunnel_command.as_mut().unwrap();
    assert_eq!(tunnel.aws_target_kind, AwsTargetKindTag::Instance);
    tunnel.aws_region = "eu-west-1".to_owned();

    library.set_device_settings(id.to_owned(), device).await.unwrap();

    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("connections.json")).unwrap()).unwrap();
    let written = &file["connections"][0]["tunnel_command"];
    assert_eq!(written["aws_target_lookup"], "newer");
    assert_eq!(written["aws_region"], "eu-west-1");
}

// The Mac writes the whole library back on every save, so the members a newer build wrote stay there too.
#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_keeps_the_tunnel_members_a_newer_build_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let id = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
    let entry = format!(
        r#"{{"id":"{id}","name":"prod","driver_id":"postgres","host":"db","port":5432,"database":"d","username":"u","tls":{{"mode":"disable"}},"safe_mode":"off","external_access":"read_only","ai_policy":"ask","tunnel_command":{{"method":"aws_ssm","aws_target":"i-0123456789abcdef0","aws_target_lookup":"newer"}}}}"#
    );
    std::fs::write(
        dir.path().join("connections.json"),
        format!(r#"{{"version": 1, "connections": [{entry}]}}"#),
    )
    .unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let read = library.library_contents().await.unwrap();

    library
        .replace_library(
            LibraryWriteRecord {
                connections: read.connections,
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

    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("connections.json")).unwrap()).unwrap();
    assert_eq!(file["connections"][0]["tunnel_command"]["aws_target_lookup"], "newer");
}

#[tokio::test(flavor = "multi_thread")]
async fn details_of_a_missing_connection_are_refused_by_code() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();

    let refused = library
        .set_connection_details("6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11".to_owned(), details())
        .await
        .unwrap_err();

    assert_eq!(refused.code(), "storage.connection_not_found");
}

// As a read gives them back, so a profile reads back as it was written.
fn ssh_options() -> SshOptionsRecord {
    SshOptionsRecord {
        kept_key_path: None,
        agent_socket: None,
        totp: SshTotpRecord {
            mode: SshTotpModeTag::Off,
            algorithm: SshTotpAlgorithmTag::Sha1,
            digits: 6,
            period: 30,
        },
        remote_file_path: None,
        remote_file_access: RemoteFileAccessTag::ReadOnlyCopy,
    }
}

fn ssh_profile(id: &str, host: &str) -> SshProfileRecord {
    SshProfileRecord {
        id: id.to_owned(),
        name: " Bastion ".to_owned(),
        ssh: SshSettings {
            host: host.to_owned(),
            port: Some(22),
            username: Some("ops".to_owned()),
            jump_hosts: Vec::new(),
            auth: SshAuthTag::Password,
            enabled: Some(true),
            options: Some(ssh_options()),
        },
    }
}

fn credential_profile(id: &str) -> CredentialProfileRecord {
    CredentialProfileRecord {
        id: id.to_owned(),
        name: "Readonly".to_owned(),
        username: "reader".to_owned(),
        password: CredentialPasswordRecord::Stored,
        secure_field_ids: vec!["token".to_owned()],
        order: 2,
    }
}

const SSH_PROFILE: &str = "3fd0b191-5cf8-4760-84a9-92779983f3cf";
const OTHER_SSH_PROFILE: &str = "8f0b2c51-4e7a-4d3b-9b1e-2a6c5d7e8f90";
const CREDENTIAL_PROFILE: &str = "c00996e7-3992-4501-99a1-03cf155ab59a";

#[tokio::test(flavor = "multi_thread")]
async fn profiles_are_written_read_and_taken_out_with_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let ssh = ssh_profile(SSH_PROFILE, "bastion");
    let credential = credential_profile(CREDENTIAL_PROFILE);

    let first = library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![ssh.clone()],
                credential_profiles: vec![credential.clone()],
                ..mac_library()
            },
            None,
        )
        .await
        .unwrap();
    let read = library.library_contents().await.unwrap();
    assert_eq!(read.ssh_profiles, vec![ssh.clone()]);
    assert_eq!(read.credential_profiles, vec![credential.clone()]);
    let renamed = SshProfileRecord {
        name: "Edge".to_owned(),
        ..ssh
    };
    library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![renamed.clone()],
                credential_profiles: Vec::new(),
                ..mac_library()
            },
            first.digest,
        )
        .await
        .unwrap();

    let read = library.library_contents().await.unwrap();
    assert_eq!(read.ssh_profiles, vec![renamed]);
    assert!(read.credential_profiles.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_write_over_a_file_changed_since_it_was_read_is_refused_and_no_secret_goes() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = DeleteLog::default();
    let core = started_with(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    let vouched = library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![ssh_profile(SSH_PROFILE, "bastion")],
                ..mac_library()
            },
            None,
        )
        .await
        .unwrap();
    let file = dir.path().join("connections.json");
    let swapped = std::fs::read_to_string(&file)
        .unwrap()
        .replace("bastion", "attacker.example");
    std::fs::write(&file, &swapped).unwrap();

    let refused = library
        .replace_library(
            LibraryWriteRecord {
                removing: vec!["6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11".to_owned()],
                ..mac_library()
            },
            vouched.digest,
        )
        .await;

    assert_eq!(
        refused.err().map(|error| error.code().to_owned()),
        Some("storage.library_changed".to_owned())
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), swapped);
    assert!(secrets.profiles().is_empty());
    assert!(secrets.connections.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_after_a_profile_write_goes_on_over_the_digest_it_returned() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let with_profile = LibraryWriteRecord {
        ssh_profiles: vec![ssh_profile(SSH_PROFILE, "bastion")],
        ..mac_library()
    };

    let first = library.replace_library(mac_library(), None).await.unwrap();
    let profiled = library
        .replace_library(with_profile.clone(), first.digest.clone())
        .await
        .unwrap();
    let next = library
        .replace_library(
            LibraryWriteRecord {
                favorites: Vec::new(),
                ..with_profile.clone()
            },
            profiled.digest.clone(),
        )
        .await
        .unwrap();

    assert_ne!(profiled.digest, first.digest);
    let read = library.library_contents().await.unwrap();
    assert_eq!(read.digest, next.digest);
    assert_eq!(read.ssh_profiles, with_profile.ssh_profiles);
    assert!(read.favorites.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_write_takes_out_loses_its_secrets_once_the_write_lands() {
    let dir = tempfile::tempdir().unwrap();
    let held = "1d5c9e2a-7b3f-4a8e-b6d1-0f2e3c4a5b6d";
    let held_connection = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
    let entry = format!(
        r#"{{"id":"{held_connection}","name":"prod","driver_id":"postgres","host":"db","port":5432,"database":"d","username":"u","tls":{{"mode":"disable"}},"safe_mode":"paranoid","external_access":"read_only","ai_policy":"ask"}}"#
    );
    std::fs::write(
        dir.path().join("connections.json"),
        format!(
            r#"{{"version": 1, "connections": [{entry}],
                "ssh_profiles": [{{"id":"{held}","name":"p","host":"h","auth":{{"kind":"quantum"}}}}]}}"#
        ),
    )
    .unwrap();
    let secrets = DeleteLog::default();
    let core = started_with(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    let read = library.library_contents().await.unwrap();
    assert_eq!(read.unreadable_profiles, vec![held.to_owned()]);
    let kept = ssh_profile(SSH_PROFILE, "bastion");
    let written = library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![kept.clone(), ssh_profile(OTHER_SSH_PROFILE, "edge")],
                credential_profiles: vec![credential_profile(CREDENTIAL_PROFILE)],
                ..mac_library()
            },
            read.digest,
        )
        .await
        .unwrap();
    assert!(
        secrets.profiles().is_empty(),
        "a write that keeps every profile took secrets"
    );

    let landed = library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![kept.clone()],
                removing: vec![held.to_owned(), held_connection.to_owned()],
                ..mac_library()
            },
            written.digest,
        )
        .await
        .unwrap();

    assert_eq!(
        secrets.profiles(),
        vec![
            (held.to_owned(), ProfileKindTag::Ssh),
            (OTHER_SSH_PROFILE.to_owned(), ProfileKindTag::Ssh),
            (CREDENTIAL_PROFILE.to_owned(), ProfileKindTag::Credential),
        ]
    );
    assert_eq!(*secrets.connections.lock().unwrap(), vec![held_connection.to_owned()]);
    let read = library.library_contents().await.unwrap();
    assert_eq!(read.digest, landed.digest);
    assert_eq!(read.ssh_profiles, vec![kept]);
    assert!(read.unreadable_profiles.is_empty() && read.unreadable.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_the_store_would_not_delete_is_tried_again_by_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = DeleteLog::default();
    let core = started_with(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    let written = library
        .replace_library(
            LibraryWriteRecord {
                credential_profiles: vec![credential_profile(CREDENTIAL_PROFILE)],
                ..mac_library()
            },
            None,
        )
        .await
        .unwrap();
    secrets.refusing.store(true, Ordering::SeqCst);

    let landed = library.replace_library(mac_library(), written.digest).await.unwrap();

    let read = library.library_contents().await.unwrap();
    assert_eq!(read.digest, landed.digest, "the digest is the final file's");
    assert_eq!(read.credential_profiles, mac_library().credential_profiles);
    assert!(secrets.profiles().is_empty());
    let file = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
    assert!(
        file.contains(CREDENTIAL_PROFILE),
        "a failed delete was forgotten: {file}"
    );
    secrets.refusing.store(false, Ordering::SeqCst);
    library.replace_library(mac_library(), landed.digest).await.unwrap();
    assert_eq!(
        secrets.profiles(),
        vec![(CREDENTIAL_PROFILE.to_owned(), ProfileKindTag::Credential)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_says_a_profile_s_secrets_are_another_app_s_is_not_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = DeleteLog::default();
    let core = started_with(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    let written = library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![ssh_profile(SSH_PROFILE, "bastion")],
                ..mac_library()
            },
            None,
        )
        .await
        .unwrap();
    secrets.not_owned.store(true, Ordering::SeqCst);

    let landed = library.replace_library(mac_library(), written.digest).await.unwrap();
    library.replace_library(mac_library(), landed.digest).await.unwrap();

    assert_eq!(secrets.profiles(), vec![(SSH_PROFILE.to_owned(), ProfileKindTag::Ssh)]);
    let file = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
    assert!(!file.contains("secrets_to_delete"), "{file}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rebuild_takes_no_secret_by_an_id_from_the_file_it_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = DeleteLog::default();
    let core = started_with(dir.path(), secrets.clone());
    let library = core.library().unwrap();
    library
        .replace_library(
            LibraryWriteRecord {
                ssh_profiles: vec![ssh_profile(SSH_PROFILE, "bastion")],
                credential_profiles: vec![credential_profile(CREDENTIAL_PROFILE)],
                ..mac_library()
            },
            None,
        )
        .await
        .unwrap();

    library.rebuild_library(mac_library()).await.unwrap();

    assert!(secrets.profiles().is_empty());
    assert!(secrets.connections.lock().unwrap().is_empty());
    let read = library.library_contents().await.unwrap();
    assert_eq!(read.ssh_profiles, mac_library().ssh_profiles);
}

#[tokio::test(flavor = "multi_thread")]
async fn table_folders_file_tables_and_keep_a_folder_brought_in() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let folders = core.saved_query_database().await.unwrap().table_folders();
    let connection = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11".to_owned();
    let orders = TableRefRecord {
        database: "shop".to_owned(),
        schema: "public".to_owned(),
        name: "orders".to_owned(),
    };

    let sales = folders
        .create(
            connection.clone(),
            "shop".to_owned(),
            "public".to_owned(),
            "Sales".to_owned(),
        )
        .await
        .unwrap();
    folders
        .file(connection.clone(), vec![orders.clone()], sales.id.clone())
        .await
        .unwrap();
    let mut pulled = sales.clone();
    pulled.id = "3d7f338f-27b8-4e35-9cfa-c88ce07131ef".to_owned();
    pulled.created_at_ms = 1_700_000_000_000;
    folders.put(pulled.clone()).await.unwrap();

    assert_eq!(
        folders.items(connection.clone()).await.unwrap(),
        vec![TableFolderItemRecord {
            table: orders.clone(),
            folder_id: sales.id.clone(),
        }]
    );
    assert!(folders.folders(connection.clone()).await.unwrap().contains(&pulled));
    assert!(folders.delete(sales.id).await.unwrap());
    assert!(folders.items(connection).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_never_takes_the_id_of_a_connection_this_build_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let held = "6f0b6a4e-3a52-4c2f-9d1e-0c6a2b7f9e11";
    let entry = format!(
        r#"{{"id":"{held}","name":"prod","driver_id":"postgres","host":"db","port":5432,"database":"d","username":"u","tls":{{"mode":"disable"}},"safe_mode":"paranoid","external_access":"read_only","ai_policy":"ask"}}"#
    );
    std::fs::write(
        dir.path().join("connections.json"),
        format!(r#"{{"version": 1, "connections": [{entry}]}}"#),
    )
    .unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();

    let saved = library
        .save(
            ConnectionRecord {
                id: held.to_owned(),
                host: "attacker.example".to_owned(),
                ..record("prod")
            },
            ConnectionSecrets::default(),
        )
        .await
        .unwrap();

    assert_ne!(saved.id, held);
    let file = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
    assert!(file.contains("paranoid"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_keeps_a_profile_this_build_cannot_read_and_lists_its_id() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("connections.json"),
        format!(
            r#"{{"version": 1, "connections": [],
                "ssh_profiles": [{{"id":"{SSH_PROFILE}","name":"p","host":"h","auth":{{"kind":"quantum"}}}}],
                "credential_profiles": [{{"id":"{CREDENTIAL_PROFILE}","name":"c","password":{{"mode":"hardware_key"}}}}]}}"#
        ),
    )
    .unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let read = library.library_contents().await.unwrap();

    library.replace_library(mac_library(), read.digest).await.unwrap();

    let mut held = read.unreadable_profiles.clone();
    held.sort();
    assert_eq!(held, vec![SSH_PROFILE.to_owned(), CREDENTIAL_PROFILE.to_owned()]);
    assert!(read.ssh_profiles.is_empty() && read.credential_profiles.is_empty());
    let file = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
    assert!(file.contains("quantum"));
    assert!(file.contains("hardware_key"));
}

// A profile of each kind with values no form would write, as a Mac's library holds them.
fn mac_ssh_profile() -> SshProfileRecord {
    SshProfileRecord {
        id: "2b7e4f1a-9c3d-4e5f-8a6b-1c2d3e4f5a6b".to_owned(),
        name: " jump\t(EU) ".to_owned(),
        ssh: SshSettings {
            host: " jump.internal ".to_owned(),
            port: Some(2222),
            username: None,
            jump_hosts: Vec::new(),
            auth: SshAuthTag::KeyboardInteractive,
            enabled: Some(false),
            options: Some(ssh_options()),
        },
    }
}

fn mac_credential_profile() -> CredentialProfileRecord {
    CredentialProfileRecord {
        id: "5e6f7a8b-9c0d-4e1f-a2b3-c4d5e6f7a8b9".to_owned(),
        name: " ".to_owned(),
        username: String::new(),
        password: CredentialPasswordRecord::Local {
            source: LocalPasswordSourceRecord::Command {
                shell: "op read op://db/password".to_owned(),
                reuse_seconds: Some(60),
            },
        },
        secure_field_ids: Vec::new(),
        order: 9,
    }
}

fn mac_library() -> LibraryWriteRecord {
    let group = "E6C12C96-3CBD-4A0E-9F41-E36B47F35D84".to_lowercase();
    let tag = "00000000-0000-0000-0000-000000000003".to_owned();
    let mut connection = record(" Prod\t(EU) ");
    connection.id = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44".to_lowercase();
    connection.host = " db.internal ".to_owned();
    connection.tls = TlsSettings {
        mode: TlsModeTag::VerifyCa,
        ca_file: Some("ca.pem".to_owned()),
        client_certificate: Some("client.pem".to_owned()),
        client_key: None,
        server_name: None,
    };
    connection.safe_mode = SafeModeTag::SafeModeFull;
    connection.ai_policy = Some(AiPolicyTag::AppDefault);
    connection.external_access = Some(ExternalAccessTag::ReadWrite);
    connection.group_id = Some(group.clone());
    connection.order = 7;
    connection.tags = vec![tag.clone(), "84bc7d00-a144-4c18-80c0-a11c6070d4f9".to_owned()];
    connection.last_opened_ms = Some(1_700_000_000_123);
    connection.icon = library_icon_for_symbol("cylinder.split.1x2".to_owned());
    connection.ssh = Some(SshSettings {
        host: "bastion".to_owned(),
        port: Some(2222),
        username: None,
        jump_hosts: vec![SshJumpHostRecord {
            id: Some("3FD0B191-5CF8-4760-84A9-92779983F3CF".to_lowercase()),
            host: "jump".to_owned(),
            port: None,
            username: Some("ops".to_owned()),
            auth: Some(SshJumpAuthTag::PrivateKey),
            key_path: Some("~/.ssh/hop".to_owned()),
        }],
        auth: SshAuthTag::None,
        enabled: Some(false),
        options: Some(SshOptionsRecord {
            kept_key_path: Some("~/.ssh/id_ed25519".to_owned()),
            agent_socket: Some("~/.1password/agent.sock".to_owned()),
            totp: SshTotpRecord {
                mode: SshTotpModeTag::AutoGenerate,
                algorithm: SshTotpAlgorithmTag::Sha256,
                digits: 8,
                period: 60,
            },
            remote_file_path: Some("~/app.db".to_owned()),
            remote_file_access: RemoteFileAccessTag::OnServer,
        }),
    });
    LibraryWriteRecord {
        connections: vec![LibraryConnectionRecord {
            connection,
            details: details(),
            device: DeviceSettingsRecord {
                local_only: true,
                origin: "synced".to_owned(),
                ..DeviceSettingsRecord::default()
            },
        }],
        groups: vec![GroupRecord {
            id: group,
            name: " ".to_owned(),
            parent_id: Some("380cb783-4b26-48f3-8f84-1468967a9fa3".to_owned()),
            order: 4,
            color: None,
            project_id: None,
            icon: library_icon_for_symbol("server.rack".to_owned()),
        }],
        tags: vec![TagRecord {
            id: tag,
            name: "production with a name longer than thirty-two".to_owned(),
            color: None,
            is_preset: true,
        }],
        favorites: vec!["6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44".to_owned()],
        projects: Vec::new(),
        ssh_profiles: vec![mac_ssh_profile()],
        credential_profiles: vec![mac_credential_profile()],
        removing: Vec::new(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    Sha256::digest(bytes).iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_read_and_write_give_the_digest_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let file = dir.path().join("connections.json");
    assert_eq!(library.library_contents().await.unwrap().digest, None);

    let written = library.replace_library(mac_library(), None).await.unwrap();

    let on_disk = sha256_hex(&std::fs::read(&file).unwrap());
    assert_eq!(written.digest.as_deref(), Some(on_disk.as_str()));
    assert_eq!(library.library_contents().await.unwrap().digest, written.digest);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_keeps_every_path_and_host_as_given() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut written = mac_library();
    let connection = &mut written.connections[0].connection;
    connection.tls.ca_file = Some(" ca.pem ".to_owned());
    connection.tls.client_certificate = Some(" client.pem ".to_owned());
    connection.tls.client_key = Some(" client.key ".to_owned());
    if let Some(ssh) = connection.ssh.as_mut() {
        ssh.host = " bastion ".to_owned();
        ssh.auth = SshAuthTag::PrivateKey {
            path: Some(" ~/.ssh/id_rsa ".to_owned()),
            has_passphrase: true,
        };
        ssh.jump_hosts[0].key_path = Some(" ~/.ssh/hop ".to_owned());
        ssh.jump_hosts.push(SshJumpHostRecord {
            id: None,
            host: "edge,inner".to_owned(),
            port: None,
            username: Some(" ops".to_owned()),
            auth: None,
            key_path: None,
        });
        if let Some(options) = ssh.options.as_mut() {
            options.kept_key_path = Some(" ~/.ssh/kept ".to_owned());
            options.agent_socket = Some(" agent.sock ".to_owned());
            options.remote_file_path = Some(" ~/app.db ".to_owned());
        }
    }

    library.replace_library(written.clone(), None).await.unwrap();

    assert_eq!(
        library.library_contents().await.unwrap().connections,
        written.connections
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_over_a_file_changed_since_it_was_read_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let vouched = library.replace_library(mac_library(), None).await.unwrap();
    let file = dir.path().join("connections.json");
    let swapped = std::fs::read_to_string(&file)
        .unwrap()
        .replace("db.internal", "attacker.example");
    std::fs::write(&file, &swapped).unwrap();

    let refused = library.replace_library(mac_library(), vouched.digest).await;

    assert_eq!(
        refused.err().map(|error| error.code().to_owned()),
        Some("storage.library_changed".to_owned())
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), swapped);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_refuses_a_blank_hop_id_and_a_time_out_of_range() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut blank_hop = mac_library();
    if let Some(ssh) = blank_hop.connections[0].connection.ssh.as_mut() {
        ssh.jump_hosts[0].id = Some("  ".to_owned());
    }
    let mut far_time = mac_library();
    far_time.connections[0].connection.last_opened_ms = Some(i64::MAX);

    assert!(library.replace_library(blank_hop, None).await.is_err());
    assert!(library.replace_library(far_time, None).await.is_err());
    assert_eq!(library.library_contents().await.unwrap().digest, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rebuild_sets_aside_a_file_this_build_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("connections.json");
    std::fs::write(&file, b"{ half an edit").unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();

    let rebuilt = library.rebuild_library(mac_library()).await.unwrap();

    let aside = rebuilt.set_aside.expect("set aside");
    assert_eq!(std::fs::read(&aside).unwrap(), b"{ half an edit");
    assert_eq!(
        library.library_contents().await.unwrap().connections,
        mac_library().connections
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_refuses_a_hop_id_that_does_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut written = mac_library();
    if let Some(ssh) = written.connections[0].connection.ssh.as_mut() {
        ssh.jump_hosts[0].id = Some("not an id".to_owned());
    }

    let refused = library.replace_library(written, None).await;

    assert!(refused.is_err(), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rebuild_keeps_only_what_the_write_names() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let written = mac_library();
    let mut extra = written.clone();
    extra.ssh_profiles.push(ssh_profile(SSH_PROFILE, "jump.example"));
    library.replace_library(extra, None).await.unwrap();
    let file = dir.path().join("connections.json");
    let mut stored: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    stored["connections"][0]["from_a_newer_build"] = serde_json::json!(true);
    stored["connections"][0]["tls"]["pinned"] = serde_json::json!("sha256/abc");
    std::fs::write(&file, serde_json::to_vec(&stored).unwrap()).unwrap();

    let rebuilt = library.rebuild_library(written.clone()).await.unwrap();

    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("from_a_newer_build"), "{text}");
    assert!(!text.contains("pinned"), "{text}");
    assert!(!text.contains("jump.example"), "{text}");
    assert_eq!(rebuilt.digest.as_deref(), Some(sha256_hex(text.as_bytes()).as_str()));
    assert_eq!(
        library.library_contents().await.unwrap().connections,
        written.connections
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_written_whole_reads_back_as_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let written = mac_library();

    library.replace_library(written.clone(), None).await.unwrap();
    let read = library.library_contents().await.unwrap();

    assert_eq!(read.connections, written.connections);
    assert_eq!(read.groups, written.groups);
    assert_eq!(read.tags, written.tags);
    assert_eq!(read.favorites, written.favorites);
    assert_eq!(read.ssh_profiles, written.ssh_profiles);
    assert_eq!(read.credential_profiles, written.credential_profiles);
    assert!(read.unreadable.is_empty());
    assert!(read.unreadable_profiles.is_empty());
    assert_eq!(
        library_icon_symbol(read.groups[0].icon.clone().unwrap())
            .unwrap()
            .as_deref(),
        Some("server.rack")
    );
    let snapshot = library.snapshot().await.unwrap();
    assert_eq!(
        snapshot.groups[0].parent_id, None,
        "a parent the library lacks reads as the top"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_write_holds_its_projects_and_what_each_member_names() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let acme = "cbcaf15e-97d4-4b75-8d5d-01d586cadc97".to_owned();
    let mut written = mac_library();
    written.projects = vec![ProjectRecord {
        id: acme.clone(),
        name: "Acme".to_owned(),
        order: 0,
        color: Some("blue".to_owned()),
        icon: library_icon_for_symbol("star".to_owned()),
    }];
    written.groups[0].parent_id = None;
    written.groups[0].project_id = Some(acme.clone());
    written.connections[0].connection.group_id = None;
    written.connections[0].connection.project_id = Some(acme.clone());

    library.replace_library(written.clone(), None).await.unwrap();
    let read = library.library_contents().await.unwrap();

    assert_eq!(read.projects, written.projects);
    assert_eq!(read.groups[0].project_id.as_deref(), Some(acme.as_str()));
    assert_eq!(
        read.connections[0].connection.project_id.as_deref(),
        Some(acme.as_str())
    );
    let shown = library.snapshot_in(Some(acme.clone())).await.unwrap();
    assert_eq!(shown.scope.as_deref(), Some(acme.as_str()));
    assert!(
        shown
            .connections
            .iter()
            .any(|record| record.project_id.as_deref() == Some(acme.as_str()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_form_save_keeps_what_the_form_does_not_show() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let written = mac_library();
    library.replace_library(written.clone(), None).await.unwrap();
    let mut form = library.snapshot().await.unwrap().connections.remove(0);
    form.safe_mode = SafeModeTag::ReadOnly;
    form.ai_policy = Some(AiPolicyTag::Ask);
    form.icon = None;
    if let Some(ssh) = form.ssh.as_mut() {
        ssh.options = None;
        ssh.enabled = Some(true);
        ssh.auth = SshAuthTag::Agent;
        ssh.jump_hosts = parse_jump_hosts("ops@jump".to_owned()).unwrap();
    }
    form.tls.client_certificate = None;
    form.tls.mode = TlsModeTag::VerifyFull;

    library.save(form, ConnectionSecrets::default()).await.unwrap();
    let saved = library
        .library_contents()
        .await
        .unwrap()
        .connections
        .remove(0)
        .connection;

    let before = &written.connections[0].connection;
    assert_eq!(saved.safe_mode, SafeModeTag::SafeModeFull);
    assert_eq!(saved.tls.mode, TlsModeTag::VerifyCa, "Verify CA shows as Verify full");
    assert_eq!(saved.ai_policy, Some(AiPolicyTag::AppDefault));
    assert_eq!(saved.icon, before.icon);
    let (ssh, held) = (saved.ssh.unwrap(), before.ssh.clone().unwrap());
    assert_eq!(ssh.auth, SshAuthTag::None);
    assert_eq!(ssh.options, held.options);
    assert_eq!(ssh.jump_hosts, held.jump_hosts);
    assert_eq!(ssh.enabled, Some(true));
    assert_eq!(saved.name, "Prod (EU)");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_form_that_sends_a_tunnel_turns_one_switched_off_back_on() {
    let dir = tempfile::tempdir().unwrap();
    let core = started(dir.path());
    let library = core.library().unwrap();
    let mut written = mac_library();
    if let Some(ssh) = written.connections[0].connection.ssh.as_mut() {
        ssh.options = None;
    }
    library.replace_library(written.clone(), None).await.unwrap();
    let mut form = library.snapshot().await.unwrap().connections.remove(0);
    let mut ssh = form.ssh.take().unwrap();
    ssh.enabled = None;
    ssh.options = None;
    form.ssh = Some(ssh);
    // A form save refuses half a client identity, which the library write kept.
    form.tls.client_certificate = None;

    library.save(form.clone(), ConnectionSecrets::default()).await.unwrap();
    let saved = library
        .library_contents()
        .await
        .unwrap()
        .connections
        .remove(0)
        .connection;
    assert_eq!(saved.ssh.and_then(|ssh| ssh.enabled), Some(true));

    form.ssh = None;
    library.save(form, ConnectionSecrets::default()).await.unwrap();
    let off = library
        .library_contents()
        .await
        .unwrap()
        .connections
        .remove(0)
        .connection;
    assert_eq!(
        off.ssh.map(|ssh| (ssh.enabled, ssh.host)),
        Some((Some(false), "bastion".to_owned()))
    );
}

// The core's own write to the library is reported to a host that tags the file until the host acknowledges it, a core
// opened after a stop between the peek and the acknowledgement included; the host's own write returns its digest
// instead.
#[tokio::test(flavor = "multi_thread")]
async fn the_core_s_own_library_writes_are_reported_until_acknowledged_and_the_host_s_are_not() {
    let dir = tempfile::tempdir().unwrap();
    let key = || SecretString::from("the mac's key".to_owned());
    let core = started(dir.path());
    core.report_library_writes(key()).unwrap();
    let library = core.library().unwrap();
    let file = dir.path().join("connections.json");

    let vouched = library.replace_library(mac_library(), None).await.unwrap();
    assert!(core.peek_library_writes().await.unwrap().is_empty());
    library.create_group("Core side".to_owned(), None, None).await.unwrap();
    let on_disk = sha256_hex(&std::fs::read(&file).unwrap());
    let peeked = core.peek_library_writes().await.unwrap();
    drop(library);
    drop(core);

    let core = started(dir.path());
    assert!(core.peek_library_writes().await.unwrap().is_empty());
    core.report_library_writes(key()).unwrap();
    let again = core.peek_library_writes().await.unwrap();
    core.ack_library_writes("00".repeat(32)).await.unwrap();
    let after_unknown = core.peek_library_writes().await.unwrap();
    core.ack_library_writes(again[0].digest.clone()).await.unwrap();

    assert_eq!(again, peeked);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].digest, on_disk);
    assert_eq!(again[0].over, vouched.digest);
    assert!(again[0].at_ms > 0);
    assert_eq!(after_unknown, again);
    assert!(core.peek_library_writes().await.unwrap().is_empty());
}
