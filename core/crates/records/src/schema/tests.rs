use serde_json::json;
use tablepro_core::{ClientIdentity, NetworkOptions, TlsConfig};
use tablepro_storage::query_history::{Entry, RunDetails};
use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{
    ConnectionDetails, ConnectionGroup, ConnectionProject, ConnectionTag, CredentialPassword, CredentialProfile,
    DeviceOnly, FavouriteDatabase, FavouriteTable, SavedConnection, SavedQueryFolder, SavedSshAuth, SavedSshConfig,
    SshJumpHost, SshProfile, SshRemoteFile, SshTotp, TableFolder, TableFolderItem, TableRef, TableScope,
};

use super::model::{MODELS, Target, model};
use super::*;
use crate::secret_key::is_secret_key;
use crate::settings;

fn pushed_paths(fields: &'static [Field], prefix: &str, found: &mut Vec<String>) {
    for field in fields.iter().filter(|field| field.class.is_pushed()) {
        let path = if prefix.is_empty() {
            field.key.to_owned()
        } else {
            format!("{prefix}.{}", field.key)
        };
        found.push(path.clone());
        if let Some(inner) = nested(&field.ty) {
            pushed_paths(inner, &path, found);
        }
    }
}

// 0051, What syncs: every key a wire schema names passes the server's secret rule, so no field is refused by name.
#[test]
fn every_pushed_key_of_every_kind_passes_the_servers_secret_rule() {
    let mut checked = 0;
    for kind in Kind::ALL {
        let mut paths = Vec::new();
        pushed_paths(schema(kind).fields, "", &mut paths);
        for path in paths {
            let key = path.rsplit('.').next().unwrap_or(&path);
            assert!(!is_secret_key(key), "{kind}: {path}");
            checked += 1;
        }
    }
    let mut entry = Vec::new();
    pushed_paths(HISTORY_ENTRY, "", &mut entry);
    for path in entry {
        assert!(!is_secret_key(&path), "history entry: {path}");
    }
    assert!(checked > 150, "{checked}");
}

#[test]
fn every_option_of_every_settings_registry_passes_the_secret_rule() {
    for kind in [
        Kind::MacosSettings,
        Kind::IosSettings,
        Kind::LinuxSettings,
        Kind::WindowsSettings,
    ] {
        let registry = settings::registry(kind).expect("a registry");
        for category in registry.categories {
            let mut paths = Vec::new();
            pushed_paths(category.document.options(), "", &mut paths);
            for path in paths {
                let key = path.rsplit('.').next().unwrap_or(&path);
                assert!(!is_secret_key(key), "{kind} {:?}: {path}", category.id);
            }
        }
    }
}

// The core's own `has_passphrase` would be refused; it goes as `passphrase_stored`.
#[test]
fn the_cores_passphrase_flag_is_renamed_on_the_wire() {
    assert!(is_secret_key("has_passphrase"));
    let target = model("SavedConnection")
        .and_then(|model| {
            model
                .members
                .iter()
                .find(|(member, _)| *member == "ssh.auth.has_passphrase")
        })
        .map(|(_, target)| *target);

    assert_eq!(target, Some(Target::Wire("ssh_config.passphrase_stored")));
}

fn resolve(kind: Kind, path: &str) -> Option<&'static Field> {
    let mut fields = if kind == Kind::HistoryEntry {
        HISTORY_ENTRY
    } else {
        schema(kind).fields
    };
    let mut found = None;
    for step in path.split('.') {
        let field = fields.iter().find(|field| field.key == step)?;
        fields = nested(&field.ty).unwrap_or(&[]);
        found = Some(field);
    }
    found
}

// Each core model member lands on a wire member with a class, or is marked as staying on the device.
#[test]
fn every_member_of_every_core_model_has_a_place_on_the_wire() {
    for model in MODELS {
        for (member, target) in model.members {
            if let Target::Wire(path) = target {
                let field = resolve(model.kind, path).unwrap_or_else(|| panic!("{}: {member} -> {path}", model.name));
                assert!(field.class.is_pushed(), "{}: {member}", model.name);
            }
        }
    }
}

fn members(name: &str) -> Vec<&'static str> {
    let mut members: Vec<&str> = model(name)
        .expect("a model")
        .members
        .iter()
        .map(|(member, _)| *member)
        .collect();
    members.sort_unstable();
    members
}

fn sorted(mut names: Vec<&'static str>) -> Vec<&'static str> {
    names.sort_unstable();
    names
}

// Each destructuring below lists every member, so a store that gains one stops this compiling until the member is
// classed.
// Never called: it compiles only while it names every member.
fn exhaustive_connection(connection: SavedConnection) {
    let SavedConnection {
        id: _,
        name: _,
        driver_id: _,
        host: _,
        port: _,
        database: _,
        username: _,
        tls,
        safe_mode: _,
        external_access: _,
        ai_policy: _,
        query_timeout_secs: _,
        auth_mode: _,
        ssh,
        last_opened_at: _,
        color: _,
        group_id: _,
        project_id: _,
        order: _,
        tags: _,
        icon: _,
        options,
        details,
        device,
        unknown: _,
    } = connection;
    let ConnectionDetails {
        startup_sql: _,
        ai_rules: _,
        ai_allowed_tools: _,
        ssh_profile_id: _,
        ssh_route: _,
        credential_profile_id: _,
        credential_reference: _,
        redis_database: _,
        additional_fields: _,
    } = details;
    let DeviceOnly {
        local_only: _,
        is_sample: _,
        origin: _,
        password_source: _,
        cloudflare_tunnel: _,
        cloud_sql_proxy: _,
        socks_proxy: _,
        tunnel_command: _,
        tls_mode_unsettled: _,
        ssh_profile_unlinked: _,
        recorded_database: _,
    } = device;
    let TlsConfig {
        mode: _,
        ca_file: _,
        client_identity,
        server_name: _,
        unknown: _,
    } = tls;
    if let Some(ClientIdentity { certificate: _, key: _ }) = client_identity {}
    let NetworkOptions {
        dns_seed_list: _,
        auth_database: _,
        replica_set: _,
        more_hosts: _,
        channel_binding: _,
        oracle: _,
    } = options;
    if let Some(ssh) = ssh {
        exhaustive_ssh(ssh);
    }
}

fn exhaustive_ssh(ssh: SavedSshConfig) {
    let SavedSshConfig {
        enabled: _,
        host: _,
        port: _,
        username: _,
        jump_hosts,
        auth,
        kept_key_path: _,
        agent_socket: _,
        totp:
            SshTotp {
                mode: _,
                algorithm: _,
                digits: _,
                period: _,
            },
        remote_file: SshRemoteFile { path: _, access: _ },
        unknown: _,
    } = ssh;
    for hop in jump_hosts {
        let SshJumpHost {
            id: _,
            host: _,
            port: _,
            username: _,
            auth: _,
            key_path: _,
        } = hop;
    }
    match auth {
        SavedSshAuth::PrivateKey {
            path: _,
            has_passphrase: _,
        }
        | SavedSshAuth::Agent
        | SavedSshAuth::Password
        | SavedSshAuth::KeyboardInteractive
        | SavedSshAuth::None => {}
    }
}

#[test]
fn the_connection_table_names_every_member_the_store_holds() {
    let _ = exhaustive_connection;
    assert_eq!(
        members("SavedConnection"),
        sorted(vec![
            "id",
            "name",
            "driver_id",
            "host",
            "port",
            "database",
            "username",
            "tls.mode",
            "tls.ca_file",
            "tls.client_identity.certificate",
            "tls.client_identity.key",
            "tls.server_name",
            "tls.unknown",
            "safe_mode",
            "external_access",
            "ai_policy",
            "query_timeout_secs",
            "auth_mode",
            "ssh",
            "ssh.enabled",
            "ssh.host",
            "ssh.port",
            "ssh.username",
            "ssh.jump_hosts.id",
            "ssh.jump_hosts.host",
            "ssh.jump_hosts.port",
            "ssh.jump_hosts.username",
            "ssh.jump_hosts.auth",
            "ssh.jump_hosts.key_path",
            "ssh.auth.kind",
            "ssh.auth.path",
            "ssh.auth.has_passphrase",
            "ssh.kept_key_path",
            "ssh.agent_socket",
            "ssh.totp.mode",
            "ssh.totp.algorithm",
            "ssh.totp.digits",
            "ssh.totp.period",
            "ssh.remote_file.path",
            "ssh.remote_file.access",
            "ssh.unknown",
            "last_opened_at",
            "color",
            "group_id",
            "project_id",
            "order",
            "tags",
            "icon",
            "options.dns_seed_list",
            "options.auth_database",
            "options.replica_set",
            "options.more_hosts",
            "options.channel_binding",
            "details.startup_sql",
            "details.ai_rules",
            "details.ai_allowed_tools",
            "details.ssh_profile_id",
            "details.ssh_route",
            "details.credential_profile_id",
            "details.credential_reference",
            "details.redis_database",
            "details.additional_fields",
            "device.local_only",
            "device.is_sample",
            "device.origin",
            "device.password_source",
            "device.cloudflare_tunnel",
            "device.cloud_sql_proxy",
            "device.socks_proxy",
            "device.tunnel_command",
            "device.tls_mode_unsettled",
            "device.ssh_profile_unlinked",
            "device.recorded_database",
            "unknown",
        ])
    );
}

#[test]
fn the_ssh_profile_table_names_every_member_the_store_holds() {
    let exhaustive = |profile: SshProfile| {
        let SshProfile { id: _, name: _, ssh } = profile;
        exhaustive_ssh(ssh);
    };
    let _ = exhaustive;
    assert_eq!(
        members("SshProfile"),
        sorted(vec![
            "id",
            "name",
            "ssh.enabled",
            "ssh.host",
            "ssh.port",
            "ssh.username",
            "ssh.jump_hosts.id",
            "ssh.jump_hosts.host",
            "ssh.jump_hosts.port",
            "ssh.jump_hosts.username",
            "ssh.jump_hosts.auth",
            "ssh.jump_hosts.key_path",
            "ssh.auth.kind",
            "ssh.auth.path",
            "ssh.auth.has_passphrase",
            "ssh.kept_key_path",
            "ssh.agent_socket",
            "ssh.totp.mode",
            "ssh.totp.algorithm",
            "ssh.totp.digits",
            "ssh.totp.period",
            "ssh.remote_file.path",
            "ssh.remote_file.access",
            "ssh.unknown",
        ])
    );
}

#[test]
fn the_profile_and_table_folder_tables_name_every_member_the_store_holds() {
    let exhaustive = |credential: CredentialProfile, folder: TableFolder, item: TableFolderItem| {
        let CredentialProfile {
            id: _,
            name: _,
            username: _,
            password,
            secure_field_ids: _,
            order: _,
            unknown: _,
        } = credential;
        match password {
            CredentialPassword::Stored
            | CredentialPassword::Prompt
            | CredentialPassword::Pgpass
            | CredentialPassword::Reference { reference: _ }
            | CredentialPassword::Local { source: _ } => {}
        }
        let TableFolder {
            id: _,
            scope:
                TableScope {
                    connection_id: _,
                    database: _,
                    schema: _,
                },
            name: _,
            created_at_ms: _,
            updated_at_ms: _,
        } = folder;
        let TableFolderItem {
            table:
                TableRef {
                    connection_id: _,
                    database: _,
                    schema: _,
                    name: _,
                },
            folder_id: _,
        } = item;
    };
    let _ = exhaustive;
    assert_eq!(
        members("CredentialProfile"),
        sorted(vec![
            "id",
            "name",
            "username",
            "password.mode",
            "password.reference",
            "password.source",
            "secure_field_ids",
            "order",
            "unknown",
        ])
    );
    assert_eq!(
        members("TableFolder"),
        sorted(vec![
            "id",
            "scope.connection_id",
            "scope.database",
            "scope.schema",
            "name",
            "created_at_ms",
            "updated_at_ms",
        ])
    );
    assert_eq!(
        members("TableFolderItem"),
        sorted(vec![
            "table.connection_id",
            "table.database",
            "table.schema",
            "table.name",
            "folder_id",
        ])
    );
}

#[test]
fn the_group_and_tag_tables_name_every_member_the_store_holds() {
    let exhaustive_group = |group: ConnectionGroup| {
        let ConnectionGroup {
            id: _,
            name: _,
            parent_id: _,
            project_id: _,
            order: _,
            color: _,
            icon: _,
        } = group;
    };
    let _ = exhaustive_group;
    assert_eq!(
        members("ConnectionGroup"),
        sorted(vec!["id", "name", "parent_id", "project_id", "order", "color", "icon"])
    );

    let exhaustive_project = |project: ConnectionProject| {
        let ConnectionProject {
            id: _,
            name: _,
            order: _,
            color: _,
            icon: _,
        } = project;
    };
    let _ = exhaustive_project;
    assert_eq!(
        members("ConnectionProject"),
        sorted(vec!["id", "name", "order", "color", "icon"])
    );

    let exhaustive_tag = |tag: ConnectionTag| {
        let ConnectionTag {
            id: _,
            name: _,
            color: _,
            is_preset: _,
        } = tag;
    };
    let _ = exhaustive_tag;
    assert_eq!(
        members("ConnectionTag"),
        sorted(vec!["id", "name", "color", "is_preset"])
    );
}

#[test]
fn the_favourite_tables_name_every_member_the_store_holds() {
    let exhaustive_favourites = |table: FavouriteTable, database: FavouriteDatabase| {
        let FavouriteTable {
            connection_id: _,
            database: _,
            schema: _,
            name: _,
        } = table;
        let FavouriteDatabase {
            connection_id: _,
            database: _,
            environment: _,
        } = database;
    };
    let _ = exhaustive_favourites;
    assert_eq!(
        members("FavouriteTable"),
        sorted(vec!["connection_id", "database", "schema", "name"])
    );
    assert_eq!(
        members("FavouriteDatabase"),
        sorted(vec!["connection_id", "database", "environment"])
    );
}

#[test]
fn the_saved_query_tables_name_every_member_the_store_holds() {
    let exhaustive_queries = |query: SavedQuery, folder: SavedQueryFolder| {
        let SavedQuery {
            id: _,
            name: _,
            query: _,
            connection_id: _,
            connection_name: _,
            keyword: _,
            folder_id: _,
            order: _,
            created_at: _,
            updated_at: _,
        } = query;
        let SavedQueryFolder {
            id: _,
            connection_id: _,
            name: _,
            parent_id: _,
            order: _,
            created_at: _,
            updated_at: _,
        } = folder;
    };
    let _ = exhaustive_queries;
    assert_eq!(
        members("SavedQuery"),
        sorted(vec![
            "id",
            "name",
            "query",
            "connection_id",
            "connection_name",
            "keyword",
            "folder_id",
            "order",
            "created_at",
            "updated_at",
        ])
    );
    assert_eq!(
        members("SavedQueryFolder"),
        sorted(vec![
            "id",
            "connection_id",
            "name",
            "parent_id",
            "order",
            "created_at",
            "updated_at"
        ])
    );
}

#[test]
fn the_history_table_names_every_member_the_store_holds() {
    let exhaustive_entry = |entry: Entry| {
        let Entry {
            id: _,
            record_id: _,
            query: _,
            driver_id: _,
            connection_id: _,
            connection_name: _,
            executed_at: _,
            duration_us: _,
            rows_affected: _,
            success: _,
            cancelled: _,
            pinned: _,
            error: _,
            details,
        } = entry;
        let RunDetails {
            database: _,
            schema: _,
            source: _,
            statement_type: _,
            first_row_us: _,
            server_us: _,
            fingerprint: _,
        } = details;
    };
    let _ = exhaustive_entry;
    assert_eq!(
        members("query_history::Entry"),
        sorted(vec![
            "id",
            "record_id",
            "query",
            "driver_id",
            "connection_id",
            "connection_name",
            "executed_at",
            "duration_us",
            "rows_affected",
            "success",
            "cancelled",
            "pinned",
            "error",
            "details.database",
            "details.schema",
            "details.source",
            "details.statement_type",
            "details.first_row_us",
            "details.server_us",
            "details.fingerprint",
        ])
    );
}

#[test]
fn a_member_no_schema_names_is_content_and_waits_for_approval() {
    let connection = schema(Kind::Connection);

    assert_eq!(connection.role("from_a_newer_build"), Role::Content);
    assert_eq!(
        connection.class("from_a_newer_build"),
        Class::Approval(Approval::Always)
    );
    assert_eq!(connection.role("sort_order"), Role::Placement);
    assert_eq!(connection.role("group_id"), Role::Placement);
    assert_eq!(connection.role("is_favorite"), Role::Placement);
    assert_eq!(connection.role("name"), Role::Content);
    assert_eq!(schema(Kind::TableFolderItem).role("folder_id"), Role::Placement);
    assert_eq!(schema(Kind::SavedQuery).role("folder_id"), Role::Placement);
    assert_eq!(schema(Kind::Group).role("parent_id"), Role::Placement);
    assert_eq!(schema(Kind::LibraryFolder).role("parent_client_id"), Role::Placement);
}

// 0044: a lower safe mode level and a looser AI policy wait; the other way is applied.
#[test]
fn a_looser_value_waits_and_a_stricter_one_applies() {
    let safe_mode = schema(Kind::Connection).class("safe_mode_level");
    let Class::Approval(rule) = safe_mode else {
        panic!("safe mode is approval-required");
    };

    assert!(rule.waits(Some(&json!("readOnly")), Some(&json!("silent"))));
    assert!(!rule.waits(Some(&json!("silent")), Some(&json!("alertFull"))));
    assert!(rule.waits(Some(&json!("silent")), Some(&json!("fromTheFuture"))));
    assert!(rule.waits(Some(&json!("alert")), None));
    assert!(!rule.waits(Some(&json!("alert")), Some(&json!("alert"))));
    // A member first set: only the strictest value goes in unasked.
    assert!(rule.waits(None, Some(&json!("silent"))));
    assert!(!rule.waits(None, Some(&json!("readOnly"))));
    for (order, loosest) in [(AI_POLICIES, "alwaysAllow"), (EXTERNAL_ACCESS, "readWrite")] {
        assert!(Approval::Looser(order).waits(None, Some(&json!(loosest))), "{loosest}");
    }
    assert!(Approval::Looser(&["ask", "edit", "agent"]).waits(None, Some(&json!("agent"))));
    let Class::Approval(access) = schema(Kind::Connection).class("external_access") else {
        panic!("external access is approval-required");
    };
    assert!(access.waits(Some(&json!("readOnly")), Some(&json!("readWrite"))));
    assert!(!access.waits(Some(&json!("readWrite")), Some(&json!("blocked"))));
    assert!(Approval::WhenOn.waits(Some(&json!(false)), Some(&json!(true))));
    assert!(!Approval::WhenOn.waits(Some(&json!(true)), Some(&json!(false))));
    assert!(Approval::WhenHigher.waits(Some(&json!(10)), Some(&json!(50))));
    assert!(!Approval::WhenHigher.waits(Some(&json!(50)), Some(&json!(10))));
}

#[test]
fn destinations_scripts_and_allowlists_wait_and_names_apply() {
    let connection = schema(Kind::Connection);
    for key in [
        "type",
        "host",
        "port",
        "database",
        "username",
        "ssh_config",
        "ssl_config",
        "ssh_route",
        "startup_commands",
        "ai_rules",
        "ai_always_allowed_tools",
        "credential_reference",
    ] {
        assert!(matches!(connection.class(key), Class::Approval(_)), "{key}");
    }
    for key in ["name", "color", "sort_order", "tag_ids", "query_timeout_seconds"] {
        assert_eq!(connection.class(key), Class::Inert, "{key}");
    }
    assert_eq!(connection.class("password_source"), Class::DeviceOnly);
    assert_eq!(schema(Kind::LibraryConnection).class("startupCommands"), Class::Dropped);
}

// 0126: a team's tunnel preset waits member by member; its command line and executable never come from a team.
#[test]
fn a_team_tunnel_preset_waits_member_by_member_and_its_command_and_executable_are_dropped() {
    let library = schema(Kind::LibraryConnection);
    let tunnel = library.field("tunnelCommand").expect("the tunnel member");
    let members = nested(&tunnel.ty).expect("an object");
    let class = |key: &str| members.iter().find(|field| field.key == key).map(|field| field.class);

    assert_eq!(tunnel.class, Class::Approval(Approval::Always));
    for key in [
        "method",
        "kubernetesNamespace",
        "kubernetesResource",
        "kubernetesContext",
        "awsTargetKind",
        "awsTarget",
        "awsTagKey",
        "awsTagValue",
        "awsProfile",
        "awsRegion",
    ] {
        assert_eq!(class(key), Some(Class::Approval(Approval::Always)), "{key}");
    }
    for key in ["command", "executablePath"] {
        assert_eq!(class(key), Some(Class::Dropped), "{key}");
    }
    assert_eq!(members.len(), 12);
}

// A driver's field takes the class its driver declares; a team drops scripts on pull (0051, What syncs).
#[test]
fn a_driver_field_is_classed_by_the_trust_its_driver_declares() {
    assert_eq!(
        entry_class(Scope::Personal, Some("setting")),
        Class::Approval(Approval::Always)
    );
    assert_eq!(
        entry_class(Scope::Personal, Some("destination")),
        Class::Approval(Approval::Always)
    );
    assert_eq!(
        entry_class(Scope::Personal, Some("ownDevices")),
        Class::Approval(Approval::Always)
    );
    assert_eq!(entry_class(Scope::Team, Some("ownDevices")), Class::Dropped);
    assert_eq!(entry_class(Scope::Personal, Some("secret")), Class::DeviceOnly);
    assert_eq!(entry_class(Scope::Personal, None), Class::Approval(Approval::Always));
}

// 0051, Key object bodies.
#[test]
fn key_object_bodies_name_exactly_the_members_0051_lists() {
    let keys = |kind: Kind| -> Vec<&str> { schema(kind).fields.iter().map(|field| field.key).collect() };

    assert_eq!(
        keys(Kind::KeyAccount),
        ["suite", "kind", "ik", "ask", "aek", "sig", "replace_sig"]
    );
    assert_eq!(keys(Kind::KeyMember), keys(Kind::KeyAccount));
    assert_eq!(keys(Kind::KeyDevice), ["suite", "dek", "dsk", "sig"]);
    assert_eq!(keys(Kind::KeyRecovery), ["suite", "nonce", "ct"]);
    assert_eq!(
        keys(Kind::KeyReset),
        ["suite", "av", "key_device", "account", "device", "recovery"]
    );
    assert_eq!(keys(Kind::KeyCancel), ["suite", "sig"]);
    assert_eq!(keys(Kind::KeyRequest), ["suite", "key_device", "dek", "dsk", "commit"]);
    assert_eq!(keys(Kind::KeySas), ["suite", "key_device", "dek", "dsk", "r", "reason"]);
    assert_eq!(
        keys(Kind::KeyVersion),
        ["suite", "start", "kid", "signer", "signer_av", "sig"]
    );
    assert_eq!(
        keys(Kind::KeyWrap),
        ["suite", "enc", "ct", "wrapper", "wrapper_av", "wrapper_device", "sig"]
    );
    assert_eq!(keys(Kind::KeyRing), ["suite", "nonce", "ct"]);
    assert_eq!(keys(Kind::SecretEnvelope), ["suite", "kv", "nonce", "ct"]);
    assert_eq!(keys(Kind::HistoryEntry), ["suite", "kv", "nonce", "ct"]);
}

#[test]
fn the_team_librarys_folder_and_query_keep_the_keys_the_facade_reads() {
    let keys = |kind: Kind| -> Vec<&str> { schema(kind).fields.iter().map(|field| field.key).collect() };

    assert_eq!(keys(Kind::LibraryFolder), ["name", "parent_client_id", "sort_order"]);
    assert_eq!(
        keys(Kind::LibraryQuery),
        [
            "name",
            "query",
            "keyword",
            "folder_client_id",
            "connection_client_id",
            "sort_order"
        ]
    );
}

#[test]
fn a_value_of_the_wrong_shape_does_not_conform() {
    let connection = schema(Kind::Connection);
    let ty = |key: &str| connection.field(key).map(|field| field.ty).expect("a field");

    assert!(conforms(&ty("port"), &json!(5432)));
    assert!(!conforms(&ty("port"), &json!("5432")));
    assert!(conforms(&ty("tag_ids"), &json!(["A", "B"])));
    assert!(!conforms(&ty("tag_ids"), &json!([1])));
    assert!(conforms(
        &ty("ssh_config"),
        &json!({"host": "h", "port": 22, "unknown": [1]})
    ));
    assert!(!conforms(&ty("ssh_config"), &json!({"port": "22"})));
    assert!(conforms(
        &ty("additional_fields"),
        &json!([{"id": "mongoAuthSource", "value": "admin"}])
    ));
    assert!(!conforms(
        &ty("additional_fields"),
        &json!({"mongoAuthSource": "admin"})
    ));
}

#[test]
fn every_schema_path_is_unique() {
    for kind in Kind::ALL {
        let all = paths(schema(kind).fields);
        let mut unique = all.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len(), "{kind}");
    }
}

#[test]
fn libsql_and_turso_map_to_the_libsql_driver_and_not_a_file_engine() {
    assert_eq!(wire_type("libsql"), "libSQL");
    assert_eq!(core_driver("libSQL"), "libsql");
    assert_eq!(core_driver("Turso"), "libsql");
    assert!(!opens_a_file("libSQL"));
    assert!(!opens_a_file("Turso"));
}
