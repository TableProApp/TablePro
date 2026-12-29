// Team Library over the engine (`tablepro_sync::api::TeamLibraryControl`): the owner check, the publish of what the
// host's library holds, the sealed secrets it reads, the names of the teams, and the delete of other owners' data.

use std::future::Future;
use std::sync::Arc;

use secrecy::ExposeSecret;
use serde_json::Value;
use tablepro_account::Account;
use tablepro_core::DriverRegistry;
use tablepro_keys::encoding::{AccountId, Origin};
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_session::runtime::Tasks;
use tablepro_storage::{
    AwsTargetKind, ChangeJournal, ConnectionListState, SavedConnection, SavedQueryDatabase, SshProfile, StoragePaths,
    TeamLibraryKind, TeamLibraryOwner, TeamLibraryStore, TunnelCommandMethod,
};
use tablepro_sync::SyncError;
use tablepro_sync::adapters::library::{DriverNames, LocalUse, shared_row_local_uses, team_bundle, team_connection};
use tablepro_sync::adapters::store_journal::StoreJournal;
use tablepro_sync::api::ids::{ScopeName, typeid_uuid};
use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};
use tablepro_sync::api::state::StateIdentity;
use tablepro_sync::api::team_library::{
    SignInGuard, TeamConnection, TeamId, TeamItem, TeamLibraryControl, TeamLibraryError, TeamLibraryPolicy,
    TeamPublish, TeamSecret, TeamSecrets,
};
use tablepro_sync::service::{ServiceSync, keep_departed_queries};
use uuid::Uuid;

use crate::engines::session_of;
use crate::open::HostAccount;
use crate::service::{Call, SyncHost};

// A call's failure: the engine's, or a blocking task of the host's that did not finish.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error("{0}")]
    Task(String),
}

// The owner a service engine's sign-in binds its Team Library to, spelled as `team_library_owner` spells one.
pub fn owner_of(identity: &StateIdentity) -> Option<TeamLibraryOwner> {
    let StateIdentity::Service { origin, account, .. } = identity else {
        return None;
    };
    Some(TeamLibraryOwner {
        origin: origin.as_str().to_owned(),
        account_id: account.to_wire(),
    })
}

// A call names the owner it means, in either of the app's spellings, which must be the engine's: the engine an account
// switch opens has another, so a call the app started for one account never lands on the next one's library.
fn check_owner(expected: &TeamLibraryOwner, identity: &StateIdentity) -> Result<(), SyncError> {
    let expected = team_library_owner(&expected.origin, &expected.account_id).ok_or_else(|| malformed("owner"))?;
    if owner_of(identity).as_ref() != Some(&expected) {
        return Err(SyncError::from(TeamLibraryError::OtherOwner));
    }
    Ok(())
}

// One spelling of each owner, so the app's and the engine's name the same store file: the API's origin, and the
// account's UUID as the state file binds it, whether the account names it by UUID or by its `acct_` TypeID.
pub fn team_library_owner(api_origin: &str, account_id: &str) -> Option<TeamLibraryOwner> {
    let origin = Origin::of_url(api_origin).ok()?;
    let account = Uuid::parse_str(account_id)
        .ok()
        .or_else(|| typeid_uuid("acct_", account_id))?;
    Some(TeamLibraryOwner {
        origin: origin.as_str().to_owned(),
        account_id: AccountId(account).to_wire(),
    })
}

pub fn malformed(what: &'static str) -> SyncError {
    SyncError::from(TeamLibraryError::Malformed { what })
}

// A tunnel whose host or user `ssh` would read as an option or a shell word, refused as the Mac refuses a team copy
// (`refusedSSHDestination`): a teammate's copy never reaches `ssh` with one.
fn refused_destination(saved: &SavedConnection) -> bool {
    let Some(ssh) = saved.ssh.as_ref().filter(|ssh| ssh.enabled) else {
        return false;
    };
    let user = |name: Option<&String>| name.filter(|name| !name.is_empty()).cloned();
    std::iter::once((ssh.host.as_str(), ssh.port, user(ssh.username.as_ref())))
        .chain(
            ssh.jump_hosts
                .iter()
                .map(|hop| (hop.host.as_str(), hop.port, user(hop.username.as_ref()))),
        )
        .filter(|(host, _, _)| !host.trim().is_empty())
        .any(|(host, port, user)| tablepro_ssh::SshDestination::new(host, port, user).is_err())
}

// As `refused_destination` for `ssh` (0126); the CLI reads `--target=file://…` as a file and sends what it holds.
fn refused_tunnel(saved: &SavedConnection, bundle: &Value) -> bool {
    let Some(tunnel) = saved.device.tunnel_command.as_ref() else {
        let preset = bundle
            .get("tunnelCommand")
            .and_then(|tunnel| tunnel.get("method"))
            .and_then(Value::as_str);
        return matches!(preset, Some("kubectl" | "awsSSM"));
    };
    let flag_like = |value: &str| {
        let value = value.trim();
        value.starts_with('-') || value.chars().any(char::is_whitespace)
    };
    match (tunnel.method, tunnel.aws_target_kind) {
        (TunnelCommandMethod::Kubectl, _) => [
            &tunnel.kubernetes_resource,
            &tunnel.kubernetes_namespace,
            &tunnel.kubernetes_context,
        ]
        .into_iter()
        .any(|value| flag_like(value)),
        (TunnelCommandMethod::AwsSsm, kind) => {
            let target = match kind {
                AwsTargetKind::Instance => !documented_ssm_target(tunnel.aws_target.trim()),
                AwsTargetKind::Tag => {
                    let (key, value) = (tunnel.aws_tag_key.trim(), tunnel.aws_tag_value.trim());
                    key.is_empty()
                        || value.is_empty()
                        || tunnel.aws_tag_key.chars().count() > MAX_TAG_KEY
                        || tunnel.aws_tag_value.chars().count() > MAX_TAG_VALUE
                }
            };
            target || flag_like(&tunnel.aws_profile) || flag_like(&tunnel.aws_region)
        }
        (TunnelCommandMethod::Custom, _) => true,
    }
}

// EC2's limits, in characters.
const MAX_TAG_KEY: usize = 128;
const MAX_TAG_VALUE: usize = 256;

// The Session Manager target forms AWS documents: EC2 instance, hybrid node, ECS task and SageMaker HyperPod node.
fn documented_ssm_target(target: &str) -> bool {
    let hex = |id: &str, lengths: &[usize]| {
        lengths.contains(&id.len()) && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let named = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    };
    if let Some(id) = target.strip_prefix("mi-") {
        return hex(id, &[17]);
    }
    if let Some(id) = target.strip_prefix("i-") {
        return hex(id, &[8, 17]);
    }
    target
        .strip_prefix("ecs:")
        .or_else(|| target.strip_prefix("sagemaker-cluster:"))
        .is_some_and(named)
}

// A team's connection as the app shows it: the bundle read the way every platform reads it. None for a folder or a
// query, and for one whose tunnel names a destination `ssh`, kubectl or aws would misread.
pub fn item_connection(item: &TeamItem, names: DriverNames) -> Option<SavedConnection> {
    (item.item.kind == TeamLibraryKind::Connection)
        .then(|| Uuid::parse_str(&item.item.id).ok())
        .flatten()
        .map(|id| team_connection(id, &item.item.fields, names))
        .filter(|saved| !refused_destination(saved) && !refused_tunnel(saved, &item.item.fields))
}

// What `saved`, a Team Library or shared folder row, would use of this device when it connects. `file_based` is
// whether its engine opens the database as a file here, for an app whose engines this core does not hold; None asks
// `registry`.
pub fn local_uses(saved: &SavedConnection, file_based: Option<bool>, registry: &DriverRegistry) -> Vec<LocalUse> {
    let file_based = file_based.unwrap_or_else(|| {
        registry
            .get(&saved.driver_id)
            .is_some_and(|driver| driver.capabilities().is_file_based())
    });
    shared_row_local_uses(saved, file_based)
}

// The bundle the team gets, built the one way every platform builds it; the publish strips every secret key. Its
// secrets stay as the team has them until `secrets` names them.
pub fn published(saved: &SavedConnection, names: DriverNames, profiles: &[SshProfile]) -> TeamConnection {
    let profile = saved
        .details
        .ssh_profile_id
        .and_then(|linked| profiles.iter().find(|held| held.id == linked));
    TeamConnection {
        id: saved.id,
        settings: team_bundle(saved, profile, names),
        secrets: TeamSecrets::Keep,
    }
}

// The connection as the library holds it now, when it still goes where the copy the app published goes: a copy the app
// read before a save moved the connection keeps the team's secrets as they are, so no secret is sealed for a
// destination it was not saved for.
fn still_goes_where_published<'a>(
    held: &'a [SavedConnection],
    profiles: &[SshProfile],
    published: &TeamConnection,
    names: DriverNames,
) -> Option<&'a SavedConnection> {
    let current = held.iter().find(|saved| saved.id == published.id)?;
    let profile = current
        .details
        .ssh_profile_id
        .and_then(|linked| profiles.iter().find(|held| held.id == linked));
    let now = team_bundle(current, profile, names);
    // A password's destination names every member any team secret is sealed for.
    let where_to = |fields: &Value| destination(Kind::LibraryConnection, &SecretKind::Password, fields);
    (where_to(&now) == where_to(&published.settings)).then_some(current)
}

// The secrets a saved connection signs in with, where this device keeps them: a linked credential profile's password
// and a linked SSH profile's secrets in place of the connection's own, as the team copy carries the profile's values.
// None when this device reads no secrets at all, so the team's stay as they are.
async fn saved_secrets(
    secrets: Option<&Arc<dyn DeviceSecrets>>,
    saved: &SavedConnection,
    profiles: &[SshProfile],
) -> Result<TeamSecrets, SyncError> {
    let Some(secrets) = secrets else {
        return Ok(TeamSecrets::Keep);
    };
    let ssh_profile = saved
        .details
        .ssh_profile_id
        .filter(|linked| profiles.iter().any(|held| held.id == *linked));
    let mut found = Vec::new();
    for kind in PUBLISHED_SECRETS {
        let (parent, parent_id) = match (&kind, saved.details.credential_profile_id, ssh_profile) {
            (SecretKind::Password, Some(profile), _) => (Kind::CredentialProfile, profile),
            (SecretKind::SshPassword | SecretKind::SshKeyPassphrase | SecretKind::SshTotpSecret, _, Some(profile)) => {
                (Kind::SshProfile, profile)
            }
            _ => (Kind::Connection, saved.id),
        };
        if !secrets.kinds(parent).contains(&kind) {
            continue;
        }
        let reference = SecretRef {
            parent,
            parent_id,
            secret: kind.clone(),
        };
        let value = secrets.load(&reference).await.map_err(SyncError::from)?;
        if let Some(value) = value.filter(|value| !value.expose_secret().is_empty()) {
            found.push(TeamSecret { kind, value });
        }
    }
    Ok(TeamSecrets::Set(found))
}

// The secrets a publish reads here. A key passphrase stays: it opens a key file on this device, which a team copy does
// not name.
const PUBLISHED_SECRETS: [SecretKind; 3] = [SecretKind::Password, SecretKind::SshPassword, SecretKind::SshTotpSecret];

// The secret kinds a team edit may name, as 0056 lists them for a team connection; a driver's own fields have none yet.
const TEAM_SECRETS: [SecretKind; 5] = [
    SecretKind::Password,
    SecretKind::SslKeyPassphrase,
    SecretKind::SshPassword,
    SecretKind::SshKeyPassphrase,
    SecretKind::SshTotpSecret,
];

fn team_secret_kind(kind: &str) -> Result<SecretKind, SyncError> {
    SecretKind::parse(Kind::LibraryConnection, kind)
        .filter(|kind| TEAM_SECRETS.contains(kind))
        .ok_or_else(|| malformed("secret kind"))
}

// An edit's secrets by their 0056 names, each set or cleared. An empty value is no secret, so it clears as None does.
pub fn team_secret_edit(
    changes: impl IntoIterator<Item = (String, Option<secrecy::SecretString>)>,
) -> Result<TeamSecrets, SyncError> {
    let (mut set, mut cleared) = (Vec::new(), Vec::new());
    for (kind, value) in changes {
        let kind = team_secret_kind(&kind)?;
        match value.filter(|value| !value.expose_secret().is_empty()) {
            Some(value) => set.push(TeamSecret { kind, value }),
            None => cleared.push(kind),
        }
    }
    Ok(TeamSecrets::Edit { set, cleared })
}

// The connections as a publish reads them, each with the secrets it signs in with where it still goes where the copy
// goes.
async fn with_saved_secrets(
    read: Vec<TeamConnection>,
    secrets: Option<Arc<dyn DeviceSecrets>>,
    store: Option<tablepro_storage::ConnectionStore>,
    tasks: Tasks,
    names: DriverNames,
) -> Result<Vec<TeamConnection>, HostError> {
    let (Some(secrets), Some(store)) = (secrets, store) else {
        return Ok(read);
    };
    // Held from the library read through the secrets' reads, so a save lands wholly before or after them.
    let _held = secrets.hold().await;
    let list = tasks
        .spawn_blocking_task(move || store.list_blocking())
        .await
        .map_err(|failure| HostError::Task(failure.to_string()))?
        .map_err(|error| {
            SyncError::from(tablepro_sync::api::AdapterError::Store {
                store: "connections.json".to_owned(),
                detail: error.to_string(),
            })
        })?;
    let mut connections = Vec::new();
    for mut connection in read {
        if let Some(current) = still_goes_where_published(&list.connections, &list.ssh_profiles, &connection, names) {
            connection.secrets = saved_secrets(Some(&secrets), current, &list.ssh_profiles).await?;
        }
        connections.push(connection);
    }
    Ok(connections)
}

impl SyncHost {
    // Team scopes always use TablePro Sync, whatever the personal provider is (core ADR 0054, Providers), so every
    // Team Library call reaches the service engine, which runs teams-only on an iCloud or Off device.
    // On the engine of the owner the app means. An engine's owner never changes, and a sign-in-bound call checks that
    // the sign-in still holds after every await, so nothing lands on another account's library.
    pub fn on_team_library<T, F>(
        &self,
        expected_owner: TeamLibraryOwner,
        work: impl FnOnce(Arc<dyn TeamLibraryControl>) -> F + Send + 'static,
    ) -> Call<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, SyncError>> + Send + 'static,
    {
        let slot = Arc::clone(&self.service);
        Call::run(async move {
            let engine = slot.engine().await?;
            check_owner(&expected_owner, engine.sync.identity())?;
            work(Arc::clone(&engine.sync) as Arc<dyn TeamLibraryControl>).await
        })
    }

    // The SSH profiles the host's library holds, as it last read them, which a published tunnel follows.
    pub(crate) fn held_profiles(&self) -> Vec<SshProfile> {
        match self.connections.as_ref().map(|store| store.snapshot().state) {
            Some(ConnectionListState::Ready(list)) => list.ssh_profiles.to_vec(),
            _ => Vec::new(),
        }
    }

    // At once. The owner this host's TablePro Sync sign-in binds Team Library to, for the app to pass back to each
    // call; None without one.
    pub fn team_library_owner(&self) -> Option<TeamLibraryOwner> {
        let engine = self.service.now().ok()?;
        owner_of(engine.sync.identity())
    }

    // Names come from the profile in the background, so this never waits on the network; the events say when they
    // changed.
    pub fn team_library(
        &self,
        expected_owner: TeamLibraryOwner,
    ) -> Call<Vec<tablepro_sync::api::team_library::TeamLibraryTeam>> {
        let (account, tasks) = (self.account().cloned(), self.tasks.clone());
        self.on_team_library(expected_owner, move |control| async move {
            let teams = control.team_library().await?;
            if let Some(account) = account {
                drop(tasks.spawn_task(name_teams(control, account)));
            }
            Ok(teams)
        })
    }

    // The connections the publish plan names, as the library holds them, as a publish sends them: the core builds each
    // one's bundle and reads the secrets it signs in with. The app then publishes them through `on_team_library`.
    pub fn team_connections(&self, connections: &[SavedConnection]) -> Call<Vec<TeamConnection>, HostError> {
        let (names, profiles) = (self.driver_names(), self.held_profiles());
        let read: Vec<TeamConnection> = connections
            .iter()
            .map(|saved| published(saved, names, &profiles))
            .collect();
        let (secrets, store, tasks) = (self.secrets.clone(), self.connections.clone(), self.tasks.clone());
        Call::run(with_saved_secrets(read, secrets, store, tasks, names))
    }

    // An editor's edit of a team copy, which this device never saves: `saved.id` is the id the team stores. `secrets`
    // names only the secrets the person set or cleared; every other keeps the team's envelope, sealed again for a moved
    // copy when this device opens it for where the team's copy goes now, else left as it is.
    pub fn publish_team_connection_edit(
        &self,
        expected_owner: TeamLibraryOwner,
        team: TeamId,
        saved: &SavedConnection,
        secrets: TeamSecrets,
    ) -> Call<TeamPublish> {
        let mut connection = published(saved, self.driver_names(), &self.held_profiles());
        connection.secrets = secrets;
        self.on_team_library(expected_owner, move |control| async move {
            control.publish_team_connections(team, vec![connection]).await
        })
    }
}

// What the service engine needs to run Team Library for its sign-in: where the store lives and the account whose
// sign-in it stays bound to.
#[derive(Clone)]
pub struct TeamLibraryHost {
    pub paths: StoragePaths,
    pub account: HostAccount,
}

impl TeamLibraryHost {
    // The owner's store, which the engine's adapters read and write, and whose writes the engines that listen to the
    // host's stores hear (core ADR 0060).
    pub(crate) fn store(&self, origin: &Origin, account: AccountId, journal: &Arc<StoreJournal>) -> TeamLibraryStore {
        let store = TeamLibraryStore::new(
            &self.paths,
            TeamLibraryOwner {
                origin: origin.as_str().to_owned(),
                account_id: account.to_wire(),
            },
        );
        store.set_journal(Some(Arc::clone(journal) as Arc<dyn ChangeJournal>));
        store
    }

    // A delete a crash cut off finishes here; until it does, Team Library stays off and the engine runs on. A publish
    // commits only while the managed policy allows this sign-in's server, under the account's gate (core ADR 0055).
    pub(crate) async fn attach(
        &self,
        sync: &ServiceSync,
        store: TeamLibraryStore,
        session: Option<String>,
        origin: Origin,
    ) {
        let guard = SessionGuard {
            account: self.account.clone(),
            session,
        };
        let account = self.account.account.clone();
        let policy = TeamLibraryPolicy {
            gate: account.policy_gate(),
            allowed: Arc::new(move || account.policy().allows_server(origin.as_str())),
        };
        if let Err(error) = sync.attach_team_library(store, Arc::new(guard), policy).await {
            tracing::warn!(code = error.code(), "team library is off for this sign-in");
        }
    }
}

// The sign-in the engine started for, by its session id: a sign-out, another sign-in or a restore has another.
struct SessionGuard {
    account: HostAccount,
    session: Option<String>,
}

impl SignInGuard for SessionGuard {
    fn holds(&self) -> bool {
        self.session.is_some() && session_of(&self.account.account) == self.session
    }
}

async fn name_teams(control: Arc<dyn TeamLibraryControl>, account: Account) {
    name_teams_from(control, async move { account.profile().await }).await;
}

// The engine holds the state file, so the profile read, which waits on the network, holds it only weakly: a service
// that closes meanwhile lets its file go at once, and the names read for it are dropped.
async fn name_teams_from(
    control: Arc<dyn TeamLibraryControl>,
    profile: impl Future<Output = Result<tablepro_account::Profile, tablepro_account::AccountError>>,
) {
    let due = match control.teams_to_name().await {
        Ok(due) if !due.is_empty() => due,
        _ => return,
    };
    let held = Arc::downgrade(&control);
    drop(control);
    let profile = match profile.await {
        Ok(profile) => profile,
        Err(error) => {
            tracing::debug!(code = error.code(), "the profile gave no team names");
            return;
        }
    };
    let Some(control) = held.upgrade() else {
        return;
    };
    let names = profile
        .teams
        .into_iter()
        .filter_map(|membership| match ScopeName::parse(&membership.team.id) {
            Ok(ScopeName::Team(team)) if due.contains(&team) => Some((team, membership.team.name)),
            _ => None,
        })
        .collect();
    if let Err(error) = control.name_teams(names).await {
        tracing::debug!(code = error.code(), "the team names were not kept");
    }
}

// On the runtime. Every owner's Team Library data on this device but `keep`'s, as a sign-in by someone else after an
// involuntary sign-out needs. Each owner's store file goes now, verified; the team scopes of its state file go before
// that owner's next sync service reads them, and until then Team Library stays off for it. A query of the person's own
// that a move took out of My Queries comes back there first, since its other copy may be gone (0157); a team's never does.
pub async fn delete_other_team_library_data(
    tasks: &Tasks,
    paths: StoragePaths,
    saved: Option<SavedQueryDatabase>,
    keep: Option<TeamLibraryOwner>,
) -> Result<(), HostError> {
    let (folder, kept) = (paths.clone(), keep.clone());
    let departed = tasks
        .spawn_blocking_task(move || tablepro_storage::departed_of_other_owners_blocking(&folder, kept.as_ref()))
        .await
        .map_err(|failure| HostError::Task(failure.to_string()))?
        .unwrap_or_default();
    match saved {
        Some(saved) => {
            if let Err(error) = keep_departed_queries(&saved, &departed).await {
                tracing::warn!(
                    code = error.code(),
                    "a query a move deleted could not be kept in My Queries"
                );
            }
        }
        None if departed.iter().any(|record| record.from.is_none()) => {
            tracing::warn!("My Queries are not open, so a query a move deleted is not kept there");
        }
        None => {}
    }
    tasks
        .spawn_blocking_task(move || tablepro_storage::delete_other_team_library_owners_blocking(&paths, keep.as_ref()))
        .await
        .map_err(|failure| HostError::Task(failure.to_string()))?
        .map_err(|error| {
            SyncError::from(TeamLibraryError::DeleteFailed {
                detail: error.to_string(),
            })
            .into()
        })
}

#[cfg(test)]
#[path = "team_library_tests.rs"]
mod tests;
