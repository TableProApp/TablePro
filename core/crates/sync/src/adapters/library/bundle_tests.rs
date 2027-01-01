// Bundles as the Mac's `ConnectionBundleExporter.teamShareableSettings` writes them, so a team copy a beta Mac published
// reads the same here and goes back out byte for byte, less the paths on the device that wrote it.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tablepro_core::TlsMode;
use tablepro_storage::{AwsTargetKind, EngineNames, TunnelCommand, TunnelCommandMethod};
use uuid::Uuid;

use super::{DriverNames, team_bundle, team_connection, team_copy_reads};

const ID: &str = "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C44";
const PROFILE: &str = "0F6C2A1E-6B3D-4D8E-9A51-3D7E2B1F0C44";

fn id() -> Uuid {
    Uuid::parse_str(ID).unwrap()
}

fn read(bundle: &Value) -> tablepro_storage::SavedConnection {
    team_connection(id(), bundle, DriverNames::Mac)
}

fn round_trip(bundle: &Value) -> Value {
    team_bundle(&read(bundle), None, DriverNames::Mac)
}

// A plain connection: no tunnel, no TLS, the defaults left out.
fn plain() -> Value {
    json!({
        "name": "Shop", "host": "db.internal", "port": 5432, "database": "shop", "username": "app",
        "type": "PostgreSQL",
    })
}

// Every member the builder writes, each away from its default.
fn full() -> Value {
    json!({
        "name": "Orders", "host": "db.team", "port": 3306, "database": "orders", "username": "ro", "type": "MySQL",
        "sshConfig": {
            "enabled": true, "host": "bastion", "port": 2222, "username": "ops", "authMethod": "Private Key",
            "privateKeyPath": "~/.ssh/id_ed25519", "agentSocketPath": "",
            "jumpHosts": [{"host": "edge", "port": 22, "username": "a", "authMethod": "SSH Agent", "privateKeyPath": ""}],
            "totpMode": "auto_generate", "totpAlgorithm": "SHA256", "totpDigits": 8, "totpPeriod": 60,
            "remoteFilePath": "/srv/app.db", "remoteFileAccess": "onServer",
        },
        "sslConfig": {
            "mode": "Verify CA", "caCertificatePath": "~/certs/ca.pem", "clientCertificatePath": "",
            "clientKeyPath": "",
        },
        "color": "Blue", "iconName": "server.rack", "safeModeLevel": "alertFull", "aiPolicy": "askEachTime",
        "connectTimeoutSeconds": 30, "queryTimeoutSeconds": 120, "additionalFields": {"bqLocation": "EU"},
        "redisDatabase": 3,
    })
}

// `full()` with no path on the device that wrote it: the key, agent socket and TLS members empty, as the Mac's decoder
// needs them, and no SSH profile.
fn full_without_device_paths() -> Value {
    let mut bundle = full();
    bundle["sshConfig"]["privateKeyPath"] = json!("");
    bundle["sshConfig"]["agentSocketPath"] = json!("");
    bundle["sshConfig"]["jumpHosts"][0]["privateKeyPath"] = json!("");
    bundle["sslConfig"]["caCertificatePath"] = json!("");
    bundle
}

#[test]
fn a_bundle_the_mac_writes_reads_and_goes_back_out_unchanged() {
    assert_eq!(round_trip(&plain()), plain());
    assert_eq!(round_trip(&full()), full_without_device_paths());
    assert_eq!(round_trip(&full_without_device_paths()), full_without_device_paths());
}

#[test]
fn a_full_bundle_reads_into_the_saved_connection_s_members() {
    let saved = read(&full());

    assert_eq!(saved.id, id());
    assert_eq!(
        (
            saved.name.as_str(),
            saved.host.as_str(),
            saved.port,
            saved.driver_id.as_str()
        ),
        ("Orders", "db.team", 3306, "MySQL")
    );
    let ssh = saved.ssh.as_ref().expect("a tunnel");
    assert!(ssh.enabled);
    assert_eq!(ssh.host, "bastion");
    assert_eq!(ssh.jump_hosts.len(), 1);
    assert_eq!(saved.tls.mode, tablepro_core::TlsMode::VerifyCa);
    assert_eq!(saved.safe_mode, tablepro_core::SafeModeLevel::AlertFull);
    assert_eq!(saved.query_timeout_secs, Some(120));
    assert_eq!(
        saved
            .details
            .additional_fields
            .get("connectTimeoutSeconds")
            .map(String::as_str),
        Some("30")
    );
    assert_eq!(saved.details.redis_database, Some(3));
    assert!(saved.tags.is_empty() && saved.group_id.is_none() && saved.project_id.is_none());
}

fn tunnel(method: TunnelCommandMethod) -> TunnelCommand {
    TunnelCommand {
        method,
        command: "/usr/bin/env TOKEN=x nc db ${LOCAL_PORT}".to_owned(),
        executable_path: "/Users/ada/bin/tool".to_owned(),
        kubernetes_namespace: "db".to_owned(),
        kubernetes_resource: "svc/postgres".to_owned(),
        kubernetes_context: "prod".to_owned(),
        aws_target_kind: AwsTargetKind::Instance,
        aws_target: "i-0123456789abcdef0".to_owned(),
        aws_tag_key: "Name".to_owned(),
        aws_tag_value: "bastion".to_owned(),
        aws_profile: "work".to_owned(),
        aws_region: "eu-west-1".to_owned(),
        unknown: BTreeMap::from([("newer".to_owned(), json!("x"))]),
    }
}

fn publishing(tunnel: TunnelCommand) -> Value {
    let mut saved = read(&plain());
    saved.device.tunnel_command = Some(tunnel);
    team_bundle(&saved, None, DriverNames::Mac)
}

// A team copy drops what would run on the reader's machine: startup commands, Local only and a custom command.
#[test]
fn a_team_copy_drops_startup_commands_local_only_and_a_custom_tunnel_command() {
    let mut bundle = plain();
    bundle["startupCommands"] = json!("SET ROLE admin");
    bundle["tunnelCommand"] = json!({"method": "custom", "command": "nc db 5432", "executablePath": "/bin/nc"});
    bundle["localOnly"] = json!(true);

    let saved = read(&bundle);

    assert_eq!(saved.details.startup_sql, None);
    assert!(!saved.device.local_only);
    assert_eq!(saved.device.tunnel_command, None);
    assert_eq!(team_bundle(&saved, None, DriverNames::Mac), plain());
    assert_eq!(publishing(tunnel(TunnelCommandMethod::Custom)), plain());
}

// 0126: a preset goes with its own method's members only.
#[test]
fn a_published_preset_carries_its_method_s_members_and_never_the_command_or_executable() {
    let mut tag = tunnel(TunnelCommandMethod::AwsSsm);
    tag.aws_target_kind = AwsTargetKind::Tag;

    assert_eq!(
        publishing(tunnel(TunnelCommandMethod::Kubectl))["tunnelCommand"],
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres", "kubernetesNamespace": "db",
            "kubernetesContext": "prod"})
    );
    assert_eq!(
        publishing(tunnel(TunnelCommandMethod::AwsSsm))["tunnelCommand"],
        json!({"method": "awsSSM", "awsTargetKind": "instance", "awsTarget": "i-0123456789abcdef0",
            "awsProfile": "work", "awsRegion": "eu-west-1"})
    );
    assert_eq!(
        publishing(tag)["tunnelCommand"],
        json!({"method": "awsSSM", "awsTargetKind": "tag", "awsTagKey": "Name", "awsTagValue": "bastion",
            "awsProfile": "work", "awsRegion": "eu-west-1"})
    );
}

// An empty member is left out, as the Mac's bundle leaves it out; the target kind is always written.
#[test]
fn a_published_preset_leaves_empty_members_out_and_always_names_the_target_kind() {
    let mut bare = tunnel(TunnelCommandMethod::AwsSsm);
    bare.aws_profile.clear();
    bare.aws_region.clear();
    let mut kubectl = tunnel(TunnelCommandMethod::Kubectl);
    kubectl.kubernetes_namespace.clear();
    kubectl.kubernetes_context.clear();

    assert_eq!(
        publishing(bare)["tunnelCommand"],
        json!({"method": "awsSSM", "awsTargetKind": "instance", "awsTarget": "i-0123456789abcdef0"})
    );
    assert_eq!(
        publishing(kubectl)["tunnelCommand"],
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres"})
    );
}

#[test]
fn a_team_preset_reads_into_the_tunnel_command_and_goes_back_out_unchanged() {
    let presets = [
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres", "kubernetesNamespace": "db",
            "kubernetesContext": "prod"}),
        json!({"method": "awsSSM", "awsTargetKind": "instance", "awsTarget": "i-0123456789abcdef0",
            "awsProfile": "work", "awsRegion": "eu-west-1"}),
        json!({"method": "awsSSM", "awsTargetKind": "tag", "awsTagKey": "Name", "awsTagValue": "bastion"}),
    ];
    for preset in presets {
        let mut bundle = plain();
        bundle["tunnelCommand"] = preset.clone();

        assert_eq!(round_trip(&bundle), bundle, "{preset}");
    }

    let mut bundle = plain();
    bundle["tunnelCommand"] = json!({"method": "awsSSM", "awsTargetKind": "tag", "awsTagKey": "Name",
        "awsTagValue": "bastion", "awsTarget": "i-0123456789abcdef0", "kubernetesResource": "svc/postgres",
        "awsProfile": "work"});
    let read = read(&bundle).device.tunnel_command.expect("a preset");

    assert_eq!(read.method, TunnelCommandMethod::AwsSsm);
    assert_eq!(read.aws_target_kind, AwsTargetKind::Tag);
    assert_eq!(
        (
            read.aws_tag_key.as_str(),
            read.aws_tag_value.as_str(),
            read.aws_profile.as_str()
        ),
        ("Name", "bastion", "work")
    );
    assert_eq!((read.aws_target.as_str(), read.kubernetes_resource.as_str()), ("", ""));
}

// A copy 0.73 to 0.86 published holds the whole tunnel; only the preset comes in.
#[test]
fn a_preset_an_earlier_mac_published_comes_in_without_its_command_or_executable() {
    let mut bundle = plain();
    bundle["tunnelCommand"] = json!({"method": "awsSSM", "command": "nc db 5432",
        "executablePath": "/opt/homebrew/bin/aws", "awsTarget": "i-0123456789abcdef0", "awsRegion": "eu-west-1"});

    let read = read(&bundle).device.tunnel_command.expect("a preset");

    assert_eq!(read.aws_target_kind, AwsTargetKind::Instance);
    assert_eq!((read.command.as_str(), read.executable_path.as_str()), ("", ""));
    assert_eq!(read.aws_target, "i-0123456789abcdef0");
    assert!(read.unknown.is_empty());
}

#[test]
fn a_tunnel_no_team_runs_reads_as_none() {
    for tunnel in [
        json!({"method": "custom", "command": "nc db 5432"}),
        json!({"method": "Custom Command", "command": "nc db 5432"}),
        json!({"method": "awsSsm", "awsTarget": "i-0123456789abcdef0"}),
        json!({"method": "awsSSM", "awsTargetKind": "group", "awsTarget": "i-0123456789abcdef0"}),
        json!({"method": "awsSSM", "awsTargetKind": 1, "awsTarget": "i-0123456789abcdef0"}),
        json!({"command": "nc db 5432"}),
    ] {
        let mut bundle = plain();
        bundle["tunnelCommand"] = tunnel.clone();

        assert_eq!(read(&bundle).device.tunnel_command, None, "{tunnel}");
    }
}

// A path on the device that wrote the copy names nothing on the reader's, and another account's path must never pick
// this device's key, so none comes in. The sign-in method stays, so a key copy asks for a key of the reader's own.
#[test]
fn a_team_copy_reads_no_key_agent_tls_file_driver_file_or_profile() {
    let mut bundle = full();
    bundle["sshConfig"]["agentSocketPath"] = json!("~/.1password/agent.sock");
    bundle["sslConfig"]["clientCertificatePath"] = json!("~/certs/me.pem");
    bundle["sslConfig"]["clientKeyPath"] = json!("~/certs/me.key");
    bundle["sshProfileId"] = json!(PROFILE);
    bundle["additionalFields"] =
        json!({"bqLocation": "EU", "sslCaCertPath": "~/ca.pem", "sqliteExtensions": "~/x.dylib"});

    let saved = read(&bundle);

    let ssh = saved.ssh.as_ref().expect("a tunnel");
    assert_eq!(
        ssh.auth,
        tablepro_storage::SavedSshAuth::PrivateKey {
            path: None,
            has_passphrase: false
        }
    );
    assert_eq!((&ssh.kept_key_path, &ssh.agent_socket), (&None, &None));
    assert_eq!(ssh.jump_hosts[0].key_path, None);
    assert_eq!((&saved.tls.ca_file, &saved.tls.client_identity), (&None, &None));
    assert_eq!(saved.details.ssh_profile_id, None);
    assert_eq!(
        saved.details.additional_fields.keys().collect::<Vec<_>>(),
        ["bqLocation", "connectTimeoutSeconds"]
    );
}

// The same paths on this device stay here when it publishes.
#[test]
fn a_published_copy_carries_no_key_agent_tls_file_driver_file_or_profile() {
    let mut saved = read(&full_without_device_paths());
    let ssh = saved.ssh.as_mut().expect("a tunnel");
    ssh.auth = tablepro_storage::SavedSshAuth::PrivateKey {
        path: Some("/Users/ada/.ssh/id_ed25519".into()),
        has_passphrase: true,
    };
    ssh.kept_key_path = Some("/Users/ada/.ssh/old".into());
    ssh.agent_socket = Some("/Users/ada/.1password/agent.sock".into());
    ssh.jump_hosts[0].key_path = Some("/Users/ada/.ssh/edge".into());
    saved.tls.ca_file = Some("/Users/ada/ca.pem".into());
    saved.details.ssh_profile_id = Uuid::parse_str(PROFILE).ok();
    for (key, value) in [
        ("sslCaCertPath", "/Users/ada/ca.pem"),
        ("sqliteExtensions", "/Users/ada/x.dylib"),
    ] {
        saved.details.additional_fields.insert(key.to_owned(), value.to_owned());
    }

    assert_eq!(team_bundle(&saved, None, DriverNames::Mac), full_without_device_paths());
}

// `DatabaseConnection(importing:)`: a blank host is localhost, a mode no build names checks the certificate, a legacy
// timeout in the fields moves to its member, and one out of range is dropped.
#[test]
fn a_bundle_reads_as_the_mac_imports_one() {
    let mut bundle = plain();
    bundle["host"] = json!("  ");
    bundle["sslConfig"] =
        json!({"mode": "verify-full", "caCertificatePath": "", "clientCertificatePath": "", "clientKeyPath": ""});
    bundle["additionalFields"] = json!({"queryTimeoutSeconds": "45", "connectTimeoutSeconds": "9000"});
    let mut unknown_mode = plain();
    unknown_mode["sslConfig"] = json!({"mode": "Paranoid"});

    let saved = read(&bundle);

    assert_eq!(saved.host, "localhost");
    assert_eq!(saved.tls.mode, tablepro_core::TlsMode::VerifyFull);
    assert_eq!(saved.query_timeout_secs, Some(45));
    assert!(saved.details.additional_fields.is_empty());
    assert_eq!(read(&unknown_mode).tls.mode, tablepro_core::TlsMode::VerifyFull);
}

// A driver field this build does not know as one a file may carry neither goes out nor comes in: it may be a secret
// or a command a newer build added.
#[test]
fn a_driver_field_no_file_may_carry_stays_out_both_ways() {
    let mut bundle = plain();
    bundle["additionalFields"] = json!({"bqLocation": "EU", "someNewToken": "abc"});

    let saved = read(&bundle);
    let mut held = saved.clone();
    held.details
        .additional_fields
        .insert("someNewToken".to_owned(), "abc".to_owned());

    assert!(!saved.details.additional_fields.contains_key("someNewToken"));
    assert_eq!(
        team_bundle(&held, None, DriverNames::Mac)["additionalFields"],
        json!({"bqLocation": "EU"})
    );
}

// A database file is where the connection goes, not a credential, so it travels both ways: a MotherDuck `md:` copy, a
// DuckDB file and a libSQL file alike.
#[test]
fn a_team_copy_keeps_its_database_file() {
    let file = |kind: &str, field: &str, path: &str| {
        json!({"name": "Local", "host": "localhost", "port": 0, "database": "", "username": "", "type": kind,
            "additionalFields": {field: path}})
    };
    for bundle in [
        file("DuckDB", "duckdbFilePath", "md:analytics"),
        file("DuckDB", "duckdbFilePath", "~/data/sales.duckdb"),
        file("libSQL", "libsqlFilePath", "~/data/app.db"),
    ] {
        let saved = read(&bundle);
        let (field, path) = bundle["additionalFields"].as_object().unwrap().iter().next().unwrap();

        assert!(saved.details.additional_fields.contains_key(field), "{bundle}");
        assert_eq!(
            team_bundle(&saved, None, DriverNames::Mac)["additionalFields"][field],
            *path,
            "{bundle}"
        );
    }
}

// Linux and Windows name the engine by the core's driver id; the bundle always carries the Mac's name.
#[test]
fn the_core_s_driver_ids_read_and_write_the_mac_s_type_names() {
    let saved = team_connection(id(), &plain(), DriverNames::Core);

    assert_ne!(saved.driver_id, "PostgreSQL");
    assert_eq!(team_bundle(&saved, None, DriverNames::Core), plain());
}

#[test]
fn a_team_copy_opens_the_mac_s_duckdb_file_and_goes_back_out_unchanged() {
    let bundle = json!({"name": "Sales", "host": "localhost", "port": 0, "database": "/var/mobile/sales.duckdb",
        "username": "", "type": "DuckDB", "additionalFields": {"duckdbFilePath": "/srv/sales.duckdb"}});

    let saved = team_connection(id(), &bundle, DriverNames::Core);

    assert_eq!(saved.database, "/srv/sales.duckdb");
    assert_eq!(team_bundle(&saved, None, DriverNames::Core), bundle);
}

#[test]
fn a_team_copy_opens_the_mac_s_libsql_url_and_goes_back_out_unchanged() {
    let bundle = json!({"name": "Shop", "host": "localhost", "port": 0, "database": "", "username": "",
        "type": "Turso", "additionalFields": {"databaseUrl": "libsql://shop-ada.turso.io"}});

    let saved = team_connection(id(), &bundle, DriverNames::Core);

    assert_eq!(
        (saved.driver_id.as_str(), saved.host.as_str()),
        ("libsql", "shop-ada.turso.io")
    );
    assert_eq!(saved.tls.mode, tablepro_core::TlsMode::VerifyFull);
    assert_eq!(team_bundle(&saved, None, DriverNames::Core), bundle);
}

// The tunnel comes with the copy, and the server behind it speaks no TLS.
#[test]
fn a_team_copy_of_a_plain_libsql_server_behind_a_tunnel_opens_plain_and_goes_back_out_unchanged() {
    let mut bundle = json!({"name": "Shop", "host": "db.example.com", "port": 8080, "database": "", "username": "",
        "type": "libSQL"});
    bundle["tunnelCommand"] = publishing(tunnel(TunnelCommandMethod::Kubectl))["tunnelCommand"].take();

    let mut saved = team_connection(id(), &bundle, DriverNames::Core);
    assert_eq!(
        (
            saved.driver_id.as_str(),
            saved.host.as_str(),
            saved.port,
            saved.tls.mode
        ),
        ("libsql", "db.example.com", 8080, tablepro_core::TlsMode::Disable)
    );
    saved.settle_recorded_server(EngineNames::Core);

    assert_eq!(team_bundle(&saved, None, DriverNames::Core), bundle);
}

// A tunnel switched off and TLS disabled are left out, as `ExportableSSHConfig(portable:)` and
// `ExportableSSLConfig(portable:)` leave them.
#[test]
fn a_switched_off_tunnel_and_disabled_tls_are_left_out() {
    let mut saved = read(&full());
    if let Some(ssh) = saved.ssh.as_mut() {
        ssh.enabled = false;
    }
    saved.tls.mode = tablepro_core::TlsMode::Disable;

    let bundle = team_bundle(&saved, None, DriverNames::Mac);

    assert!(bundle.get("sshConfig").is_none());
    assert!(bundle.get("sslConfig").is_none());
}

#[test]
fn a_team_copy_opens_with_the_mac_s_own_tls_and_goes_back_out_unchanged() {
    for (kind, fields, mode) in [
        ("MongoDB", json!({"mongoUseSrv": "true"}), TlsMode::Require),
        ("Kafka", json!({"kafkaSecurityProtocol": "SSL"}), TlsMode::VerifyFull),
        ("etcd", json!({"etcdTlsMode": "VerifyIdentity"}), TlsMode::VerifyFull),
        (
            "Elasticsearch",
            json!({"esHosts": "https://db.example.com:9200"}),
            TlsMode::VerifyFull,
        ),
    ] {
        let bundle = json!({"name": "Shop", "host": "db.example.com", "port": 9200, "database": "", "username": "app",
            "type": kind, "additionalFields": fields});

        let mut saved = team_connection(id(), &bundle, DriverNames::Core);
        assert_eq!(saved.tls.mode, mode, "{kind}");
        saved.settle_recorded_server(EngineNames::Core);

        assert_eq!(team_bundle(&saved, None, DriverNames::Core), bundle, "{kind}");
    }
}

// The pointer of each member of `value`, as an approval names it: into an object, and a list whole.
fn pointers(value: &Value, prefix: &str) -> Vec<(String, Value)> {
    value
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(key, member)| {
            let pointer = format!("{prefix}/{key}");
            match member {
                Value::Object(_) => pointers(member, &pointer),
                _ => vec![(pointer, member.clone())],
            }
        })
        .collect()
}

#[test]
fn a_member_is_said_to_be_read_exactly_when_the_connection_changes_with_it() {
    let bundle = full();
    for (pointer, value) in pointers(&bundle, "") {
        let mut without = bundle.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        without
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);

        assert_eq!(
            team_copy_reads(&pointer, &value),
            read(&without) != read(&bundle),
            "{pointer}"
        );
    }
}

#[test]
fn a_member_a_team_copy_has_no_place_for_is_not_read() {
    for (pointer, value) in [
        ("/sshProfileId", json!(PROFILE)),
        ("/authMode", json!("kerberos")),
        ("/externalAccess", json!("readWrite")),
        ("/networkOptions/replicaSet", json!("rs0")),
        ("/sshConfig/privateKeyPath", json!("~/.ssh/id")),
        ("/sshConfig/jumpHosts/0/privateKeyPath", json!("~/.ssh/id")),
        ("/sslConfig/caCertificatePath", json!("~/ca.pem")),
        ("/sslConfigNote", json!("x")),
        ("/additionalFields/etcdCaCertPath", json!("~/ca.pem")),
        ("/additionalFields/preConnectScript", json!("x")),
        ("/additionalFields/zoneHint", json!("eu")),
        ("/additionalFields", json!("x")),
        ("", json!("x")),
    ] {
        assert!(!team_copy_reads(pointer, &value), "{pointer}");
    }
}

#[test]
fn a_value_of_another_shape_than_its_member_s_is_not_read() {
    for (pointer, value) in [
        ("/host", json!(5)),
        ("/port", json!("5432")),
        ("/sshConfig/enabled", json!("true")),
        ("/sslConfig/mode", json!(false)),
        (
            "/additionalFields/databaseUrl",
            json!({"value": "libsql://db.example.com"}),
        ),
        ("/additionalFields/mongoUseSrv", json!(true)),
        ("/additionalFields/connectTimeoutSeconds", json!("soon")),
    ] {
        assert!(!team_copy_reads(pointer, &value), "{pointer}");
    }
}

#[test]
fn a_tunnel_preset_a_hop_and_a_driver_s_setting_are_read() {
    for (pointer, value) in [
        ("/tunnelCommand/method", json!("kubectl")),
        ("/tunnelCommand/awsTagKey", json!("Role")),
        ("/sshConfig/jumpHosts/0/host", json!("edge")),
        ("/sshConfig/jumpHosts/0/port", json!(22)),
        ("/additionalFields/databaseUrl", json!("libsql://db.example.com")),
        ("/additionalFields/usePgpass", json!("true")),
        ("/additionalFields/connectTimeoutSeconds", json!("30")),
    ] {
        assert!(team_copy_reads(pointer, &value), "{pointer}");
    }
}

#[test]
fn a_field_that_decides_the_server_the_tls_or_the_login_is_read() {
    for (name, value) in [
        ("mongoUseSrv", "true"),
        ("mongoHosts", "a:27017,b:27018"),
        ("mongoAuthSource", "users"),
        ("mongoReplicaSet", "rs0"),
        ("mongoAuthMechanism", "MONGODB-AWS"),
        ("kafkaSecurityProtocol", "SASL_SSL"),
        ("kafkaSaslMechanism", "PLAIN"),
        ("kafkaBootstrapServers", "broker:9092"),
        ("etcdTlsMode", "Required"),
        ("esHosts", "https://db.example.com:9200"),
        ("esAuthMethod", "apiKey"),
        ("awsAuth", "profile"),
        ("redisMode", "cluster"),
        ("redisClusterHosts", "n1.internal:7000"),
        ("trinoAuthMethod", "jwt"),
    ] {
        assert!(
            team_copy_reads(&format!("/additionalFields/{name}"), &json!(value)),
            "{name}"
        );
    }
}
