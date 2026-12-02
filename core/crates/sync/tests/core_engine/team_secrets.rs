// A team connection's secrets as team envelopes, end to end on the fake server: sealed under the team key when a
// writer publishes them, kept sealed in each device's Team Library store, and opened for a member only for the
// destination the team's copy names (0056, Envelopes and history; 0079).

use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::{ConflictChoice, SyncControl};
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{Row, RowRange, Table};
use tablepro_sync::api::team_library::{
    SecretsLeftOut, TeamConnection, TeamItemRef, TeamLibraryControl, TeamSecret, TeamSecrets,
};
use tablepro_sync::api::transport::TransportError;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{Policies, ScopeOwner};
use uuid::Uuid;

use super::device::Device;
use super::harness::new_account;

const CONNECTION: u128 = 0x0193_0000_0000_7000_8000_0000_0000_00C1;

fn connection_id() -> String {
    Uuid::from_u128(CONNECTION).hyphenated().to_string()
}

fn envelope_id(kind: &str) -> String {
    format!("library_connection/{}/{kind}", connection_id())
}

fn settings(port: u16) -> Value {
    json!({"name": "Shop", "type": "PostgreSQL", "host": "db.internal", "port": port, "database": "shop",
        "username": "app"})
}

fn tunnelled(port: u16) -> Value {
    let mut fields = settings(port);
    fields["sshConfig"] = json!({"enabled": true, "host": "bastion.internal", "port": 22, "username": "ops",
        "authMethod": "Password"});
    fields
}

fn secret(kind: SecretKind, value: &str) -> TeamSecret {
    TeamSecret {
        kind,
        value: SecretString::from(value.to_owned()),
    }
}

fn connection(fields: Value, secrets: TeamSecrets) -> TeamConnection {
    TeamConnection {
        id: Uuid::from_u128(CONNECTION),
        settings: fields,
        secrets,
    }
}

fn with_password(port: u16, password: &str) -> TeamConnection {
    connection(
        settings(port),
        TeamSecrets::Set(vec![secret(SecretKind::Password, password)]),
    )
}

struct World {
    server: Arc<FakeServer>,
    team: TeamId,
    owner: Device,
    editor: Device,
    viewer: Device,
    dir: tempfile::TempDir,
}

// Every value the pass brought, approved, as the person does in the Review sheet.
async fn approve_all(device: &Device) {
    for approval in device.sync.approvals().await.unwrap() {
        device
            .sync
            .decide_record_approval(approval.key, approval.digest, true)
            .await
            .unwrap();
    }
}

async fn pulled(device: &Device) {
    device.pass().await;
    approve_all(device).await;
}

async fn joined(server: &Arc<FakeServer>, account: AccountId, row: &str, dir: &std::path::Path) -> Device {
    let device = Device::with_team_library(server, account, row, dir).await;
    device.genesis().await;
    device.pass().await;
    device
}

// An owner with the team's key, and an editor and a viewer it confirmed.
async fn world() -> World {
    let server = FakeServer::new();
    let (owner_id, editor_id, viewer_id) = (new_account(), new_account(), new_account());
    let team = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    server.add_team(
        team,
        &[
            (owner_id, Role::Owner),
            (editor_id, Role::Editor),
            (viewer_id, Role::Member),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let owner = joined(&server, owner_id, "dev_owner", dir.path()).await;
    owner.keys.create_team_keys(team).await.unwrap();
    let editor = joined(&server, editor_id, "dev_editor", dir.path()).await;
    let viewer = joined(&server, viewer_id, "dev_viewer", dir.path()).await;
    owner.pass().await;
    owner.keys.confirm_member(team, editor_id).await.unwrap();
    owner.keys.confirm_member(team, viewer_id).await.unwrap();
    editor.pass().await;
    viewer.pass().await;
    World {
        server,
        team,
        owner,
        editor,
        viewer,
        dir,
    }
}

async fn secrets(device: &Device, team: TeamId) -> Vec<(SecretKind, String)> {
    device
        .sync
        .team_connection_secrets(team, connection_id())
        .await
        .unwrap()
        .into_iter()
        .map(|secret| (secret.kind, secret.value.expose_secret().to_owned()))
        .collect()
}

fn stored(world: &World, kind: &str) -> Option<Value> {
    world
        .server
        .stored(ScopeOwner::Team(world.team), "secret_envelope", &envelope_id(kind))
        .filter(|record| record.deleted.is_none())
        .and_then(|record| record.fields)
}

fn held_envelopes(device: &Device, team: TeamId) -> Vec<String> {
    device
        .store
        .as_ref()
        .unwrap()
        .team_blocking(&tablepro_sync::api::ids::ScopeName::Team(team).wire())
        .unwrap()
        .map(|team| team.envelopes.into_iter().map(|envelope| envelope.id).collect())
        .unwrap_or_default()
}

// A key passphrase opens a key file on the device that published, which a team copy does not name, so none goes up even
// when the publish carries one.
#[tokio::test]
async fn a_publish_seals_no_key_passphrase() {
    let world = world().await;
    let mut fields = tunnelled(5432);
    fields["sshConfig"]["authMethod"] = json!("Private Key");
    fields["sshConfig"]["privateKeyPath"] = json!("~/.ssh/id_ed25519");
    fields["sslConfig"] = json!({"mode": "Verify CA", "clientKeyPath": "~/certs/me.key"});
    let secrets = TeamSecrets::Set(vec![
        secret(SecretKind::Password, "s3cret"),
        secret(SecretKind::SshKeyPassphrase, "key-pass"),
        secret(SecretKind::SslKeyPassphrase, "tls-pass"),
    ]);

    let published = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(fields, secrets)])
        .await
        .unwrap();

    assert_eq!(published.secrets_left_out, None);
    assert!(stored(&world, "password").is_some());
    assert!(stored(&world, "ssh_key_passphrase").is_none());
    assert!(stored(&world, "ssl_key_passphrase").is_none());
}

#[tokio::test]
async fn an_owner_s_password_goes_up_sealed_and_an_editor_and_a_viewer_connect_with_it() {
    let world = world().await;

    let published = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    let again = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    pulled(&world.viewer).await;

    assert_eq!((published.edits, published.unsent), (2, 0));
    assert_eq!(published.secrets_left_out, None);
    assert_eq!(again.edits, 0, "{again:?}");
    let sealed = stored(&world, "password").expect("the password's envelope is on the server");
    assert_eq!(sealed["kv"], 1);
    assert!(!sealed.to_string().contains("s3cret"));
    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(secrets(&world.editor, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    let listed = world.viewer.sync.team_library().await.unwrap();
    assert!(listed.iter().all(|team| team.syncs_passwords));
}

#[tokio::test]
async fn an_editor_s_port_change_seals_the_password_again_and_every_member_reads_it() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let before = stored(&world, "password").unwrap();

    let edited = world
        .editor
        .sync
        .publish_team_connections(world.team, vec![with_password(5433, "s3cret")])
        .await
        .unwrap();
    pulled(&world.owner).await;
    pulled(&world.viewer).await;

    assert_eq!((edited.edits, edited.unsent, edited.secrets_left_out), (2, 0, None));
    assert_ne!(stored(&world, "password").unwrap(), before);
    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

#[tokio::test]
async fn a_destination_changed_without_a_new_seal_opens_no_secret() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let sealed = stored(&world, "password").unwrap();

    let moved = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(settings(6000), TeamSecrets::Keep)])
        .await
        .unwrap();
    pulled(&world.editor).await;

    assert_eq!(moved.edits, 1);
    assert_eq!(stored(&world, "password").unwrap(), sealed);
    assert!(secrets(&world.editor, world.team).await.is_empty());
}

#[tokio::test]
async fn with_password_sync_off_the_connection_goes_up_without_its_envelope_and_says_so() {
    let world = world().await;
    world.server.set_policies(Policies {
        password_sync: false,
        ..Policies::default()
    });

    let published = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    let listed = world.owner.sync.team_library().await.unwrap();

    assert_eq!(published.secrets_left_out, Some(SecretsLeftOut::PasswordsOff));
    assert_eq!(published.edits, 1);
    assert!(stored(&world, "password").is_none());
    assert!(
        world
            .server
            .stored(ScopeOwner::Team(world.team), "library_connection", &connection_id())
            .is_some()
    );
    assert!(held_envelopes(&world.owner, world.team).is_empty());
    assert!(listed.iter().all(|team| !team.syncs_passwords));
}

#[tokio::test]
async fn a_viewer_s_edit_is_refused_and_writes_nothing() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.viewer).await;
    let sealed = stored(&world, "password").unwrap();

    let refused = world
        .viewer
        .sync
        .publish_team_connections(world.team, vec![with_password(7000, "other")])
        .await;

    assert_eq!(refused.unwrap_err().code(), "sync.team_library.not_writable");
    assert_eq!(stored(&world, "password").unwrap(), sealed);
}

// The owner's own rotation meets the mark on its device, while the server still holds it: the server turns the sealed
// password down, and the engine holds it until the team is no longer due, sealed again under each version the key
// moved on to meanwhile, then sends it.
#[tokio::test]
async fn a_password_the_server_turns_down_while_the_team_is_due_goes_up_once_the_rotation_applies() {
    let world = world().await;
    world.server.set_rotation_due(world.team, true);
    world.owner.pass().await;

    let published = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    let held_back = stored(&world, "password");
    world.server.set_rotation_due(world.team, false);
    world.owner.pass().await;
    pulled(&world.editor).await;

    assert_eq!(
        (published.unsent, published.problem.as_deref()),
        (1, Some("rotation_due"))
    );
    assert!(held_back.is_none());
    assert!(
        world
            .server
            .stored(ScopeOwner::Team(world.team), "library_connection", &connection_id())
            .is_some()
    );
    let current = world.owner.keys.team_keys(world.team).await.unwrap().version.unwrap();
    assert_eq!(stored(&world, "password").unwrap()["kv"], current.get());
    assert_eq!(
        secrets(&world.editor, world.team).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
}

#[tokio::test]
async fn an_editor_not_yet_confirmed_publishes_the_connection_without_its_secrets() {
    let world = world().await;
    let late = new_account();
    world.server.set_role(world.team, late, Some(Role::Editor));
    let unconfirmed = joined(&world.server, late, "dev_late", world.dir.path()).await;

    let published = unconfirmed
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();

    assert_eq!(published.secrets_left_out, Some(SecretsLeftOut::NotConfirmed));
    assert_eq!(published.edits, 1);
    assert!(stored(&world, "password").is_none());
}

// A license key's sign-in can never hold the account's keys, so no owner or admin can confirm it: its sign-in is why the
// password stays here (0112).
#[tokio::test]
async fn a_license_key_s_sign_in_publishes_the_connection_without_its_secrets_for_its_sign_in() {
    let world = world().await;
    let late = new_account();
    world.server.set_role(world.team, late, Some(Role::Editor));
    let keyed = Device::with_team_library(&world.server, late, "dev_late", world.dir.path()).await;
    world.server.set_license_key_sign_in(&keyed.row, true);
    keyed.pass().await;

    let published = keyed
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();

    assert_eq!(
        published.secrets_left_out,
        Some(SecretsLeftOut::InteractiveSignInRequired)
    );
    assert_eq!(
        SecretsLeftOut::InteractiveSignInRequired.code(),
        "sync.team_library.interactive_sign_in_required"
    );
    assert_eq!(published.edits, 1);
    assert!(stored(&world, "password").is_none());
}

// A publish that has no value for a kind is no clear: the team's envelope of it stays (0101).
#[tokio::test]
async fn a_kind_left_out_keeps_its_envelope_keep_changes_none_and_a_removal_takes_them_all() {
    let world = world().await;
    let both = TeamSecrets::Set(vec![
        secret(SecretKind::Password, "s3cret"),
        secret(SecretKind::SshPassword, "tunnel"),
    ]);
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(tunnelled(5432), both)])
        .await
        .unwrap();
    let tunnel_sealed = stored(&world, "ssh_password").is_some();

    let narrowed = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![connection(
                tunnelled(5432),
                TeamSecrets::Set(vec![secret(SecretKind::Password, "s3cret")]),
            )],
        )
        .await
        .unwrap();
    let password = stored(&world, "password").unwrap();
    let tunnel_after_narrowing = stored(&world, "ssh_password");
    let kept = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(tunnelled(5432), TeamSecrets::Keep)])
        .await
        .unwrap();
    let password_after_keep = stored(&world, "password");
    let removed = world
        .owner
        .sync
        .remove_team_items(
            world.team,
            vec![TeamItemRef {
                kind: TeamLibraryKind::Connection,
                id: connection_id(),
            }],
        )
        .await
        .unwrap();

    assert!(tunnel_sealed);
    assert_eq!(narrowed.edits, 0, "{narrowed:?}");
    assert!(tunnel_after_narrowing.is_some());
    assert_eq!(kept.edits, 0, "{kept:?}");
    assert_eq!(password_after_keep, Some(password));
    assert_eq!(removed.edits, 3, "{removed:?}");
    assert!(stored(&world, "password").is_none());
    assert!(stored(&world, "ssh_password").is_none());
    assert!(held_envelopes(&world.owner, world.team).is_empty());
}

// A saved connection whose password this device never stored publishes with no value for it: the team's stays, and a
// move seals it again for the new port.
#[tokio::test]
async fn a_publish_with_no_value_for_a_secret_keeps_the_team_s_and_seals_it_again_for_a_move() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    let sealed = stored(&world, "password").unwrap();

    let again = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![connection(settings(5432), TeamSecrets::Set(Vec::new()))],
        )
        .await
        .unwrap();
    let after_again = stored(&world, "password");
    let moved = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![connection(settings(5433), TeamSecrets::Set(Vec::new()))],
        )
        .await
        .unwrap();
    pulled(&world.viewer).await;

    assert_eq!(again.edits, 0, "{again:?}");
    assert_eq!(after_again, Some(sealed));
    assert_eq!(
        (moved.edits, moved.unsent, moved.secrets_left_out),
        (2, 0, None),
        "{moved:?}"
    );
    assert_eq!(
        secrets(&world.viewer, world.team).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
}

// The editor's seat goes for one pass and comes back. What it held of the team went with the seat, its envelopes'
// rows included, so the snapshot it starts over from never reads the team's passwords as deleted here.
#[tokio::test]
async fn an_editor_whose_seat_goes_and_comes_back_leaves_the_team_s_passwords_in_place() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let editor = world.editor.keys.account();

    world.server.set_role(world.team, editor, None);
    world.editor.pass().await;
    let held_while_out = held_envelopes(&world.editor, world.team);
    world.server.set_role(world.team, editor, Some(Role::Editor));
    world.server.set_rotation_due(world.team, false);
    pulled(&world.editor).await;
    world.editor.pass().await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert!(held_while_out.is_empty());
    assert!(stored(&world, "password").is_some());
    assert_eq!(secrets(&world.editor, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

// The team's base rows of one kind in the device's state file.
async fn team_bases(device: &Device, team: TeamId, kind: &str) -> usize {
    let scope = tablepro_sync::api::ids::ScopeName::Team(team);
    let rows = device
        .state
        .begin()
        .await
        .unwrap()
        .scan(&RowRange::Scope(Table::Bases, scope))
        .await
        .unwrap();
    rows.iter()
        .filter(|row| matches!(row, Row::Base(base) if base.key.kind.as_str() == kind))
        .count()
}

// Sign Out's verified delete takes the team's sealed copies out of the state file with the library records, and the
// next pass, once the connection it brings back is approved here, fills them in from the team without a deletion.
#[tokio::test]
async fn the_team_library_delete_takes_the_envelope_rows_and_a_pass_after_it_keeps_the_team_s_password() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    let before = team_bases(&world.owner, world.team, "secret_envelope").await;

    world.owner.sync.delete_team_library_data().await.unwrap();
    let after = team_bases(&world.owner, world.team, "secret_envelope").await;
    pulled(&world.owner).await;

    assert_eq!(before, 1);
    assert_eq!(after, 0);
    assert!(stored(&world, "password").is_some());
    assert_eq!(
        secrets(&world.owner, world.team).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
}

async fn to_rotate(device: &Device, team: TeamId) -> Vec<EnvelopeId> {
    device
        .sync
        .credentials_to_rotate(tablepro_sync::api::ids::ScopeName::Team(team))
        .await
        .unwrap()
}

// The viewer held version 1 and read the password under it. Once it is removed, the password stays on the list while
// the team keeps that value, sealed again under version 2 by an edit's move and by a publish's, and leaves it once a new
// value reaches the team, not while it waits here. Every member that reads the envelope agrees.
#[tokio::test]
async fn a_password_a_removed_member_read_stays_to_rotate_through_a_new_seal_until_its_value_changes() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    pulled(&world.viewer).await;
    let password = EnvelopeId::parse(&envelope_id("password")).unwrap();

    world.server.set_role(world.team, world.viewer.keys.account(), None);
    world.owner.pass().await;
    world.server.set_rotation_due(world.team, false);
    world.editor.pass().await;
    let after_removal = to_rotate(&world.owner, world.team).await;
    world
        .editor
        .sync
        .publish_team_connections(world.team, vec![edit(settings(5433), Vec::new(), Vec::new())])
        .await
        .unwrap();
    pulled(&world.owner).await;
    let resealed = stored(&world, "password").unwrap();
    let after_move = (
        to_rotate(&world.owner, world.team).await,
        to_rotate(&world.editor, world.team).await,
    );
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5434, "s3cret")])
        .await
        .unwrap();
    let after_republish = to_rotate(&world.owner, world.team).await;
    published_offline(
        &world.owner,
        world.team,
        edit(settings(5434), vec![secret(SecretKind::Password, "n3w")], Vec::new()),
    )
    .await;
    let while_unsent = to_rotate(&world.owner, world.team).await;
    world.owner.pass().await;
    pulled(&world.editor).await;

    assert_eq!(after_removal, vec![password.clone()]);
    assert_eq!(resealed["kv"], 2);
    assert_eq!(after_move, (vec![password.clone()], vec![password.clone()]));
    assert_eq!(after_republish, vec![password.clone()]);
    assert_eq!(while_unsent, vec![password]);
    assert!(to_rotate(&world.owner, world.team).await.is_empty());
    assert!(to_rotate(&world.editor, world.team).await.is_empty());
}

// After Keep Theirs turned the owner's port down, the owner edits the team's copy back to that port and types a new
// password: an edit is the person's own, so both go up.
#[tokio::test]
async fn an_edit_after_keep_theirs_that_matches_the_declined_copy_goes_up_with_its_password() {
    let world = world().await;
    moved_on_both_sides(&world).await;
    decide(&world.owner, ConflictChoice::KeepTheirs).await;

    let edited = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![edit(
                settings(6000),
                vec![secret(SecretKind::Password, "typed")],
                Vec::new(),
            )],
        )
        .await
        .unwrap();
    pulled(&world.viewer).await;

    assert_eq!((edited.edits, edited.unsent), (2, 0), "{edited:?}");
    assert_eq!(port(&world), Some(json!(6000)));
    assert_eq!(
        secrets(&world.viewer, world.team).await,
        vec![(SecretKind::Password, "typed".to_owned())]
    );
}

// The owner cleared the password while offline and the editor renamed the connection meanwhile. Keep Mine keeps the
// owner's side whole, the cleared password included.
#[tokio::test]
async fn keep_mine_keeps_a_password_this_device_cleared() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    published_offline(
        &world.owner,
        world.team,
        edit(named(5432, "Owner's"), Vec::new(), vec![SecretKind::Password]),
    )
    .await;
    world
        .editor
        .sync
        .publish_team_connections(world.team, vec![connection(named(5432, "Editor's"), TeamSecrets::Keep)])
        .await
        .unwrap();
    world.owner.pass().await;
    let while_open = stored(&world, "password");

    decide(&world.owner, ConflictChoice::KeepMine).await;
    pulled(&world.viewer).await;

    assert!(while_open.is_some());
    assert!(stored(&world, "password").is_none());
    assert!(held_envelopes(&world.owner, world.team).is_empty());
    assert!(secrets(&world.viewer, world.team).await.is_empty());
}

// The owner's publish stays on its device while the server answers nothing, as a paused sync leaves it.
async fn published_offline(device: &Device, team: TeamId, connection: TeamConnection) {
    for _ in 0..2 {
        device.server.fail_next(TransportError::Network {
            detail: "paused".to_owned(),
        });
    }
    let held = device
        .sync
        .publish_team_connections(team, vec![connection])
        .await
        .unwrap();
    assert!(held.unsent > 0, "{held:?}");
}

// The owner moved the port while the editor moved it elsewhere, both sealing the password for their own port.
async fn moved_on_both_sides(world: &World) {
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    published_offline(&world.owner, world.team, with_password(6000, "s3cret")).await;
    world
        .editor
        .sync
        .publish_team_connections(world.team, vec![with_password(7000, "s3cret")])
        .await
        .unwrap();
    world.owner.pass().await;
}

async fn decide(device: &Device, keep: ConflictChoice) {
    let open = device.sync.conflicts().await.unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    let conflict = &open[0];
    device
        .sync
        .resolve_conflict(conflict.key.clone(), conflict.digest, keep)
        .await
        .unwrap();
    approve_all(device).await;
    device.pass().await;
}

fn port(world: &World) -> Option<Value> {
    world
        .server
        .stored(ScopeOwner::Team(world.team), "library_connection", &connection_id())
        .and_then(|record| record.fields)
        .and_then(|fields| fields.get("port").cloned())
}

// Ciphertext does not merge, but a team secret is sealed for its connection's destination: while the copy waits for
// Keep Mine or Keep Theirs, the team keeps the password sealed for the copy it holds, and each choice keeps the two
// together.
#[tokio::test]
async fn a_conflict_over_the_destination_keeps_the_team_s_password_until_the_choice_and_keep_theirs_keeps_theirs() {
    let world = world().await;
    moved_on_both_sides(&world).await;
    pulled(&world.viewer).await;
    let while_open = secrets(&world.viewer, world.team).await;

    decide(&world.owner, ConflictChoice::KeepTheirs).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(while_open, expected);
    assert_eq!(port(&world), Some(json!(7000)));
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

#[tokio::test]
async fn keep_mine_over_the_destination_sends_the_password_sealed_for_mine() {
    let world = world().await;
    moved_on_both_sides(&world).await;

    decide(&world.owner, ConflictChoice::KeepMine).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(port(&world), Some(json!(6000)));
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

fn edit(fields: Value, set: Vec<TeamSecret>, cleared: Vec<SecretKind>) -> TeamConnection {
    connection(fields, TeamSecrets::Edit { set, cleared })
}

// The Edit form's save after a choice left the team's password sealed for another port: the field could not be filled,
// and the person never touched it, so the envelope stays for an editor who can open it to seal again.
#[tokio::test]
async fn an_edit_naming_no_secret_keeps_an_envelope_this_device_cannot_open_for_the_team_s_copy() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(settings(6000), TeamSecrets::Keep)])
        .await
        .unwrap();
    let sealed = stored(&world, "password").unwrap();

    let saved = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![edit(settings(56432), Vec::new(), Vec::new())])
        .await
        .unwrap();

    assert_eq!((saved.edits, saved.unsent), (1, 0), "{saved:?}");
    assert_eq!(port(&world), Some(json!(56432)));
    assert_eq!(stored(&world, "password"), Some(sealed));
}

#[tokio::test]
async fn an_edit_that_moves_the_copy_seals_the_team_s_secrets_again_for_the_new_destination() {
    let world = world().await;
    let both = TeamSecrets::Set(vec![
        secret(SecretKind::Password, "s3cret"),
        secret(SecretKind::SshPassword, "tunnel"),
    ]);
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(tunnelled(5432), both)])
        .await
        .unwrap();
    pulled(&world.editor).await;

    let moved = world
        .editor
        .sync
        .publish_team_connections(world.team, vec![edit(tunnelled(5433), Vec::new(), Vec::new())])
        .await
        .unwrap();
    pulled(&world.viewer).await;

    assert_eq!((moved.unsent, moved.secrets_left_out), (0, None), "{moved:?}");
    let mut opened = secrets(&world.viewer, world.team).await;
    opened.sort_by_key(|(kind, _)| kind.to_string());
    assert_eq!(
        opened,
        vec![
            (SecretKind::Password, "s3cret".to_owned()),
            (SecretKind::SshPassword, "tunnel".to_owned())
        ]
    );
}

#[tokio::test]
async fn an_edit_sets_what_it_names_clears_what_it_cleared_and_leaves_the_rest() {
    let world = world().await;
    let both = TeamSecrets::Set(vec![
        secret(SecretKind::Password, "s3cret"),
        secret(SecretKind::SshPassword, "tunnel"),
    ]);
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(tunnelled(5432), both)])
        .await
        .unwrap();
    let tunnel = stored(&world, "ssh_password").unwrap();

    let typed = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![edit(
                tunnelled(5432),
                vec![secret(SecretKind::Password, "typed")],
                Vec::new(),
            )],
        )
        .await
        .unwrap();
    let after_typed = stored(&world, "ssh_password");
    let renamed = world
        .owner
        .sync
        .publish_team_connections(world.team, vec![edit(tunnelled(5432), Vec::new(), Vec::new())])
        .await
        .unwrap();
    let cleared = world
        .owner
        .sync
        .publish_team_connections(
            world.team,
            vec![edit(tunnelled(5432), Vec::new(), vec![SecretKind::Password])],
        )
        .await
        .unwrap();

    assert_eq!(typed.edits, 1, "{typed:?}");
    assert_eq!(after_typed, Some(tunnel));
    assert_eq!((renamed.edits, renamed.secrets_left_out), (0, None), "{renamed:?}");
    assert_eq!(cleared.edits, 1, "{cleared:?}");
    assert!(stored(&world, "password").is_none());
}

// The editor renamed the connection after the owner's last pull, so the owner's push meets a conflict over the name. The
// password the owner changed waits with that conflict instead of going up beside the copy the team turned down, and
// Keep Theirs leaves the team's.
#[tokio::test]
async fn a_password_sent_with_a_connection_the_team_turns_down_waits_with_its_conflict() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let sealed = stored(&world, "password").unwrap();
    let mut mine = settings(5432);
    mine["name"] = json!("Shop (owner)");
    let changed = TeamSecrets::Set(vec![secret(SecretKind::Password, "changed")]);
    published_offline(&world.owner, world.team, connection(mine, changed)).await;
    let mut theirs = settings(5432);
    theirs["name"] = json!("Shop (editor)");

    let (reached, release) = world.owner.wire.hold_next_push();
    let renamed_there = async {
        reached.notified().await;
        world
            .editor
            .sync
            .publish_team_connections(world.team, vec![connection(theirs, TeamSecrets::Keep)])
            .await
            .unwrap();
        release.notify_one();
    };
    tokio::join!(world.owner.pass(), renamed_there);
    let while_open = stored(&world, "password");
    decide(&world.owner, ConflictChoice::KeepTheirs).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(while_open, Some(sealed.clone()));
    assert_eq!(stored(&world, "password"), Some(sealed));
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

// Turning the code off is the person's own change: the TOTP secret the copy no longer uses goes, the rest stay.
#[tokio::test]
async fn an_edit_that_stops_asking_for_a_code_drops_only_the_totp_secret() {
    let world = world().await;
    let with_code = |mode: &str| {
        let mut fields = tunnelled(5432);
        fields["sshConfig"]["totpMode"] = json!(mode);
        fields
    };
    let all = TeamSecrets::Set(vec![
        secret(SecretKind::Password, "s3cret"),
        secret(SecretKind::SshPassword, "tunnel"),
        secret(SecretKind::SshTotpSecret, "JBSWY3DP"),
    ]);
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![connection(with_code("Auto Generate"), all)])
        .await
        .unwrap();
    let (password, tunnel) = (stored(&world, "password"), stored(&world, "ssh_password"));

    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![edit(with_code("none"), Vec::new(), Vec::new())])
        .await
        .unwrap();

    assert!(stored(&world, "ssh_totp_secret").is_none());
    assert_eq!(stored(&world, "password"), password);
    assert_eq!(stored(&world, "ssh_password"), tunnel);
}

fn named(port: u16, name: &str) -> Value {
    let mut fields = settings(port);
    fields["name"] = json!(name);
    fields
}

// Only the name is contested: the owner's own move to 6000 outlives Keep Theirs, so the password it sealed for 6000 is
// the one that fits the team's copy and goes up.
#[tokio::test]
async fn keep_theirs_keeps_the_password_sealed_for_a_move_of_mine_that_outlives_it() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let resealed = TeamSecrets::Set(vec![secret(SecretKind::Password, "s3cret")]);
    published_offline(&world.owner, world.team, connection(named(6000, "Owner's"), resealed)).await;
    world
        .editor
        .sync
        .publish_team_connections(world.team, vec![connection(named(5432, "Editor's"), TeamSecrets::Keep)])
        .await
        .unwrap();
    world.owner.pass().await;

    decide(&world.owner, ConflictChoice::KeepTheirs).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(port(&world), Some(json!(6000)));
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

// Only the name is contested and the editor moved the port: Keep Mine leaves the editor's port, so the team's password
// sealed for it stays and the owner's, sealed for the old port, does not go up.
#[tokio::test]
async fn keep_mine_keeps_the_team_s_password_when_only_it_fits_the_copy() {
    let world = world().await;
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    let changed = TeamSecrets::Set(vec![secret(SecretKind::Password, "changed")]);
    published_offline(&world.owner, world.team, connection(named(5432, "Owner's"), changed)).await;
    let resealed = TeamSecrets::Set(vec![secret(SecretKind::Password, "s3cret")]);
    world
        .editor
        .sync
        .publish_team_connections(world.team, vec![connection(named(7000, "Editor's"), resealed)])
        .await
        .unwrap();
    world.owner.pass().await;

    decide(&world.owner, ConflictChoice::KeepMine).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert_eq!(port(&world), Some(json!(7000)));
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

// The owner renamed the connection offline, which leaves its password as the team holds it, and the editor removed it
// meanwhile.
async fn renamed_while_removed(world: &World) {
    world
        .owner
        .sync
        .publish_team_connections(world.team, vec![with_password(5432, "s3cret")])
        .await
        .unwrap();
    pulled(&world.editor).await;
    published_offline(
        &world.owner,
        world.team,
        connection(named(5432, "Owner's"), TeamSecrets::Keep),
    )
    .await;
    world
        .editor
        .sync
        .remove_team_items(
            world.team,
            vec![TeamItemRef {
                kind: TeamLibraryKind::Connection,
                id: connection_id(),
            }],
        )
        .await
        .unwrap();
    world.owner.pass().await;
}

// The pulled deletion takes the password the rename left as it was, as the team did, and Keep Mine brings the
// connection back with it.
#[tokio::test]
async fn keep_mine_against_a_deletion_brings_the_connection_back_with_its_password() {
    let world = world().await;
    renamed_while_removed(&world).await;
    let held = held_envelopes(&world.owner, world.team);
    let while_open = stored(&world, "password");

    decide(&world.owner, ConflictChoice::KeepMine).await;
    pulled(&world.viewer).await;

    let expected = vec![(SecretKind::Password, "s3cret".to_owned())];
    assert!(held.is_empty(), "{held:?}");
    assert!(while_open.is_none());
    assert_eq!(port(&world), Some(json!(5432)));
    let current = world.owner.keys.team_keys(world.team).await.unwrap().version.unwrap();
    assert_eq!(stored(&world, "password").unwrap()["kv"], current.get());
    assert_eq!(secrets(&world.owner, world.team).await, expected);
    assert_eq!(secrets(&world.viewer, world.team).await, expected);
}

// Keep Mine against a deletion takes the policy read before it puts a kept password back, so a server the policy forbids
// refuses it with the store as it was (0055).
#[tokio::test]
async fn keep_mine_on_a_server_the_policy_forbids_puts_no_kept_password_back() {
    let world = world().await;
    renamed_while_removed(&world).await;
    let open = world.owner.sync.conflicts().await.unwrap();
    world
        .owner
        .policy_allows
        .store(false, std::sync::atomic::Ordering::SeqCst);

    let refused = world
        .owner
        .sync
        .resolve_conflict(open[0].key.clone(), open[0].digest, ConflictChoice::KeepMine)
        .await;
    let held = held_envelopes(&world.owner, world.team);
    let still_open = world.owner.sync.conflicts().await.unwrap().len();

    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(refused.err().map(|error| error.code()), Some("sync.not_allowed"));
    assert!(held.is_empty(), "{held:?}");
    assert_eq!(still_open, 1);
}

// Polls once, so a test can tell a wait from a return without driving the future to its end.
async fn polled<F: std::future::Future + Unpin>(future: &mut F) -> std::task::Poll<F::Output> {
    std::future::poll_fn(|cx| std::task::Poll::Ready(std::pin::Pin::new(&mut *future).poll(cx))).await
}

// Returns once a write is in flight on the store.
async fn writing(store: &tablepro_storage::TeamLibraryStore) {
    loop {
        let mut settled = Box::pin(store.settled());
        if polled(&mut settled).await.is_pending() {
            return;
        }
        tokio::task::yield_now().await;
    }
}

// A Keep Mine dropped while it puts a kept password back keeps its policy read inside that write, so a policy change
// lands only after the password is back (0055).
#[tokio::test]
async fn a_keep_mine_dropped_during_its_restore_holds_the_policy_read_until_the_password_is_back() {
    let world = world().await;
    renamed_while_removed(&world).await;
    let open = world.owner.sync.conflicts().await.unwrap();
    let store = world.owner.store.clone().unwrap();
    let team = tablepro_sync::api::ids::ScopeName::Team(world.team).wire();
    // Other handles on the same file: one whose write holds the file's lock, so the restore's write waits behind it
    // while its reads go on, and one that reads the file as it is.
    let elsewhere = || {
        let paths = tablepro_storage::StoragePaths::under(
            &world.dir.path().join("dev_owner"),
            "tablepro",
            "app.tablepro.TablePro",
        );
        tablepro_storage::TeamLibraryStore::new(&paths, store.owner().clone())
    };
    let (blocking, peek) = (elsewhere(), elsewhere());
    let (holding, held) = tokio::sync::oneshot::channel();
    let (go, gone) = std::sync::mpsc::channel::<()>();
    let blocker = {
        let team = team.clone();
        std::thread::spawn(move || {
            blocking
                .update_local_blocking(&team, move |_| {
                    let _ = holding.send(());
                    let _ = gone.recv();
                })
                .unwrap();
        })
    };
    held.await.unwrap();

    let mut resolving = Box::pin(world.owner.sync.resolve_conflict(
        open[0].key.clone(),
        open[0].digest,
        ConflictChoice::KeepMine,
    ));
    let ended = tokio::select! {
        resolved = &mut resolving => Some(resolved.map_err(|error| error.code())),
        () = writing(&store) => None,
    };
    drop(resolving);
    let changing = {
        let (gate, team) = (Arc::clone(&world.owner.policy_gate), team.clone());
        std::thread::spawn(move || {
            gate.change(|| {
                peek.team_blocking(&team)
                    .unwrap()
                    .is_some_and(|team| !team.envelopes.is_empty())
            })
        })
    };
    // The change waits for the reads, so a read taken now waits too.
    loop {
        if changing.is_finished() {
            break;
        }
        let mut reading = Box::pin(world.owner.policy_gate.read());
        if polled(&mut reading).await.is_pending() {
            break;
        }
        tokio::task::yield_now().await;
    }
    go.send(()).unwrap();
    blocker.join().unwrap();
    let back_before_the_change = changing.join().unwrap();

    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(ended, None, "Keep Mine ended while the store was held");
    assert!(
        back_before_the_change,
        "the policy changed before the kept password was back"
    );
}

// Keep Theirs takes the deletion whole: the password the conflict held back goes with the connection.
#[tokio::test]
async fn keep_theirs_against_a_deletion_takes_the_password_with_the_connection() {
    let world = world().await;
    renamed_while_removed(&world).await;

    decide(&world.owner, ConflictChoice::KeepTheirs).await;

    let connection = world
        .server
        .stored(ScopeOwner::Team(world.team), "library_connection", &connection_id());
    assert!(connection.is_some_and(|record| record.deleted.is_some()));
    assert!(stored(&world, "password").is_none());
    assert!(held_envelopes(&world.owner, world.team).is_empty());
    assert!(world.owner.sync.unsent_team_edits().await.unwrap().is_empty());
}

// A team rotation while the choice waits: Keep Mine sends the password sealed under the version the key moved on to.
#[tokio::test]
async fn keep_mine_after_a_rotation_seals_the_kept_password_under_the_current_version() {
    let world = world().await;
    renamed_while_removed(&world).await;
    let before = world.owner.keys.team_keys(world.team).await.unwrap().version.unwrap();
    world.server.set_rotation_due(world.team, true);
    world.owner.pass().await;
    world.server.set_rotation_due(world.team, false);

    decide(&world.owner, ConflictChoice::KeepMine).await;
    pulled(&world.viewer).await;

    let current = world.owner.keys.team_keys(world.team).await.unwrap().version.unwrap();
    assert!(current.get() > before.get(), "{before:?} {current:?}");
    assert_eq!(stored(&world, "password").unwrap()["kv"], current.get());
    assert_eq!(
        secrets(&world.viewer, world.team).await,
        vec![(SecretKind::Password, "s3cret".to_owned())]
    );
}
