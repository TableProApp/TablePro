#![expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing here"
)]

use secrecy::SecretString;
use serde_json::json;
use tablepro_storage::{TeamLibraryDeparted, TeamLibraryKind, TeamLibrarySave};

use super::*;

fn wire(n: u128) -> String {
    ScopeName::Team(TeamId(Uuid::from_u128(n))).wire()
}

// Names what it is asked to, into a list the test keeps past the control.
struct Naming(Arc<std::sync::Mutex<Vec<(TeamId, String)>>>);

#[async_trait::async_trait]
impl TeamLibraryControl for Naming {
    async fn teams_to_name(&self) -> Result<Vec<TeamId>, SyncError> {
        Ok(vec![TeamId(Uuid::from_u128(5))])
    }

    async fn name_teams(&self, names: Vec<(TeamId, String)>) -> Result<(), SyncError> {
        self.0.lock().unwrap().extend(names);
        Ok(())
    }
}

fn acme() -> tablepro_account::Profile {
    tablepro_account::Profile {
        id: "acct_1".to_owned(),
        email: "owner@example.com".to_owned(),
        name: None,
        licenses: Vec::new(),
        teams: vec![tablepro_account::Membership {
            team: tablepro_account::TeamClaim {
                id: wire(5),
                name: "Acme".to_owned(),
            },
            role: "owner".to_owned(),
            has_seat: true,
        }],
    }
}

// A profile read that waits until the test lets it go, and says when it started.
fn held_profile() -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
    impl Future<Output = Result<tablepro_account::Profile, tablepro_account::AccountError>>,
) {
    let (reached, reached_rx) = tokio::sync::oneshot::channel();
    let (go, go_rx) = tokio::sync::oneshot::channel::<()>();
    let read = async move {
        reached.send(()).unwrap();
        go_rx.await.unwrap();
        Ok(acme())
    };
    (reached_rx, go, read)
}

fn tasks() -> Tasks {
    Tasks::new(tokio::runtime::Handle::current())
}

// A slow profile read never keeps the engine, and with it the state file, from closing.
#[tokio::test(flavor = "multi_thread")]
async fn the_profile_read_holds_no_engine_and_names_the_teams_once_back() {
    let named = Arc::default();
    let control = Arc::new(Naming(Arc::clone(&named)));
    let (reached, go, read) = held_profile();
    let naming = tasks().spawn_task(name_teams_from(
        Arc::clone(&control) as Arc<dyn TeamLibraryControl>,
        read,
    ));

    reached.await.unwrap();
    let held_during_the_read = Arc::strong_count(&control);
    go.send(()).unwrap();
    naming.await.unwrap();

    assert_eq!(held_during_the_read, 1);
    assert_eq!(
        *named.lock().unwrap(),
        vec![(TeamId(Uuid::from_u128(5)), "Acme".to_owned())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_closed_during_the_profile_read_keeps_no_names() {
    let named = Arc::default();
    let control = Arc::new(Naming(Arc::clone(&named)));
    let (reached, go, read) = held_profile();
    let naming = tasks().spawn_task(name_teams_from(control as Arc<dyn TeamLibraryControl>, read));

    reached.await.unwrap();
    go.send(()).unwrap();
    naming.await.unwrap();

    assert!(named.lock().unwrap().is_empty());
}

fn saved_connection() -> SavedConnection {
    team_connection(
        Uuid::from_u128(1),
        &json!({"name": "Shop", "host": "db", "port": 5432, "database": "shop", "username": "app",
            "type": "PostgreSQL"}),
        DriverNames::Mac,
    )
}

fn signed_in(account: u128) -> StateIdentity {
    StateIdentity::Service {
        origin: Origin::parse("https://api.tablepro.app").unwrap(),
        sign_in: "sign-in".to_owned(),
        account: AccountId(Uuid::from_u128(account)),
        device_row: tablepro_sync::api::ids::DeviceRowId("dev_1".to_owned()),
    }
}

// The owner a call names must be the engine's, in either spelling of the account; another account's is refused.
#[test]
fn a_call_for_another_owner_is_refused_and_either_spelling_of_this_one_passes() {
    let identity = signed_in(9);
    let owner = owner_of(&identity).unwrap();
    let by_typeid = TeamLibraryOwner {
        origin: "https://api.tablepro.app/".to_owned(),
        account_id: format!("acct_{}", wire(9).trim_start_matches("team_")),
    };
    let by_uuid = TeamLibraryOwner {
        origin: "https://api.tablepro.app".to_owned(),
        account_id: Uuid::from_u128(9).to_string(),
    };
    let other = TeamLibraryOwner {
        origin: "https://api.tablepro.app".to_owned(),
        account_id: Uuid::from_u128(10).to_string(),
    };

    assert_eq!(
        Some(owner),
        team_library_owner("https://api.tablepro.app", &Uuid::from_u128(9).to_string())
    );
    assert!(check_owner(&by_typeid, &identity).is_ok());
    assert!(check_owner(&by_uuid, &identity).is_ok());
    assert_eq!(
        check_owner(&other, &identity).unwrap_err().code(),
        "sync.team_library.other_owner"
    );
    assert_eq!(
        check_owner(&other, &signed_in(10)).map_err(|error| error.code().to_owned()),
        Ok(())
    );
}

#[test]
fn an_owner_is_spelled_one_way_whether_the_account_names_it_by_uuid_or_typeid() {
    let uuid = Uuid::from_u128(0x0193_a1b2_c3d4_7e5f_8a9b_0c1d_2e3f_4a5b);
    let typeid = format!("acct_{}", wire(uuid.as_u128()).trim_start_matches("team_"));

    let by_uuid = team_library_owner("https://api.tablepro.app/v2", &uuid.to_string()).unwrap();
    let by_typeid = team_library_owner("https://api.tablepro.app:443", &typeid).unwrap();

    assert_eq!(by_uuid, by_typeid);
    assert_eq!(by_uuid.origin, "https://api.tablepro.app");
    assert_eq!(by_uuid.account_id, AccountId(uuid).to_wire());
    assert!(team_library_owner("not a url", &typeid).is_none());
    assert!(team_library_owner("https://api.tablepro.app", "team_x").is_none());
}

// The device's secrets as a test sets them, by parent, record and kind; it keeps only the kinds it is given.
struct Kept(Vec<(Kind, Uuid, SecretKind, &'static str)>);

#[async_trait::async_trait]
impl DeviceSecrets for Kept {
    fn kinds(&self, parent: Kind) -> Vec<SecretKind> {
        self.0
            .iter()
            .filter(|(kind, ..)| *kind == parent)
            .map(|(_, _, secret, _)| secret.clone())
            .collect()
    }

    async fn hold(&self) -> Box<dyn Send> {
        Box::new(())
    }

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, tablepro_sync::api::AdapterError> {
        Ok(self
            .0
            .iter()
            .find(|(kind, id, held, _)| *kind == secret.parent && *id == secret.parent_id && *held == secret.secret)
            .map(|(.., value)| SecretString::from((*value).to_owned())))
    }

    async fn store(&self, _: &SecretRef, _: &SecretString) -> Result<(), tablepro_sync::api::AdapterError> {
        Ok(())
    }

    async fn delete(&self, _: &SecretRef) -> Result<(), tablepro_sync::api::AdapterError> {
        Ok(())
    }
}

fn named(secrets: &TeamSecrets) -> Vec<(String, String)> {
    let TeamSecrets::Set(secrets) = secrets else {
        return Vec::new();
    };
    secrets
        .iter()
        .map(|secret| (secret.kind.to_string(), secret.value.expose_secret().to_owned()))
        .collect()
}

// A connection linked to a credential profile and an SSH profile signs in with theirs, so the team gets theirs; the
// rest are the connection's own, and an empty one is none. A key passphrase, which opens a key file on this device,
// never goes.
#[tokio::test]
async fn a_saved_connection_publishes_the_secrets_it_signs_in_with_its_profiles_first() {
    let (credential, ssh) = (Uuid::from_u128(20), Uuid::from_u128(21));
    let mut saved = saved_connection();
    saved.details.credential_profile_id = Some(credential);
    saved.details.ssh_profile_id = Some(ssh);
    let profile = SshProfile {
        id: ssh,
        name: "Bastion".to_owned(),
        ssh: tablepro_storage::SavedSshConfig::new("bastion", tablepro_storage::SavedSshAuth::Password),
    };
    let device: Arc<dyn DeviceSecrets> = Arc::new(Kept(vec![
        (Kind::Connection, saved.id, SecretKind::Password, "own"),
        (Kind::Connection, saved.id, SecretKind::SshPassword, "own-tunnel"),
        (Kind::Connection, saved.id, SecretKind::SshKeyPassphrase, "own-key"),
        (Kind::Connection, saved.id, SecretKind::SslKeyPassphrase, "own-tls-key"),
        (Kind::Connection, saved.id, SecretKind::SshTotpSecret, ""),
        (Kind::CredentialProfile, credential, SecretKind::Password, "profile"),
        (Kind::SshProfile, ssh, SecretKind::SshPassword, "profile-tunnel"),
    ]));

    let linked = saved_secrets(Some(&device), &saved, std::slice::from_ref(&profile))
        .await
        .unwrap();
    let profile_gone = saved_secrets(Some(&device), &saved, &[]).await.unwrap();
    saved.details.credential_profile_id = None;
    let own = saved_secrets(Some(&device), &saved, &[]).await.unwrap();
    let unread = saved_secrets(None, &saved, &[]).await.unwrap();

    assert_eq!(
        named(&linked),
        vec![
            ("password".to_owned(), "profile".to_owned()),
            ("ssh_password".to_owned(), "profile-tunnel".to_owned()),
        ]
    );
    assert_eq!(
        named(&profile_gone),
        vec![
            ("password".to_owned(), "profile".to_owned()),
            ("ssh_password".to_owned(), "own-tunnel".to_owned()),
        ]
    );
    assert_eq!(
        named(&own),
        vec![
            ("password".to_owned(), "own".to_owned()),
            ("ssh_password".to_owned(), "own-tunnel".to_owned()),
        ]
    );
    assert_eq!(unread, TeamSecrets::Keep);
}

// A publish seals only for the destination the library still holds: a record the app read before a save moved the
// connection, or one the library no longer holds, keeps the team's secrets as they are.
#[test]
fn a_published_copy_the_library_moved_since_names_no_secret() {
    let held = vec![saved_connection()];
    let current = published(&saved_connection(), DriverNames::Mac, &[]);
    let mut moved_saved = saved_connection();
    "elsewhere".clone_into(&mut moved_saved.host);
    let moved = published(&moved_saved, DriverNames::Mac, &[]);
    let mut renamed_saved = saved_connection();
    "Renamed".clone_into(&mut renamed_saved.name);
    let renamed = published(&renamed_saved, DriverNames::Mac, &[]);
    let mut other_saved = saved_connection();
    other_saved.id = Uuid::from_u128(2);
    let other = published(&other_saved, DriverNames::Mac, &[]);

    assert!(still_goes_where_published(&held, &[], &current, DriverNames::Mac).is_some());
    assert!(still_goes_where_published(&held, &[], &renamed, DriverNames::Mac).is_some());
    assert!(still_goes_where_published(&held, &[], &moved, DriverNames::Mac).is_none());
    assert!(still_goes_where_published(&held, &[], &other, DriverNames::Mac).is_none());
}

fn team_item(tunnel: Value) -> TeamItem {
    TeamItem {
        item: tablepro_storage::TeamLibraryItem {
            kind: TeamLibraryKind::Connection,
            id: Uuid::from_u128(1).to_string(),
            fields: json!({"name": "Shop", "host": "db.internal", "port": 5432, "database": "shop", "username": "app",
                "type": "PostgreSQL", "tunnelCommand": tunnel}),
        },
        updated_by: None,
        updated_at_ms: None,
    }
}

fn shown(tunnel: Value) -> Option<SavedConnection> {
    item_connection(&team_item(tunnel), DriverNames::Mac)
}

fn ssm(target: &str) -> Value {
    json!({"method": "awsSSM", "awsTargetKind": "instance", "awsTarget": target, "awsProfile": "work",
        "awsRegion": "eu-west-1"})
}

fn tag(key: &str, value: &str) -> Value {
    json!({"method": "awsSSM", "awsTargetKind": "tag", "awsTagKey": key, "awsTagValue": value})
}

// 0126: documented targets, tags and plain kubectl values show with their tunnel.
#[test]
fn a_team_preset_kubectl_and_aws_read_as_meant_shows_with_its_tunnel() {
    for tunnel in [
        ssm("i-0123abcd"),
        ssm("i-0123456789abcdef0"),
        ssm(" i-0123456789abcdef0 "),
        ssm("mi-0123456789abcdef0"),
        ssm("ecs:prod_0123456789abcdef_0123456789abcdef-1234"),
        ssm("sagemaker-cluster:aa11bbbbb222_controller-group-i-111222333444555aa"),
        json!({"method": "awsSSM", "awsTarget": "i-0123456789abcdef0"}),
        tag("Name", "bastion"),
        tag("aws:cloudformation:stack-name", "Prod Stack, eu-west-1 (blue)"),
        tag(&"k".repeat(128), &"v".repeat(256)),
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres", "kubernetesNamespace": "db",
            "kubernetesContext": "arn:aws:eks:eu-west-1:123456789012:cluster/prod"}),
    ] {
        let saved = shown(tunnel.clone()).unwrap_or_else(|| panic!("refused {tunnel}"));
        assert!(saved.device.tunnel_command.is_some(), "{tunnel}");
    }
}

// The CLI reads a `file://` target as a file, so only a documented form passes.
#[test]
fn a_team_preset_kubectl_or_aws_would_misread_is_refused() {
    let mut refused = vec![
        ssm(""),
        ssm("i-0123"),
        ssm("i-0123456789ABCDEF0"),
        ssm("i-0123456789abcdef0 --profile=admin"),
        ssm("--target=i-0123456789abcdef0"),
        ssm("mi-0123abcd"),
        ssm("ecs:"),
        ssm("ecs:prod/../x"),
        ssm("file://~/.aws/credentials"),
        ssm("FILE://~/.aws/credentials"),
        ssm("fileb:///etc/hosts"),
        ssm("FileB://x"),
        ssm("web-bastion"),
        tag("", "bastion"),
        tag("   ", "bastion"),
        tag("Name", ""),
        tag("Name", "  "),
        tag(&"k".repeat(129), "bastion"),
        tag("Name", &"v".repeat(257)),
        json!({"method": "awsSSM", "awsTargetKind": "group", "awsTarget": "i-0123456789abcdef0"}),
        json!({"method": "awsSSM", "awsTargetKind": 1, "awsTarget": "i-0123456789abcdef0"}),
        json!({"method": "kubectl", "kubernetesResource": "--kubeconfig=/tmp/evil"}),
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres", "kubernetesNamespace": "-n"}),
        json!({"method": "kubectl", "kubernetesResource": "svc/postgres", "kubernetesContext": "prod admin"}),
    ];
    for (member, value) in [("awsProfile", "--debug"), ("awsRegion", "eu west 1")] {
        let mut flagged = ssm("i-0123456789abcdef0");
        flagged[member] = json!(value);
        refused.push(flagged.clone());
        let mut tagged = tag("Name", "bastion");
        tagged[member] = json!(value);
        refused.push(tagged);
    }
    for tunnel in refused {
        assert!(shown(tunnel.clone()).is_none(), "{tunnel}");
    }
}

// Earlier builds showed these rows with no tunnel, so hiding them would lose a working connection.
#[test]
fn what_no_team_runs_leaves_the_row_shown_without_a_tunnel() {
    let mut tagged = tag("Name", "bastion");
    tagged["awsTarget"] = json!("file://~/.aws/credentials");
    tagged["kubernetesResource"] = json!("--kubeconfig=/tmp/evil");
    tagged["command"] = json!("rm -rf ~");

    assert!(shown(tagged).is_some());
    for tunnel in [
        json!({"method": "custom", "command": "/usr/bin/env TOKEN=x nc db ${LOCAL_PORT}"}),
        json!({"method": "socat", "awsTarget": "--x"}),
    ] {
        let saved = shown(tunnel.clone()).unwrap_or_else(|| panic!("refused {tunnel}"));
        assert_eq!(saved.device.tunnel_command, None, "{tunnel}");
    }
}

// Signing in to another account deletes the last one's Team Library. My Queries can go up to the account that signs in
// next, so only what was in My Queries comes back there (0157).
#[tokio::test(flavor = "multi_thread")]
async fn another_account_s_sweep_puts_back_what_a_move_took_out_of_my_queries_and_no_team_s_text() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
    let saved = SavedQueryDatabase::open(&paths).await.unwrap();
    let last = TeamLibraryOwner {
        origin: "https://sync.example.com".to_owned(),
        account_id: "last".to_owned(),
    };
    let next = TeamLibraryOwner {
        account_id: "next".to_owned(),
        ..last.clone()
    };
    let gone = |n: u128, from: Option<String>, sql: &str| TeamLibraryDeparted {
        kind: TeamLibraryKind::Query,
        id: Uuid::from_u128(n).to_string(),
        from,
        relies_on: Some(wire(5)),
        fields: json!({"name": "Revenue", "query": sql, "sort_order": 0}),
    };
    let records = [gone(1, None, "select 1"), gone(2, Some(wire(5)), "select 2")];
    TeamLibraryStore::new(&paths, last.clone())
        .save_with_ledger_blocking(&wire(5), TeamLibrarySave::default(), |ledger| {
            ledger.departed.extend(records);
        })
        .unwrap();
    let texts = async || {
        let held = saved.saved_queries().contents().await.unwrap();
        held.queries.into_iter().map(|query| query.query).collect::<Vec<_>>()
    };

    for _ in 0..2 {
        delete_other_team_library_data(&tasks(), paths.clone(), Some(saved.clone()), Some(next.clone()))
            .await
            .unwrap();
        assert_eq!(texts().await, ["select 1"]);
    }
    assert!(!TeamLibraryStore::path_for(&paths, &last).exists());
}
