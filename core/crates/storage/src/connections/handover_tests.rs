#![expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]

use serde_json::json;
use tablepro_core::{AiPolicy, ExternalAccess, NetworkOptions, SafeModeLevel, TlsConfig};

use super::*;
use crate::connections::{ConnectionDetails, DeviceOnly, LibraryChange};
use crate::{LibraryWrite, StoragePaths};

fn store(dir: &std::path::Path) -> ConnectionStore {
    ConnectionStore::new(&StoragePaths::under(dir, "tablepro", "app.tablepro.TablePro"))
}

fn saved(id: u128, name: &str) -> SavedConnection {
    SavedConnection {
        id: Uuid::from_u128(id),
        name: name.to_owned(),
        driver_id: "PostgreSQL".to_owned(),
        host: "db".to_owned(),
        port: 5432,
        database: String::new(),
        username: "app".to_owned(),
        tls: TlsConfig::disabled(),
        safe_mode: SafeModeLevel::Silent,
        external_access: ExternalAccess::default(),
        ai_policy: AiPolicy::default(),
        query_timeout_secs: None,
        auth_mode: Default::default(),
        ssh: None,
        last_opened_at: None,
        color: None,
        group_id: None,
        project_id: None,
        order: 0,
        tags: Vec::new(),
        icon: None,
        options: NetworkOptions::default(),
        details: ConnectionDetails::default(),
        device: DeviceOnly::default(),
        unknown: Default::default(),
    }
}

fn ssh_profile(host: &str) -> SshProfile {
    serde_json::from_value(json!({
        "id": Uuid::from_u128(5), "name": "bastion", "host": host, "port": 2222, "auth": {"kind": "agent"},
    }))
    .unwrap()
}

fn credential_profile() -> CredentialProfile {
    serde_json::from_value(json!({
        "id": Uuid::from_u128(6), "name": "reader", "username": "app_reader", "password": {"mode": "stored"},
    }))
    .unwrap()
}

fn linked(id: u128, ssh: Option<Uuid>, credentials: Option<Uuid>) -> LibraryChange {
    let mut connection = saved(id, "prod");
    connection.details.ssh_profile_id = ssh;
    connection.details.credential_profile_id = credentials;
    LibraryChange::Connection {
        connection: Box::new(connection),
        favorite: false,
    }
}

// What the host was asked to do, in order, as the FFI's handover does it: the copies between the plan and the finish.
#[derive(Default)]
struct Host {
    calls: Vec<String>,
    refuse_copies: bool,
}

impl Host {
    fn hand_over(&mut self, store: &ConnectionStore) -> bool {
        let Some(mut plan) = store.plan_profile_handover_blocking().unwrap() else {
            return true;
        };
        let refuse = self.refuse_copies;
        let calls = &mut self.calls;
        plan.profiles.retain(|handed| {
            for connection in &handed.connections {
                let tunnel = connection.ssh.as_ref().map(|ssh| ssh.host.clone()).unwrap_or_default();
                calls.push(format!(
                    "copy {} to {} {tunnel}",
                    id_of(&handed.profile),
                    connection.id.as_u128()
                ));
            }
            handed.connections.is_empty() || !refuse
        });
        store
            .finish_profile_handover_blocking(plan, |profile| {
                calls.push(format!("delete {}", id_of(profile)));
                true
            })
            .unwrap()
    }
}

fn id_of(profile: &PulledProfileDeletion) -> u128 {
    match profile {
        PulledProfileDeletion::Ssh(profile) => profile.id.as_u128(),
        PulledProfileDeletion::Credential(profile) => profile.id.as_u128(),
    }
}

fn connection(store: &ConnectionStore, id: u128) -> SavedConnection {
    store
        .list_blocking()
        .unwrap()
        .connections
        .iter()
        .find(|saved| saved.id == Uuid::from_u128(id))
        .unwrap()
        .clone()
}

// The connections take the settings of the profile's last version a pull wrote, then its items go.
#[test]
fn a_pulled_deletion_hands_the_profile_as_last_written_to_its_connections_then_deletes_its_items() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store.keep_pulled_profile_deletions();
    let (ssh, credentials) = (ssh_profile("edge"), credential_profile());
    store
        .apply_synced_blocking(|_| {
            vec![
                LibraryChange::SshProfile(ssh.clone()),
                LibraryChange::CredentialProfile(credentials.clone()),
                linked(1, Some(ssh.id), None),
                linked(2, None, Some(credentials.id)),
                linked(3, None, None),
            ]
        })
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh_profile("edge-2"))])
        .unwrap();
    store
        .apply_synced_blocking(|_| {
            vec![
                LibraryChange::SshProfileGone(ssh.id),
                LibraryChange::CredentialProfileGone(credentials.id),
            ]
        })
        .unwrap();
    let untouched = connection(&store, 3);
    let mut host = Host::default();

    assert!(host.hand_over(&store));
    let (tunneled, signed_in, other) = (connection(&store, 1), connection(&store, 2), connection(&store, 3));

    host.calls.sort();
    assert_eq!(
        host.calls,
        ["copy 5 to 1 edge-2", "copy 6 to 2 ", "delete 5", "delete 6"]
    );
    assert_eq!(tunneled.details.ssh_profile_id, None);
    assert!(tunneled.device.ssh_profile_unlinked);
    let tunnel = tunneled.ssh.unwrap();
    assert_eq!(
        (tunnel.host.as_str(), tunnel.port, tunnel.enabled),
        ("edge-2", Some(2222), true)
    );
    assert_eq!(signed_in.details.credential_profile_id, None);
    assert_eq!(signed_in.username, "app_reader");
    assert_eq!(other, untouched);
    assert!(!store.has_pulled_profile_deletions());
}

#[test]
fn a_connection_both_deleted_profiles_linked_takes_both() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store.keep_pulled_profile_deletions();
    let (ssh, credentials) = (ssh_profile("edge"), credential_profile());
    store
        .apply_synced_blocking(|_| {
            vec![
                LibraryChange::SshProfile(ssh.clone()),
                LibraryChange::CredentialProfile(credentials.clone()),
                linked(1, Some(ssh.id), Some(credentials.id)),
            ]
        })
        .unwrap();
    store
        .apply_synced_blocking(|_| {
            vec![
                LibraryChange::SshProfileGone(ssh.id),
                LibraryChange::CredentialProfileGone(credentials.id),
            ]
        })
        .unwrap();

    assert!(Host::default().hand_over(&store));
    let handed = connection(&store, 1);

    assert_eq!(handed.details.ssh_profile_id, None);
    assert_eq!(handed.details.credential_profile_id, None);
    assert_eq!(handed.ssh.map(|ssh| ssh.host), Some("edge".to_owned()));
    assert_eq!(handed.username, "app_reader");
}

#[test]
fn nothing_is_kept_before_a_host_asks_nor_for_a_removal_that_is_not_a_pull() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let ssh = ssh_profile("edge");
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone())])
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfileGone(ssh.id)])
        .unwrap();
    let before_asking = store.has_pulled_profile_deletions();
    store.keep_pulled_profile_deletions();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone())])
        .unwrap();

    store
        .rebuild_library_blocking(LibraryWrite::default(), std::time::SystemTime::now())
        .unwrap();

    assert!(!before_asking);
    assert!(store.list_blocking().unwrap().ssh_profiles.is_empty());
    assert!(!store.has_pulled_profile_deletions());
}

#[test]
fn a_profile_a_later_pull_brought_back_keeps_its_connections_and_its_items() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store.keep_pulled_profile_deletions();
    let ssh = ssh_profile("edge");
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone()), linked(1, Some(ssh.id), None)])
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfileGone(ssh.id)])
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone())])
        .unwrap();
    let mut host = Host::default();

    assert!(host.hand_over(&store));

    assert!(host.calls.is_empty(), "{:?}", host.calls);
    assert_eq!(connection(&store, 1).details.ssh_profile_id, Some(ssh.id));
    assert!(!store.has_pulled_profile_deletions());
}

#[test]
fn a_copy_that_fails_keeps_the_link_and_the_items_for_the_next_handover() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store.keep_pulled_profile_deletions();
    let ssh = ssh_profile("edge");
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone()), linked(1, Some(ssh.id), None)])
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfileGone(ssh.id)])
        .unwrap();
    let mut refusing = Host {
        refuse_copies: true,
        ..Host::default()
    };

    assert!(refusing.hand_over(&store));
    let kept = connection(&store, 1);
    let waiting = store.has_pulled_profile_deletions();
    let mut host = Host::default();
    assert!(host.hand_over(&store));

    assert_eq!(refusing.calls, ["copy 5 to 1 edge"]);
    assert_eq!(kept.details.ssh_profile_id, Some(ssh.id));
    assert!(waiting);
    assert_eq!(host.calls, ["copy 5 to 1 edge", "delete 5"]);
    assert_eq!(connection(&store, 1).details.ssh_profile_id, None);
    assert!(!store.has_pulled_profile_deletions());
}

// A pull that writes the file between the plan and the finish, as one can since pulls do not take the library's lock,
// leaves the handover for the next try against the file as it is then.
#[test]
fn a_file_changed_since_the_plan_takes_nothing_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store.keep_pulled_profile_deletions();
    let ssh = ssh_profile("edge");
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh.clone()), linked(1, Some(ssh.id), None)])
        .unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfileGone(ssh.id)])
        .unwrap();
    let plan = store.plan_profile_handover_blocking().unwrap().unwrap();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfile(ssh_profile("edge-2"))])
        .unwrap();
    let mut deleted = false;

    let finished = store
        .finish_profile_handover_blocking(plan, |_| {
            deleted = true;
            true
        })
        .unwrap();
    let mut host = Host::default();
    assert!(host.hand_over(&store));

    assert!(!finished);
    assert!(!deleted);
    assert!(host.calls.is_empty(), "the profile is back: {:?}", host.calls);
    assert_eq!(connection(&store, 1).details.ssh_profile_id, Some(ssh.id));
    assert!(!store.has_pulled_profile_deletions());
}

// A connection this build cannot read may still use the profile, so its items wait while the store holds one, and a
// rebuild that sets that file aside drops the wait.
#[test]
fn the_items_stay_while_the_store_holds_a_connection_this_build_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let ssh = ssh_profile("edge");
    let mut readable = saved(1, "prod");
    readable.details.ssh_profile_id = Some(ssh.id);
    let mut future = serde_json::to_value(saved(3, "future")).unwrap();
    future["safe_mode"] = json!("someday");
    std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    std::fs::write(
        store.path(),
        serde_json::to_vec(&json!({
            "version": 1,
            "connections": [serde_json::to_value(&readable).unwrap(), future],
            "ssh_profiles": [serde_json::to_value(&ssh).unwrap()],
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(store.list_blocking().unwrap().ssh_profiles.len(), 1);
    store.keep_pulled_profile_deletions();
    store
        .apply_synced_blocking(|_| vec![LibraryChange::SshProfileGone(ssh.id)])
        .unwrap();
    let mut host = Host::default();

    assert!(host.hand_over(&store));

    let (handed, waiting) = (connection(&store, 1), store.has_pulled_profile_deletions());
    store
        .rebuild_library_blocking(LibraryWrite::default(), std::time::SystemTime::now())
        .unwrap();

    assert_eq!(host.calls, ["copy 5 to 1 edge"]);
    assert_eq!(handed.details.ssh_profile_id, None);
    assert!(waiting);
    assert!(
        !store.has_pulled_profile_deletions(),
        "a rebuild leaves the file whose connections the items waited for"
    );
}
