// A Team Library connection as the Mac's bundle carries it (`ExportableConnection`, written by
// `ConnectionBundleExporter.teamShareableSettings`, read by `DatabaseConnection(importing:)`), so every platform maps a
// team copy one way. The bundle's values are the CloudKit record's, in the bundle's names, with the defaults left out:
// no tunnel unless it is on, no TLS while it is off, and no TOTP, remote file or Safe Mode member at its default. A team
// copy never carries startup commands or Local only, and reads none. Its tunnel command is a kubectl or AWS SSM preset
// only, never a command line or an executable path (0126): a teammate's copy runs nothing the person did not approve.
// A driver field goes out and comes in only when this build knows it as one a file may carry
// (`field_trust::portable_fields`), as the Mac's exporter keeps them: a field a newer build added may be a secret or a
// command. Nor does a team copy carry the credential and trust material of the device that wrote it, both ways: SSH
// keys and the agent socket, the TLS files, a driver's key, certificate and extension files (`FieldTrust::LocalFile`)
// and the SSH profile link name things on one device, and another account's path must never pick this device's key. The
// SSH sign-in method stays, so a key copy asks the reader for a key of their own. A database file is where the
// connection goes, so it travels.

use serde_json::{Map, Value};
use std::collections::BTreeMap;

use tablepro_storage::field_trust::{FieldTrust, field_trust, portable_fields};
use tablepro_storage::{AwsTargetKind, DeviceOnly, SavedConnection, SshProfile, TunnelCommand, TunnelCommandMethod};
use uuid::Uuid;

use super::connection::{self, DriverNames};
use super::values::text;

const CONNECT_TIMEOUT: &str = "connectTimeoutSeconds";
const QUERY_TIMEOUT: &str = "queryTimeoutSeconds";

// The CloudKit member each bundle member carries, in the bundle's order.
const MEMBERS: [(&str, &str); 10] = [
    ("name", "name"),
    ("host", "host"),
    ("port", "port"),
    ("database", "database"),
    ("username", "username"),
    ("type", "type"),
    ("color", "color"),
    ("iconName", "icon_name"),
    ("aiPolicy", "ai_policy"),
    ("redisDatabase", "redis_database"),
];

const SSH_MEMBERS: [(&str, &str); 10] = [
    ("host", "host"),
    ("port", "port"),
    ("username", "username"),
    ("authMethod", "auth_method"),
    ("totpMode", "totp_mode"),
    ("totpAlgorithm", "totp_algorithm"),
    ("totpDigits", "totp_digits"),
    ("totpPeriod", "totp_period"),
    ("remoteFilePath", "remote_file_path"),
    ("remoteFileAccess", "remote_file_access"),
];

const HOP_MEMBERS: [(&str, &str); 4] = [
    ("host", "host"),
    ("port", "port"),
    ("username", "username"),
    ("authMethod", "auth_method"),
];

const SSL_MEMBERS: [(&str, &str); 1] = [("mode", "mode")];

// The Mac's `TunnelCommandMethod` and `SSMTargetKind` raw values.
const KUBECTL: &str = "kubectl";
const AWS_SSM: &str = "awsSSM";
const INSTANCE: &str = "instance";
const TAG: &str = "tag";

const TUNNEL_MEMBERS: [&str; 10] = [
    "method",
    "kubernetesResource",
    "kubernetesNamespace",
    "kubernetesContext",
    "awsTargetKind",
    "awsTarget",
    "awsTagKey",
    "awsTagValue",
    "awsProfile",
    "awsRegion",
];

// Path members the Mac's bundle decoder requires (`ExportableSSHConfig`, `ExportableJumpHost`), and the TLS ones it
// writes, which a team copy carries empty.
const SSH_BLANK: [&str; 2] = ["privateKeyPath", "agentSocketPath"];
const HOP_BLANK: [&str; 1] = ["privateKeyPath"];
const SSL_BLANK: [&str; 3] = ["caCertificatePath", "clientCertificatePath", "clientKeyPath"];

fn blank(members: &'static [&'static str]) -> impl Iterator<Item = (String, Value)> {
    members.iter().map(|member| ((*member).to_owned(), Value::from("")))
}

fn team_fields(fields: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut kept = portable_fields(fields, true);
    kept.retain(|key, _| field_trust(key) != Some(FieldTrust::LocalFile));
    kept
}

fn defaulted(key: &str, value: &Value) -> bool {
    match key {
        "totpMode" => value == "none",
        "totpAlgorithm" => value == "SHA1",
        "totpDigits" => value == 6,
        "totpPeriod" => value == 30,
        "remoteFilePath" => value == "",
        "remoteFileAccess" => value == "readOnlyCopy",
        _ => false,
    }
}

fn renamed(from: &Value, members: &[(&str, &str)], to_bundle: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for (bundle, wire) in members {
        let (source, target) = if to_bundle { (*wire, *bundle) } else { (*bundle, *wire) };
        if let Some(value) = from.get(source) {
            out.insert(target.to_owned(), value.clone());
        }
    }
    out
}

// The bundle a team publishes for the connection, with `profile` the SSH profile its tunnel follows on this device.
pub fn team_bundle(saved: &SavedConnection, profile: Option<&SshProfile>, names: DriverNames) -> Value {
    let wire = connection::to_wire(saved, false, profile, names);
    let mut out = renamed(&wire, &MEMBERS, true);
    if out.get("color").is_some_and(|color| color == "None") {
        out.remove("color");
    }
    if let Some(ssh) = wire
        .get("ssh_config")
        .filter(|ssh| ssh.get("enabled") == Some(&Value::Bool(true)))
    {
        let mut bundle = Map::new();
        bundle.insert("enabled".to_owned(), Value::Bool(true));
        bundle.extend(renamed(ssh, &SSH_MEMBERS, true));
        bundle.extend(blank(&SSH_BLANK));
        bundle.retain(|key, value| !defaulted(key, value));
        let hops: Vec<Value> = ssh
            .get("jump_hosts")
            .and_then(Value::as_array)
            .map(|hops| {
                hops.iter()
                    .map(|hop| {
                        let mut out = renamed(hop, &HOP_MEMBERS, true);
                        out.extend(blank(&HOP_BLANK));
                        Value::Object(out)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !hops.is_empty() {
            bundle.insert("jumpHosts".to_owned(), Value::Array(hops));
        }
        out.insert("sshConfig".to_owned(), Value::Object(bundle));
    }
    if let Some(ssl) = wire
        .get("ssl_config")
        .filter(|ssl| ssl.get("mode").and_then(Value::as_str) != Some("Disabled"))
    {
        let mut tls = renamed(ssl, &SSL_MEMBERS, true);
        tls.extend(blank(&SSL_BLANK));
        out.insert("sslConfig".to_owned(), Value::Object(tls));
    }
    if let Some(level) = wire.get("safe_mode_level").filter(|level| *level != "silent") {
        out.insert("safeModeLevel".to_owned(), level.clone());
    }
    // The connect timeout as the CloudKit record carries it, already checked to be in range.
    let connect = wire
        .get("additional_fields")
        .and_then(Value::as_array)
        .and_then(|entries| entries.iter().find(|entry| text(entry, "id") == Some(CONNECT_TIMEOUT)))
        .and_then(|entry| text(entry, "value")?.parse::<i64>().ok());
    if let Some(seconds) = connect {
        out.insert(CONNECT_TIMEOUT.to_owned(), Value::from(seconds));
    }
    let mut fields: Map<String, Value> = team_fields(&saved.details.additional_fields)
        .into_iter()
        .map(|(key, value)| (key, Value::from(value)))
        .collect();
    fields.remove(CONNECT_TIMEOUT);
    fields.remove(QUERY_TIMEOUT);
    if let Some(seconds) = wire.get("query_timeout_seconds") {
        out.insert(QUERY_TIMEOUT.to_owned(), seconds.clone());
    }
    if !fields.is_empty() {
        out.insert("additionalFields".to_owned(), Value::Object(fields));
    }
    if let Some(tunnel) = saved.device.tunnel_command.as_ref().and_then(tunnel_bundle) {
        out.insert("tunnelCommand".to_owned(), tunnel);
    }
    Value::Object(out)
}

// A custom command never goes to a team, and a preset goes without this device's command line or executable.
fn tunnel_bundle(tunnel: &TunnelCommand) -> Option<Value> {
    let (method, members): (&str, Vec<(&str, &str)>) = match (tunnel.method, tunnel.aws_target_kind) {
        (TunnelCommandMethod::Kubectl, _) => (
            KUBECTL,
            vec![
                ("kubernetesResource", tunnel.kubernetes_resource.as_str()),
                ("kubernetesNamespace", tunnel.kubernetes_namespace.as_str()),
                ("kubernetesContext", tunnel.kubernetes_context.as_str()),
            ],
        ),
        (TunnelCommandMethod::AwsSsm, AwsTargetKind::Instance) => (
            AWS_SSM,
            vec![
                ("awsTargetKind", INSTANCE),
                ("awsTarget", tunnel.aws_target.as_str()),
                ("awsProfile", tunnel.aws_profile.as_str()),
                ("awsRegion", tunnel.aws_region.as_str()),
            ],
        ),
        (TunnelCommandMethod::AwsSsm, AwsTargetKind::Tag) => (
            AWS_SSM,
            vec![
                ("awsTargetKind", TAG),
                ("awsTagKey", tunnel.aws_tag_key.as_str()),
                ("awsTagValue", tunnel.aws_tag_value.as_str()),
                ("awsProfile", tunnel.aws_profile.as_str()),
                ("awsRegion", tunnel.aws_region.as_str()),
            ],
        ),
        (TunnelCommandMethod::Custom, _) => return None,
    };
    let mut out = Map::new();
    out.insert("method".to_owned(), Value::from(method));
    for (key, value) in members.into_iter().filter(|(_, value)| !value.is_empty()) {
        out.insert(key.to_owned(), Value::from(value));
    }
    Some(Value::Object(out))
}

// A custom command, an unknown method or an unknown SSM target kind reads as no tunnel.
fn team_tunnel(bundle: &Value) -> Option<TunnelCommand> {
    let tunnel = bundle.get("tunnelCommand")?;
    let member = |key: &str| text(tunnel, key).unwrap_or_default().to_owned();
    let mut read = TunnelCommand {
        method: TunnelCommandMethod::Custom,
        command: String::new(),
        executable_path: String::new(),
        kubernetes_namespace: String::new(),
        kubernetes_resource: String::new(),
        kubernetes_context: String::new(),
        aws_target_kind: AwsTargetKind::Instance,
        aws_target: String::new(),
        aws_tag_key: String::new(),
        aws_tag_value: String::new(),
        aws_profile: String::new(),
        aws_region: String::new(),
        unknown: BTreeMap::new(),
    };
    match text(tunnel, "method")? {
        KUBECTL => {
            read.method = TunnelCommandMethod::Kubectl;
            read.kubernetes_resource = member("kubernetesResource");
            read.kubernetes_namespace = member("kubernetesNamespace");
            read.kubernetes_context = member("kubernetesContext");
        }
        AWS_SSM => {
            read.method = TunnelCommandMethod::AwsSsm;
            read.aws_target_kind = ssm_target_kind(tunnel)?;
            match read.aws_target_kind {
                AwsTargetKind::Instance => read.aws_target = member("awsTarget"),
                AwsTargetKind::Tag => {
                    read.aws_tag_key = member("awsTagKey");
                    read.aws_tag_value = member("awsTagValue");
                }
            }
            read.aws_profile = member("awsProfile");
            read.aws_region = member("awsRegion");
        }
        _ => return None,
    }
    Some(read)
}

// An SSM preset an earlier build published names no kind and is an instance target.
fn ssm_target_kind(tunnel: &Value) -> Option<AwsTargetKind> {
    match tunnel.get("awsTargetKind").filter(|kind| !kind.is_null()) {
        None => Some(AwsTargetKind::Instance),
        Some(kind) => match kind.as_str()? {
            INSTANCE => Some(AwsTargetKind::Instance),
            TAG => Some(AwsTargetKind::Tag),
            _ => None,
        },
    }
}

// Whether `team_connection` takes `value` from the member an approval's pointer names. The record keeps any other, and
// nothing on this device uses it. Each arm follows the reader's own list and the shape it reads. A read member isn't
// always a used one: that depends on the driver and the tunnel's method.
pub fn team_copy_reads(pointer: &str, value: &Value) -> bool {
    let parts: Vec<String> = pointer
        .split('/')
        .skip(1)
        .map(|part| part.replace("~1", "/").replace("~0", "~"))
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let named = |members: &[(&str, &str)], name: &str| members.iter().any(|(bundle, _)| *bundle == name);
    match parts[..] {
        ["port" | "redisDatabase" | CONNECT_TIMEOUT | QUERY_TIMEOUT]
        | ["sshConfig", "port" | "totpDigits" | "totpPeriod"]
        | ["sshConfig", "jumpHosts", _, "port"] => value.as_i64().is_some(),
        ["sshConfig", "enabled"] => value.is_boolean(),
        ["sshConfig", "jumpHosts"] => value.is_array(),
        [name] => value.is_string() && (name == "safeModeLevel" || named(&MEMBERS, name)),
        ["sshConfig", name] => value.is_string() && named(&SSH_MEMBERS, name),
        ["sshConfig", "jumpHosts", _, name] => value.is_string() && named(&HOP_MEMBERS, name),
        ["sslConfig", name] => value.is_string() && named(&SSL_MEMBERS, name),
        ["tunnelCommand", name] => value.is_string() && TUNNEL_MEMBERS.contains(&name),
        ["additionalFields", CONNECT_TIMEOUT | QUERY_TIMEOUT] => {
            value.as_str().is_some_and(|raw| raw.parse::<i64>().is_ok())
        }
        ["additionalFields", key] => value
            .as_str()
            .is_some_and(|raw| !team_fields(&BTreeMap::from([(key.to_owned(), raw.to_owned())])).is_empty()),
        _ => false,
    }
}

// `PortableSSLMode(carrying:)`, in the CloudKit record's names; a mode no build names checks the certificate, so a team
// copy never connects weaker than it was shared.
fn ssl_mode(raw: Option<&str>) -> &'static str {
    let key: String = raw
        .unwrap_or_default()
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '_' && *character != '-')
        .collect();
    match key.as_str() {
        "disabled" | "disable" => "Disabled",
        "preferred" | "prefer" => "Preferred",
        "required" | "require" => "Required",
        "verifyca" => "Verify CA",
        _ => "Verify Identity",
    }
}

// A team item's bundle as a connection with id `id`. What the bundle has no place for (tags, group, project, favourite,
// credential profile, SSH profile and every device-only setting but the tunnel preset) reads as the default.
pub fn team_connection(id: Uuid, bundle: &Value, names: DriverNames) -> SavedConnection {
    let mut wire = renamed(bundle, &MEMBERS, false);
    if let Some(ssh) = bundle.get("sshConfig") {
        let mut tunnel = renamed(ssh, &SSH_MEMBERS, false);
        tunnel.insert(
            "enabled".to_owned(),
            Value::Bool(ssh.get("enabled").and_then(Value::as_bool).unwrap_or(false)),
        );
        let hops: Vec<Value> = ssh
            .get("jumpHosts")
            .and_then(Value::as_array)
            .map(|hops| {
                hops.iter()
                    .map(|hop| Value::Object(renamed(hop, &HOP_MEMBERS, false)))
                    .collect()
            })
            .unwrap_or_default();
        tunnel.insert("jump_hosts".to_owned(), Value::Array(hops));
        wire.insert("ssh_config".to_owned(), Value::Object(tunnel));
    }
    if let Some(ssl) = bundle.get("sslConfig") {
        let mut tls = renamed(ssl, &SSL_MEMBERS, false);
        tls.insert("mode".to_owned(), Value::from(ssl_mode(text(ssl, "mode"))));
        wire.insert("ssl_config".to_owned(), Value::Object(tls));
    }
    wire.insert(
        "safe_mode_level".to_owned(),
        bundle.get("safeModeLevel").cloned().unwrap_or(Value::Null),
    );
    let given: BTreeMap<String, String> = bundle
        .get("additionalFields")
        .and_then(Value::as_object)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let timeouts = given
        .iter()
        .filter(|(key, _)| *key == CONNECT_TIMEOUT || *key == QUERY_TIMEOUT)
        .map(|(key, value)| (key.clone(), value.clone()));
    let mut fields: Map<String, Value> = team_fields(&given)
        .into_iter()
        .chain(timeouts)
        .map(|(key, value)| (key, Value::from(value)))
        .collect();
    let legacy = |key: &str, fields: &mut Map<String, Value>| {
        fields.remove(key).and_then(|raw| raw.as_str()?.parse::<i64>().ok())
    };
    let legacy_connect = legacy(CONNECT_TIMEOUT, &mut fields);
    let legacy_query = legacy(QUERY_TIMEOUT, &mut fields);
    if let Some(seconds) = bundle
        .get(CONNECT_TIMEOUT)
        .and_then(Value::as_i64)
        .or(legacy_connect)
        .filter(|seconds| (1..=600).contains(seconds))
    {
        fields.insert(CONNECT_TIMEOUT.to_owned(), Value::from(seconds.to_string()));
    }
    if let Some(seconds) = bundle.get(QUERY_TIMEOUT).and_then(Value::as_i64).or(legacy_query) {
        wire.insert("query_timeout_seconds".to_owned(), Value::from(seconds));
    }
    let entries: Vec<Value> = fields
        .into_iter()
        .map(|(key, value)| {
            Value::Object(Map::from_iter([
                ("id".to_owned(), Value::from(key)),
                ("value".to_owned(), value),
            ]))
        })
        .collect();
    if !entries.is_empty() {
        wire.insert("additional_fields".to_owned(), Value::Array(entries));
    }
    wire.retain(|_, value| !value.is_null());
    let (mut saved, _) = connection::model(id, &Value::Object(wire), None, names);
    if saved.host.trim().is_empty() {
        "localhost".clone_into(&mut saved.host);
    }
    saved.device = DeviceOnly {
        tunnel_command: team_tunnel(bundle),
        recorded_database: saved.device.recorded_database.take(),
        recorded_server: saved.device.recorded_server.take(),
        recorded_type: saved.device.recorded_type.take(),
        ..DeviceOnly::default()
    };
    // Again, now that the copy's own tunnel is known.
    saved.open_recorded_server(names.engine_names());
    saved
}

#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
