// Team Library on the service engine (0051, Teams; 0054, The offline queue is on disk): the account's teams and
// items as this device holds them, the publish plan, the edits still to go up and their discard, the verified delete
// and the import of what 0.88 left unsent. The store keeps what only this device knows of each team, so every platform
// shares it. A sign-in that ended sends and shows nothing more, checked after every await.

mod again;
mod arrivals;
mod convert;
mod delete;
mod departed;
mod encryption;
mod envelope_life;
mod history;
mod import;
mod ledger;
mod left;
mod live;
mod moves;
mod pass;
mod placed;
mod plan;
mod publish;
mod secrets;
mod send;
mod settling;
mod shown;
mod tunnels;
mod turn_on;
mod unsent;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use async_trait::async_trait;
use tablepro_keys::encoding::{AccountId, Origin, TeamId};
use tablepro_records::Kind;
use tablepro_storage::{
    StorageError, TeamLibraryDeparted, TeamLibraryItem, TeamLibraryKind, TeamLibraryLocal, TeamLibraryStore,
    TeamLibraryWriter,
};
use uuid::Uuid;

pub(in crate::service) use crate::api::team_library::UnsentState;

use super::{ServiceSync, Session, begin};
use crate::adapters::blocking;
use crate::api::adapter::RecordAdapter;
use crate::api::error::{AdapterError, StateError, SyncError};
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::scopes::{Role, ScopePolicies, ScopesBody};
use crate::api::state::{BaseRow, Row, RowRange, ScopeRow, StateIdentity, Table, TeamScopeRow};
use crate::api::team_encryption::{
    TeamAccess, TeamConversion, TeamEncryption, TeamEncryptionReadiness, TeamItemDecision, TeamNamedItem,
    TeamRestartPreview,
};
use crate::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveStatus, QueryMoved, SignInGuard, TeamConnection, TeamEdit,
    TeamFolder, TeamItem, TeamItemRef, TeamLibraryControl, TeamLibraryError, TeamLibraryImport, TeamLibraryPolicy,
    TeamLibraryTeam, TeamPublish, TeamQuery, TeamScopeStatus, TeamSecret, UnsentTeamEdit,
};
use crate::engine::Fence;

pub use delete::keep_team_pins;
pub use departed::keep_departed_queries;
pub use live::{SavedVaultQuery, VaultEditing};
pub(in crate::service) use plan::with_unknown_members;

pub(crate) const LIBRARY_KINDS: [TeamLibraryKind; 3] = [
    TeamLibraryKind::Connection,
    TeamLibraryKind::Folder,
    TeamLibraryKind::Query,
];

// The ids one team's records of a kind share in other case, as the publish plan finds them (0052, Team scope).
pub(in crate::service) fn colliding_ids<'a>(
    ids: impl IntoIterator<Item = (TeamLibraryKind, &'a str)>,
) -> std::collections::HashSet<(TeamLibraryKind, String)> {
    plan::collisions(ids)
}

// A content edit here against a teammate's deletion, which Keep Mine or Keep Theirs decides whole.
pub(in crate::service) fn against_deletion(row: &crate::api::state::ConflictRow) -> bool {
    row.mine.is_some() && row.theirs.is_none()
}

// The same question, also once a teammate brought the item back: it still stands against no agreed copy.
fn over_removal(row: &crate::api::state::ConflictRow) -> bool {
    row.mine.is_some() && (row.theirs.is_none() || crate::adapters::conflict::lacks_base(row))
}

pub(crate) fn library_kind(kind: Kind) -> Option<TeamLibraryKind> {
    match kind {
        Kind::LibraryConnection => Some(TeamLibraryKind::Connection),
        Kind::LibraryFolder => Some(TeamLibraryKind::Folder),
        Kind::LibraryQuery => Some(TeamLibraryKind::Query),
        _ => None,
    }
}

struct Attached {
    store: TeamLibraryStore,
    sign_in: Arc<dyn SignInGuard>,
    policy: TeamLibraryPolicy,
}

// Team Library's part of the service: the store and sign-in it was given, whether a delete left it off, and the code
// each team's last pass met.
#[derive(Default)]
pub(crate) struct TeamLibrarySlot {
    attached: OnceLock<Attached>,
    off: AtomicBool,
    // A delete began here and its file has yet to be seen gone, whether or not its mark landed.
    file_owed: AtomicBool,
    problems: Mutex<HashMap<ScopeName, String>>,
    // Each team this account's owner converts, for as long as the app runs.
    conversions: convert::Conversions,
    // When this run last took the profile's names, so a renamed team shows within one poll of it.
    named_at_ms: Mutex<Option<i64>>,
    // The connections of each publish under way, from before its first pass.
    publishing: Mutex<Vec<(ScopeName, String)>>,
    // How many iCloud passes had begun when each deletion of a move was first seen to be taken.
    taken_at: Mutex<Vec<(TeamLibraryDeparted, u64)>>,
    // The restores no answer took yet.
    restoring: Mutex<HashSet<RecordKey>>,
}

// As often as the Swift app read the profile.
const NAMES_FRESH_MS: i64 = 15 * 60 * 1_000;

fn storage(error: StorageError) -> SyncError {
    match error {
        StorageError::DeletePending { .. } => TeamLibraryError::DeletePending.into(),
        error => AdapterError::Store {
            store: "team_library.json".to_owned(),
            detail: error.to_string(),
        }
        .into(),
    }
}

// Whether the owner the store was made for is the one this state file is bound to.
fn same_owner(identity: &StateIdentity, store: &TeamLibraryStore) -> bool {
    let StateIdentity::Service { origin, account, .. } = identity else {
        return false;
    };
    let owner = store.owner();
    Origin::of_url(&owner.origin).is_ok_and(|held| held == *origin)
        && Uuid::parse_str(&owner.account_id).is_ok_and(|id| id == account.0)
}

impl ServiceSync {
    // Once, over the store the Team Library adapters read, for the owner this state file is bound to. A delete a crash
    // cut off finishes first; if it cannot, Team Library stays off and this answers why.
    pub async fn attach_team_library(
        &self,
        store: TeamLibraryStore,
        sign_in: Arc<dyn SignInGuard>,
        policy: TeamLibraryPolicy,
    ) -> Result<(), SyncError> {
        if !same_owner(self.state.identity(), &store) {
            return Err(StateError::WrongIdentity.into());
        }
        let pending = {
            let (store, database) = (store.clone(), crate::state::state_name(self.state.identity()).0);
            blocking(move || store.deleting_blocking(&database) || store.delete_pending_blocking()).await?
        };
        if self
            .team_library
            .attached
            .set(Attached { store, sign_in, policy })
            .is_err()
        {
            return Err(SyncError::NotAllowed {
                what: "attach a second team library",
            });
        }
        if pending {
            self.team_library.off.store(true, Ordering::SeqCst);
            let _session = self.session.lock().await;
            self.finish_delete().await?;
        }
        Ok(())
    }

    fn attached(&self) -> Result<&Attached, SyncError> {
        self.team_library.attached.get().ok_or(SyncError::Unimplemented {
            what: "sync.team_library",
        })
    }

    // Attached, and no delete waits.
    fn readable(&self) -> Result<&Attached, SyncError> {
        let attached = self.attached()?;
        if self.team_library_off() {
            return Err(TeamLibraryError::DeletePending.into());
        }
        Ok(attached)
    }

    fn signed_in(&self) -> Result<&Attached, SyncError> {
        let attached = self.readable()?;
        if !attached.sign_in.holds() {
            return Err(TeamLibraryError::SignedInChanged.into());
        }
        Ok(attached)
    }

    // Held by a commit that writes what goes up, from its check until it lands. The sign-in is checked again once the
    // read is held, since a sign-out does not wait on the gate.
    async fn policy_read(&self) -> Result<Arc<tablepro_account::PolicyRead>, SyncError> {
        let policy = &self.attached()?.policy;
        let read = policy.gate.read().await;
        if !(policy.allowed)() {
            return Err(SyncError::NotAllowed {
                what: "send Team Library edits to a server the managed policy does not allow",
            });
        }
        self.signed_in()?;
        Ok(Arc::new(read))
    }

    // Just before each write of what goes up lands: a stop, a delete or the end of the sign-in keeps it out.
    fn team_commit_check(&self) -> Result<(), SyncError> {
        self.check_stop()?;
        self.signed_in().map(|_| ())
    }

    // Keep Mine on a team library conflict writes what goes up, so it commits as a publish does: under the policy read
    // this answers, with `TeamCommitFence` before each write.
    pub(in crate::service) async fn team_keep_mine(&self) -> Result<Arc<tablepro_account::PolicyRead>, SyncError> {
        self.signed_in()?;
        self.policy_read().await
    }

    // An empty team's pull ends caught up with no cursor, which is pulled all the same.
    async fn team_pulled(&self, scope: ScopeName) -> Result<bool, SyncError> {
        Ok(self
            .scope_row(scope)
            .await?
            .is_some_and(|row| row.epoch.is_some() && row.caught_up && !row.refill))
    }

    // A delete that did not finish, this database's own or one that still owes the owner's file, keeps every team scope
    // out of the pass, so nothing of the owner is read or sent.
    pub(super) fn team_library_off(&self) -> bool {
        self.team_library.off.load(Ordering::SeqCst)
            || self.team_library.attached.get().is_some_and(|attached| {
                attached.store.delete_pending_blocking() || attached.store.deleting_blocking(&self.database())
            })
    }

    pub(super) fn has_team_library(&self) -> bool {
        self.team_library.attached.get().is_some()
    }

    // True with no Team Library attached, as the engine's own tests run.
    pub(super) fn team_sign_in_holds(&self) -> bool {
        self.team_library
            .attached
            .get()
            .is_none_or(|attached| attached.sign_in.holds())
    }

    // Why a team batch built earlier in the pass may not go out now: the sign-in ended or a delete began meanwhile.
    pub(super) fn team_send_refused(&self) -> Option<SyncError> {
        if !self.team_sign_in_holds() {
            Some(TeamLibraryError::SignedInChanged.into())
        } else if self.team_library_off() {
            Some(TeamLibraryError::DeletePending.into())
        } else {
            None
        }
    }

    fn set_problems(&self, problems: HashMap<ScopeName, String>) {
        *self
            .team_library
            .problems
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = problems;
    }

    fn problem(&self, scope: ScopeName) -> Option<String> {
        self.team_library
            .problems
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&scope)
            .cloned()
    }

    fn library_adapters(&self, scope: ScopeName) -> Vec<(TeamLibraryKind, Arc<dyn RecordAdapter>)> {
        self.adapters
            .in_scope(scope)
            .into_iter()
            .filter_map(|adapter| library_kind(adapter.kind()).map(|kind| (kind, adapter)))
            .collect()
    }

    async fn store_read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&TeamLibraryStore) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, SyncError> {
        let store = self.attached()?.store.clone();
        blocking(move || work(&store)).await?.map_err(storage)
    }

    // Under the store's `in_flight`, so a close waits for a write whose caller it dropped.
    async fn store_write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&TeamLibraryStore) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, SyncError> {
        let store = self.attached()?.store.clone();
        let in_flight = store.in_flight().await;
        blocking(move || {
            let done = work(&store);
            drop(in_flight);
            done
        })
        .await?
        .map_err(storage)
    }

    // Returns once no Team Library store write a dropped pass or call left running is still running.
    pub(in crate::service) async fn team_library_settled(&self) {
        if let Some(attached) = self.team_library.attached.get() {
            attached.store.settled().await;
        }
    }

    async fn team_items(&self, scope: ScopeName) -> Result<Vec<TeamLibraryItem>, SyncError> {
        let team = scope.wire();
        let held = self.store_read(move |store| store.team_blocking(&team)).await?;
        Ok(held.map(|team| team.items).unwrap_or_default())
    }

    // Whether the plan takes no change: what the server said in this process, or what it said last before an offline start.
    async fn pull_only(&self, scope: ScopeName, body: Option<&ScopesBody>) -> Result<bool, SyncError> {
        match body {
            Some(body) => Ok(body.scopes.iter().any(|info| info.scope == scope && !info.writable)),
            None => Ok(self.team_local(scope).await?.pull_only),
        }
    }

    async fn team_local(&self, scope: ScopeName) -> Result<TeamLibraryLocal, SyncError> {
        let team = scope.wire();
        self.store_read(move |store| store.local_blocking(&team)).await
    }

    async fn update_local<T: Send + 'static>(
        &self,
        scope: ScopeName,
        change: impl FnOnce(&mut TeamLibraryLocal) -> T + Send + 'static,
    ) -> Result<T, SyncError> {
        let team = scope.wire();
        self.store_write(move |store| store.update_local_blocking(&team, change))
            .await
    }

    // As `store_write` for a write checked under `read`, which it keeps until the write lands (0055).
    async fn store_write_holding<T: Send + 'static>(
        &self,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
        work: impl FnOnce(&TeamLibraryStore) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, SyncError> {
        let held = read.cloned();
        self.store_write(move |store| {
            let written = work(store);
            drop(held);
            written
        })
        .await
    }

    async fn update_local_holding<T: Send + 'static>(
        &self,
        scope: ScopeName,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
        change: impl FnOnce(&mut TeamLibraryLocal) -> T + Send + 'static,
    ) -> Result<T, SyncError> {
        let team = scope.wire();
        self.store_write_holding(read, move |store| store.update_local_blocking(&team, change))
            .await
    }

    async fn team_bases(&self, scope: ScopeName) -> Result<Vec<(TeamLibraryKind, BaseRow)>, SyncError> {
        let mut bases = Vec::new();
        for kind in LIBRARY_KINDS {
            for base in self.bases_in(scope, plan::kind_of(kind)).await? {
                bases.push((kind, base));
            }
        }
        Ok(bases)
    }

    // Every team this device knows of: in the last scopes body, in the state file, or in the store.
    async fn known_teams(&self, session: &Session) -> Result<Vec<ScopeName>, SyncError> {
        let mut teams: BTreeSet<TeamId> = BTreeSet::new();
        if let Some(body) = &session.body {
            teams.extend(body.scopes.iter().filter_map(|info| team_of(info.scope)));
        }
        for row in begin(&self.state).await?.scan(&RowRange::Table(Table::Scopes)).await? {
            if let Row::Scope(row) = row {
                teams.extend(team_of(row.scope));
            }
        }
        let stored = self
            .store_read(|store| {
                let mut ids: Vec<String> = store.teams_blocking()?.into_iter().map(|team| team.team_id).collect();
                ids.extend(store.locals_blocking()?.into_iter().map(|local| local.team_id));
                Ok(ids)
            })
            .await?;
        teams.extend(
            stored
                .iter()
                .filter_map(|id| ScopeName::parse(id).ok().and_then(team_of)),
        );
        Ok(teams.into_iter().map(ScopeName::Team).collect())
    }
}

pub(super) struct TeamCommitFence<'a>(pub(super) &'a ServiceSync);

impl Fence for TeamCommitFence<'_> {
    fn check(&self) -> Result<(), SyncError> {
        self.0.team_commit_check()
    }
}

fn team_of(scope: ScopeName) -> Option<TeamId> {
    match scope {
        ScopeName::Team(team) => Some(team),
        ScopeName::Personal | ScopeName::History => None,
    }
}

// Two records whose ids collide are both left out (0052, Team scope).
fn with_writers(
    items: Vec<TeamLibraryItem>,
    bases: &[(TeamLibraryKind, BaseRow)],
    writers: &[TeamLibraryWriter],
) -> Vec<TeamItem> {
    let collided = plan::collisions(
        items
            .iter()
            .map(|item| (item.kind, item.id.as_str()))
            .chain(plan::live_ids(bases)),
    );
    items
        .into_iter()
        .filter(|item| !plan::tangled(&collided, item.kind, &item.id, Some(&item.fields)))
        .map(|item| {
            let writer = writers
                .iter()
                .find(|writer| writer.kind == item.kind && writer.id == item.id);
            TeamItem {
                updated_by: writer.and_then(|writer| writer.name.clone()),
                updated_at_ms: writer.map(|writer| writer.at_ms),
                item,
            }
        })
        .collect()
}

fn rotation_due(body: &ScopesBody, scope: ScopeName) -> bool {
    body.scopes.iter().any(|info| info.scope == scope && info.rotation_due)
}

// Whether the team listed this account when the server last answered, by the row that stays for its unsent edits.
fn listed(row: &ScopeRow) -> bool {
    row.epoch.is_none() || row.role.is_some()
}

// Owners, admins and editors write the library (0051, Roles in a team scope).
pub(in crate::service) fn writes(role: Option<Role>) -> bool {
    role.is_some_and(|role| role != Role::Member)
}

#[async_trait]
impl TeamLibraryControl for ServiceSync {
    async fn team_library(&self) -> Result<Vec<TeamLibraryTeam>, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let body = session.body.clone();
        drop(session);
        let mut teams = Vec::new();
        let mut vaults: HashMap<ScopeName, TeamScopeRow> = self
            .team_scopes()
            .await?
            .into_iter()
            .map(|row| (row.scope, row))
            .collect();
        let scopes: Vec<(ScopeName, Option<Role>, ScopePolicies)> = match &body {
            Some(body) => body
                .scopes
                .iter()
                .filter(|info| matches!(info.scope, ScopeName::Team(_)))
                .map(|info| (info.scope, info.role, info.policies))
                .collect(),
            None => self.team_rows().await?,
        };
        for (scope, role, policies) in scopes {
            let Some(team) = team_of(scope) else { continue };
            // The store keeps the items, which show again once this account opens them.
            let hidden = self.team_hidden(scope).await?;
            let items = if hidden {
                Vec::new()
            } else {
                self.team_items(scope).await?
            };
            let bases = self.team_bases(scope).await?;
            let local = self.team_local(scope).await?;
            let encryption = self.team_encryption(body.as_ref(), scope).await?;
            let access = match &body {
                Some(body) => Some(self.team_access(encryption, team, rotation_due(body, scope)).await?),
                // What this device holds says why an encrypted team shows nothing. That it opens the team says nothing of a
                // key change the server would tell of.
                None if encryption.is_some() => {
                    Some(self.team_access(encryption, team, false).await?).filter(|access| *access != TeamAccess::Ready)
                }
                None => None,
            };
            let waiting_items = match encryption {
                Some(TeamEncryption::Sealing) if !hidden => self.waiting_items(scope, &items).await?,
                Some(TeamEncryption::Sealed) if !hidden => self.items_in_the_clear(scope, &bases).await?,
                _ => 0,
            };
            let vault = vaults.remove(&scope);
            teams.push(TeamLibraryTeam {
                team,
                vault_of: vault.as_ref().filter(|row| row.is_vault()).and_then(|row| row.team),
                vault_name: vault.and_then(|row| row.name),
                role,
                writable: writes(role),
                syncs_passwords: policies.password_sync != Some(false),
                encryption,
                access,
                unreadable_items: self.unreadable_items(team, role).await?,
                waiting_items,
                items: with_writers(items, &bases, &local.writers),
                name: local.name,
            });
        }
        self.signed_in()?;
        Ok(teams)
    }

    async fn teams_to_name(&self) -> Result<Vec<TeamId>, SyncError> {
        let teams = self.team_library().await?;
        let now = self.clock.now_ms();
        let named_at = *self
            .team_library
            .named_at_ms
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let stale = named_at.is_none_or(|at| now.saturating_sub(at) >= NAMES_FRESH_MS);
        Ok(teams
            .into_iter()
            .filter(|team| stale || team.name.is_none())
            .map(|team| team.team)
            .collect())
    }

    // Only under the sign-in that listed the teams, so a profile read after a switch names nothing here.
    async fn name_teams(&self, names: Vec<(TeamId, String)>) -> Result<(), SyncError> {
        self.signed_in()?;
        *self
            .team_library
            .named_at_ms
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(self.clock.now_ms());
        let mut changed = false;
        for (team, name) in names {
            let scope = ScopeName::Team(team);
            let name = (!name.trim().is_empty()).then_some(name);
            self.signed_in()?;
            changed |= self
                .update_local(scope, move |local| {
                    let changed = local.name != name;
                    local.name = name;
                    changed
                })
                .await?;
        }
        if let (true, Some(events)) = (changed, &self.events) {
            events.status_changed();
        }
        Ok(())
    }

    async fn publish_team_connections(
        &self,
        team: TeamId,
        connections: Vec<TeamConnection>,
    ) -> Result<TeamPublish, SyncError> {
        self.publish(
            team,
            |view| Ok(plan::connections(view, &connections).into()),
            &connections,
        )
        .await
    }

    async fn publish_team_saved_queries(
        &self,
        team: TeamId,
        folders: Vec<TeamFolder>,
        queries: Vec<TeamQuery>,
    ) -> Result<TeamPublish, SyncError> {
        let plan = move |view: &plan::TeamView<'_>| {
            Ok(plan::Plan {
                writes: plan::saved_queries(view, &folders, &queries),
                left_out: plan::left_to_moves(view, &folders, &queries),
                ..plan::Plan::default()
            })
        };
        self.publish(team, plan, &[]).await
    }

    async fn remove_team_items(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<TeamPublish, SyncError> {
        self.publish(team, move |view| Ok(plan::removals(view, &items).into()), &[])
            .await
    }

    async fn save_team_queries(
        &self,
        team: TeamId,
        folders: Vec<TeamEdit<TeamFolder>>,
        queries: Vec<TeamEdit<TeamQuery>>,
    ) -> Result<TeamPublish, SyncError> {
        self.publish(team, move |view| Ok(plan::edits(view, &folders, &queries)?.into()), &[])
            .await
    }

    async fn team_library_item(&self, team: TeamId, item: TeamItemRef) -> Result<Option<TeamItem>, SyncError> {
        self.item(team, &item).await
    }

    async fn move_queries(&self, request: QueryMove) -> Result<QueryMoved, SyncError> {
        self.move_items(request).await
    }

    async fn query_moves(&self) -> Result<Vec<QueryMoveStatus>, SyncError> {
        self.moves().await
    }

    async fn answer_query_move(&self, answer: QueryMoveAnswer) -> Result<bool, SyncError> {
        self.answer_move(answer).await
    }

    async fn dismiss_query_move(
        &self,
        item: TeamItemRef,
        from: LibraryPlace,
        to: LibraryPlace,
    ) -> Result<(), SyncError> {
        self.dismiss_move(&item, from, to).await
    }

    async fn copy_team_items(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<Vec<TeamItemRef>, SyncError> {
        self.copy_items(team, items).await
    }

    async fn unsent_team_edits(&self) -> Result<Vec<UnsentTeamEdit>, SyncError> {
        self.readable()?;
        let session = self.session.lock().await;
        self.team_unsent(&session).await
    }

    async fn discard_team_edits(&self, team: Option<TeamId>) -> Result<(), SyncError> {
        self.readable()?;
        let session = self.session.lock().await;
        self.discard(&session, team.map(ScopeName::Team)).await
    }

    async fn delete_team_library_data(&self) -> Result<(), SyncError> {
        self.attached()?;
        let _session = self.session.lock().await;
        self.delete_all().await
    }

    async fn team_scope_status(&self) -> Result<Vec<TeamScopeStatus>, SyncError> {
        self.readable()?;
        let session = self.session.lock().await;
        let body = session.body.clone();
        drop(session);
        let scopes: Vec<(ScopeName, Option<Role>)> = match &body {
            Some(body) => body
                .scopes
                .iter()
                .filter(|info| matches!(info.scope, ScopeName::Team(_)))
                .map(|info| (info.scope, info.role))
                .collect(),
            None => self
                .team_rows()
                .await?
                .into_iter()
                .map(|(scope, role, _)| (scope, role))
                .collect(),
        };
        let mut status = Vec::new();
        for (scope, role) in scopes {
            let Some(team) = team_of(scope) else { continue };
            let mut met = self.problem(scope);
            if let (Some(code), Some(body)) = (&met, &body) {
                let encryption = self.team_encryption(Some(body), scope).await?;
                let access = self.team_access(encryption, team, rotation_due(body, scope)).await?;
                if encryption::outdated(code, access) {
                    met = None;
                }
            }
            let problem = if self.team_hidden(scope).await? {
                Some(self.hidden_problem(team, met).await?)
            } else {
                met
            };
            status.push(TeamScopeStatus {
                team,
                last_synced_ms: self.team_local(scope).await?.synced_at_ms,
                pull_only: self.pull_only(scope, body.as_ref()).await?,
                write_forbidden: role.is_some() && !writes(role),
                problem,
            });
        }
        Ok(status)
    }

    // Under the session lock, so a pass applying earlier imports or a delete never runs beside it.
    async fn import_team_library(&self, teams: Vec<TeamLibraryImport>) -> Result<(), SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        self.keep_imports(teams).await?;
        drop(session);
        self.journal.pass_soon(crate::api::control::PassReason::Person);
        Ok(())
    }

    async fn team_connection_secrets(&self, team: TeamId, connection: String) -> Result<Vec<TeamSecret>, SyncError> {
        self.signed_in()?;
        if self.team_hidden(ScopeName::Team(team)).await? {
            return Ok(Vec::new());
        }
        let secrets = self.connection_secrets(ScopeName::Team(team), &connection).await?;
        self.signed_in()?;
        Ok(secrets)
    }

    async fn team_encryption_readiness(&self, team: TeamId) -> Result<TeamEncryptionReadiness, SyncError> {
        self.encryption_readiness(team).await
    }

    async fn turn_on_team_encryption(
        &self,
        team: TeamId,
        acknowledged: Vec<AccountId>,
    ) -> Result<TeamConversion, SyncError> {
        self.turn_on(team, acknowledged).await
    }

    async fn resume_team_conversion(&self, team: TeamId) -> Result<TeamConversion, SyncError> {
        self.resume_conversion(team).await
    }

    async fn pause_team_conversion(&self, team: TeamId) -> Result<(), SyncError> {
        self.pause_conversion(team)
    }

    async fn team_conversion(&self, team: TeamId) -> Result<Option<TeamConversion>, SyncError> {
        self.conversion(team)
    }

    async fn decide_team_items(
        &self,
        team: TeamId,
        decisions: Vec<TeamItemDecision>,
    ) -> Result<TeamConversion, SyncError> {
        self.decide(team, decisions)
    }

    async fn team_items_to_send_again(&self, team: TeamId) -> Result<Vec<TeamNamedItem>, SyncError> {
        self.items_to_send_again(team).await
    }

    async fn send_team_items_again(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<TeamPublish, SyncError> {
        self.send_items_again(team, items).await
    }

    async fn team_restart_preview(&self, team: TeamId) -> Result<TeamRestartPreview, SyncError> {
        self.restart_preview(team).await
    }

    async fn remove_unreadable_team_items(&self, team: TeamId) -> Result<u32, SyncError> {
        self.remove_unreadable(team).await
    }
}

impl ServiceSync {
    // The team scopes the state file holds, as an offline launch shows them before the first scopes body.
    async fn team_rows(&self) -> Result<Vec<(ScopeName, Option<Role>, ScopePolicies)>, SyncError> {
        let rows = begin(&self.state).await?.scan(&RowRange::Table(Table::Scopes)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Scope(row) if matches!(row.scope, ScopeName::Team(_)) && listed(&row) => {
                    Some((row.scope, row.role, row.policies))
                }
                _ => None,
            })
            .collect())
    }
}
