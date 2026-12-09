// 0126: a team copy 0.73 to 0.86 published holds a tunnel command, which a build before 0126 never took into the store
// while its base kept it. The upgrade asks about it once instead of reading the store's lack as this device's removal.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use tablepro_records::Kind;
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind};
use tablepro_sync::api::scopes::Role;

use crate::support::{Mac, lower, owner, scope, server_fields, team_server};

fn connection(name: &str, tunnel: Option<Value>) -> Value {
    let mut fields = json!({"name": name, "type": "PostgreSQL", "host": "localhost", "port": 5432});
    if let (Some(tunnel), Value::Object(members)) = (tunnel, &mut fields) {
        members.insert("tunnelCommand".to_owned(), tunnel);
    }
    fields
}

fn ssm() -> Value {
    json!({
        "method": "awsSSM",
        "command": "",
        "executablePath": "/opt/homebrew/bin/aws",
        "awsTarget": "i-0123456789abcdef0",
        "awsProfile": "prod",
        "awsRegion": "us-east-1",
    })
}

fn put(mac: &Mac, id: &str, fields: Value) {
    mac.store
        .put_items_blocking(
            &scope().wire(),
            vec![TeamLibraryItem {
                kind: TeamLibraryKind::Connection,
                id: id.to_owned(),
                fields,
            }],
        )
        .unwrap();
}

fn stored(mac: &Mac, id: &str) -> Option<Value> {
    mac.items(TeamLibraryKind::Connection)
        .into_iter()
        .find(|(held, _)| held == id)
        .map(|(_, fields)| fields)
}

fn tunnel_of(fields: Option<Value>) -> Option<Value> {
    fields.and_then(|fields| fields.get("tunnelCommand").cloned())
}

async fn asked(mac: &Mac, id: &str) -> BTreeSet<String> {
    mac.device
        .waiting()
        .await
        .into_iter()
        .filter(|waiting| waiting.key.record_id == id)
        .map(|waiting| waiting.field)
        .collect()
}

fn pointers(members: &[&str]) -> BTreeSet<String> {
    members
        .iter()
        .map(|member| format!("/tunnelCommand/{member}"))
        .collect()
}

// Pulled and approved here, then left as a build before 0126 left the store: each copy without its tunnel and the team
// with no mark that the upgrade asked.
async fn kept_without_tunnels(
    server: &std::sync::Arc<tablepro_sync_testing::FakeServer>,
    dir: &std::path::Path,
    copies: &[(String, Value)],
) -> Mac {
    for (id, fields) in copies {
        server.plant(owner(), Kind::LibraryConnection, id, fields.clone());
    }
    let mac = Mac::new(server, "dev_mac", dir).await;
    mac.device.sync().await;
    for (id, fields) in copies {
        mac.device.decide_record(id, true).await;
        let mut kept = fields.clone();
        if let Value::Object(members) = &mut kept {
            members.remove("tunnelCommand");
        }
        put(&mac, id, kept);
    }
    mac.store
        .update_local_blocking(&scope().wire(), |local| local.tunnels_asked = false)
        .unwrap();
    mac.reopen(server, "dev_mac", dir).await
}

#[tokio::test]
async fn a_copy_an_earlier_build_kept_without_its_tunnel_asks_once_and_never_sends_the_lack_up() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let (tunnelled, plain) = (lower(0xc1), lower(0xc2));
    let mac = kept_without_tunnels(
        &server,
        dir.path(),
        &[
            (tunnelled.clone(), connection("Prod", Some(ssm()))),
            (plain.clone(), connection("Staging", None)),
        ],
    )
    .await;

    put(&mac, &tunnelled, connection("Prod renamed", None));
    mac.device.sync().await;
    let after_edit = server_fields(&server, "library_connection", &tunnelled);
    let asked_tunnelled = asked(&mac, &tunnelled).await;
    let asked_plain = asked(&mac, &plain).await;
    mac.device.decide_record(&tunnelled, true).await;
    let approved = tunnel_of(stored(&mac, &tunnelled));
    mac.device.sync().await;
    let mac = mac.reopen(&server, "dev_mac", dir.path()).await;
    mac.device.sync().await;
    let asked_again = mac.device.waiting().await.len();
    // A removal made here once the upgrade asked is the person's own edit.
    put(&mac, &tunnelled, connection("Prod renamed", None));
    mac.device.sync().await;

    assert_eq!(
        after_edit.as_ref().and_then(|fields| fields.get("name")).cloned(),
        Some(json!("Prod renamed"))
    );
    assert_eq!(tunnel_of(after_edit), Some(ssm()));
    assert_eq!(
        asked_tunnelled,
        pointers(&["awsProfile", "awsRegion", "awsTarget", "method"])
    );
    assert!(asked_plain.is_empty());
    assert_eq!(
        approved,
        Some(json!({
            "method": "awsSSM",
            "awsTarget": "i-0123456789abcdef0",
            "awsProfile": "prod",
            "awsRegion": "us-east-1",
        }))
    );
    assert_eq!(asked_again, 0);
    assert_eq!(
        tunnel_of(server_fields(&server, "library_connection", &tunnelled)),
        Some(json!({"command": "", "executablePath": "/opt/homebrew/bin/aws"}))
    );
    assert!(mac.device.waiting().await.is_empty());
}

// A custom command's line and executable never come from a team, so only its method waits.
#[tokio::test]
async fn a_kubectl_preset_asks_for_each_member_and_a_custom_command_for_its_method_alone() {
    let server = team_server(Role::Owner);
    let dir = tempfile::tempdir().unwrap();
    let (kubectl, custom) = (lower(0xd1), lower(0xd2));
    let kubectl_tunnel = json!({
        "method": "kubectl",
        "kubernetesResource": "svc/postgres",
        "kubernetesNamespace": "data",
        "kubernetesContext": "prod",
    });
    let custom_tunnel = json!({
        "method": "custom",
        "command": "ssh -L {localPort}:db:5432 bastion",
        "executablePath": "/usr/bin/ssh",
    });
    let mac = kept_without_tunnels(
        &server,
        dir.path(),
        &[
            (kubectl.clone(), connection("Cluster", Some(kubectl_tunnel.clone()))),
            (custom.clone(), connection("Legacy", Some(custom_tunnel.clone()))),
        ],
    )
    .await;

    mac.device.sync().await;

    assert_eq!(
        asked(&mac, &kubectl).await,
        pointers(&[
            "kubernetesContext",
            "kubernetesNamespace",
            "kubernetesResource",
            "method"
        ])
    );
    assert_eq!(asked(&mac, &custom).await, pointers(&["method"]));
    assert_eq!(
        tunnel_of(server_fields(&server, "library_connection", &kubectl)),
        Some(kubectl_tunnel)
    );
    assert_eq!(
        tunnel_of(server_fields(&server, "library_connection", &custom)),
        Some(custom_tunnel)
    );
}
