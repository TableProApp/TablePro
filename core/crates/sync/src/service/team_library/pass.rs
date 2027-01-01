// What a pass and a conflict's answer leave for Team Library: each team's last pull and the code it met, the edits
// 0.88 left once their team is pulled, a team this sign-in no longer reaches, and what Keep Mine or Keep Theirs says of
// this device's copy.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{
    TeamLibraryCopy, TeamLibraryItem, TeamLibraryKind, TeamLibraryQuestion, TeamLibrarySave, TeamLibraryStore,
};
use uuid::Uuid;

use super::super::{PassReport, ServiceSync, Session, begin};
use super::plan::{Contested, published_by};
use super::secrets::{connection_of, drop_kept};
use super::{against_deletion, library_kind, over_removal, team_of, writes};
use crate::adapters::conflict::{contested, settled};
use crate::api::control::{ConflictChoice, conflict_digest};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::scopes::ScopesBody;
use crate::api::state::{ConflictRow, Row, RowKey, RowRange, Table};
use crate::api::team_library::TeamItemRef;

impl ServiceSync {
    // A delete left unfinished is finished before anything reads the team scopes; until it is, they stay out. One that
    // another database left owing the owner's file is finished here for this database too: the file goes once, and
    // this database's rows of the owner with it.
    pub(in crate::service) async fn before_team_pass(&self) {
        if self.team_library.attached.get().is_none() || !self.team_library_off() {
            return;
        }
        if let Err(error) = self.finish_delete().await {
            tracing::warn!(code = error.code(), "the team library delete waits for the next pass");
        }
    }

    // Never fails the pass: what it could not record waits for the next one.
    pub(in crate::service) async fn after_team_pass(&self, session: &Session, outcome: &Result<PassReport, SyncError>) {
        if self.team_library.attached.get().is_none() || self.team_library_off() {
            return;
        }
        if let Err(error) = self.record_team_pass(session, outcome).await {
            tracing::warn!(code = error.code(), "team library state after the pass");
        }
    }

    async fn record_team_pass(
        &self,
        session: &Session,
        outcome: &Result<PassReport, SyncError>,
    ) -> Result<(), SyncError> {
        let Some(body) = &session.body else {
            return Ok(());
        };
        let teams: Vec<ScopeName> = body
            .scopes
            .iter()
            .filter(|info| team_of(info.scope).is_some())
            .map(|info| info.scope)
            .collect();
        // Also from a pass that failed after the server said it.
        if let Err(error) = self.keep_pull_only(body).await {
            tracing::warn!(
                code = error.code(),
                "whether the teams take changes waits for the next pass"
            );
        }
        let report = match outcome {
            Ok(report) => report,
            Err(error) => {
                let code = error.code().to_owned();
                self.set_problems(teams.iter().map(|scope| (*scope, code.clone())).collect());
                return Ok(());
            }
        };
        let skipped: HashMap<ScopeName, String> = report
            .skipped
            .iter()
            .filter(|(scope, _)| team_of(*scope).is_some())
            .map(|(scope, code)| (*scope, (*code).to_owned()))
            .collect();
        let now = self.clock.now_ms();
        for scope in teams.iter().filter(|scope| !skipped.contains_key(scope)) {
            self.update_local(*scope, move |local| local.synced_at_ms = Some(now))
                .await?;
            self.drop_uncontested(*scope).await?;
            // An envelope a policy deleted stays here (0051), and nothing more is sent of it once its connection goes.
            self.drop_removed_envelopes(*scope).await?;
            self.apply_imports(session, *scope).await?;
            if let Some(info) = session.info(*scope) {
                self.settle_left_passwords(*scope, writes(info.role)).await?;
            }
            self.settle_ownership(*scope).await?;
        }
        let pulled: Vec<ScopeName> = teams
            .iter()
            .filter(|scope| !skipped.contains_key(scope))
            .copied()
            .collect();
        // Before a team the account lost goes: an item it never took is back in its source first.
        if let Err(error) = self.settle_moves(session, &pulled).await {
            tracing::warn!(code = error.code(), "a move waits for the next pass");
        }
        let mut problems = report.team_problems.clone();
        problems.extend(skipped);
        self.set_problems(problems);
        self.drop_unreached(session, &teams).await
    }

    // For a start offline, which has no scopes body to say it.
    async fn keep_pull_only(&self, body: &ScopesBody) -> Result<(), SyncError> {
        for info in body.scopes.iter().filter(|info| team_of(info.scope).is_some()) {
            let pull_only = !info.writable;
            if self.team_local(info.scope).await?.pull_only != pull_only {
                self.update_local(info.scope, move |local| local.pull_only = pull_only)
                    .await?;
            }
        }
        Ok(())
    }

    // A team the account lost its seat in goes, but for what this person made and it never took (0167). A move into or
    // out of it ends first. The scope row goes with the items, so a rejoin starts from a snapshot.
    async fn drop_unreached(&self, session: &Session, reached: &[ScopeName]) -> Result<(), SyncError> {
        let moves = self.live_rows().await?;
        for scope in self.known_teams(session).await? {
            let team = scope.wire();
            let moving = moves
                .iter()
                .any(|row| [&row.from, &row.to].into_iter().flatten().any(|place| *place == team));
            if reached.contains(&scope) || moving {
                continue;
            }
            let read = team.clone();
            let seen = self.store_read(move |store| store.team_blocking(&read)).await?;
            let left = self.leavings(scope).await?;
            let gone = seen.is_none() && self.scope_row(scope).await?.is_none();
            if gone && !(left.edits.is_empty() && left.passwords.is_empty()) {
                continue;
            }
            self.check_stop()?;
            if self
                .store_write(move |store| store.leave_team_blocking(&team, seen.as_ref(), left))
                .await?
            {
                self.drop_rows(scope).await?;
            }
        }
        Ok(())
    }

    async fn drop_rows(&self, scope: ScopeName) -> Result<(), SyncError> {
        self.check_stop()?;
        self.forget_scope(scope).await?;
        self.check_stop()?;
        self.drop_library_rows(&[scope]).await?;
        self.update_local(scope, |local| local.leaving = false).await
    }

    // Why a team the account lost is still here.
    pub(in crate::service) async fn lost_team_left(&self) -> Option<&'static str> {
        let code = self.finish_leaving().await.err()?.code();
        tracing::warn!(code, "a lost team is still here, so the teams wait for the next pass");
        Some(code)
    }

    // Before anything reads the team scopes: rows whose items are gone read as deletions never sent.
    pub(super) async fn finish_leaving(&self) -> Result<(), SyncError> {
        if self.team_library.attached.get().is_none() || self.team_library_off() {
            return Ok(());
        }
        let locals = self.store_read(TeamLibraryStore::locals_blocking).await?;
        for local in locals.iter().filter(|local| local.leaving) {
            if let Ok(scope) = ScopeName::parse(&local.team_id) {
                self.drop_rows(scope).await?;
            }
        }
        Ok(())
    }

    async fn forget_scope(&self, scope: ScopeName) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        txn.delete(&RowKey::Scope(scope)).await?;
        txn.delete(&RowKey::Outbox(scope)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    // A kept copy waits for the question over its connection, also once a teammate brought that back, or for the publish
    // about to ask it. After Keep Mine it stays until the team has the connection again, and says which envelope is only
    // a copy, and so on while that copy waits here. The value both sides last had of a password goes once nothing waits
    // against the team's.
    pub(super) async fn drop_uncontested(&self, scope: ScopeName) -> Result<(), SyncError> {
        let local = self.team_local(scope).await?;
        if local.kept_envelopes.is_empty()
            && local.agreed_envelopes.is_empty()
            && local.left_envelopes.is_empty()
            && local.set_envelopes.is_empty()
        {
            return Ok(());
        }
        let mut contested = self.asked_over_removal(scope).await?;
        contested.extend(self.about_to_ask(scope).await?);
        let connections = self.team_connections(scope).await?;
        let unsent: HashSet<String> = self
            .unsent_envelopes(scope)
            .await?
            .into_iter()
            .map(|envelope| envelope.id)
            .collect();
        let waiting: HashSet<String> = unsent
            .iter()
            .filter(|id| connection_of(id).is_some_and(|(connection, _)| connections.team_has(connection)))
            .cloned()
            .collect();
        let here: HashSet<String> = self
            .team_envelopes(scope)
            .await?
            .into_iter()
            .map(|envelope| envelope.id)
            .collect();
        self.update_local(scope, move |local| {
            local.agreed_envelopes.retain(|agreed| waiting.contains(&agreed.id));
            local.left_envelopes.retain(|left| here.contains(&left.id));
            local.set_envelopes.retain(|id| unsent.contains(id));
            local.kept_envelopes.retain(|copy| {
                waiting.contains(&copy.id)
                    || connection_of(&copy.id).is_some_and(|(connection, _)| {
                        connections.comes_back(connection)
                            || contested.iter().any(|id| library_ids_match(id, connection))
                    })
            });
        })
        .await
    }

    // The connections this device kept over a teammate's deletion, while the choice waits.
    async fn asked_over_removal(&self, scope: ScopeName) -> Result<Vec<String>, SyncError> {
        let connection = KindName::of(Kind::LibraryConnection);
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::ScopeKind(Table::Conflicts, scope, connection))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) if over_removal(&row) => Some(row.key.record_id),
                _ => None,
            })
            .collect())
    }

    // The items this device keeps against the team's deletion, as it would send each.
    pub(super) async fn asked_about(&self, scope: ScopeName) -> Result<Vec<TeamLibraryItem>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(ConflictRow {
                    key,
                    mine: Some(fields),
                    theirs: None,
                    ..
                }) => Some(TeamLibraryItem {
                    kind: key.kind.known().and_then(library_kind)?,
                    id: key.record_id,
                    fields,
                }),
                _ => None,
            })
            .collect())
    }

    // This device's side of each conflict over members.
    pub(super) async fn mine_in_conflict(&self, scope: ScopeName) -> Result<Vec<TeamLibraryItem>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(ConflictRow {
                    key,
                    mine: Some(fields),
                    theirs: Some(_),
                    ..
                }) => Some(TeamLibraryItem {
                    kind: key.kind.known().and_then(library_kind)?,
                    id: key.record_id,
                    fields,
                }),
                _ => None,
            })
            .collect())
    }

    // What each open conflict asks about: the members, or None for the whole item, which one side deleted.
    pub(super) async fn contested_in(&self, scope: ScopeName) -> Result<Vec<Contested>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) => Some(Contested {
                    kind: row.key.kind.known().and_then(library_kind)?,
                    members: (row.mine.is_some() && row.theirs.is_some()).then(|| contested(&row)),
                    id: row.key.record_id,
                }),
                _ => None,
            })
            .collect())
    }

    pub(super) async fn held_back(&self, scope: ScopeName) -> Result<Vec<TeamItemRef>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.record.deleted.is_none() => Some(TeamItemRef {
                    kind: row.key.kind.known().and_then(library_kind)?,
                    id: row.key.record_id,
                }),
                _ => None,
            })
            .collect())
    }

    // The device's side of a team library conflict, read before the answer removes it. None for any other record.
    pub(in crate::service) async fn team_conflict_side(
        &self,
        key: &RecordKey,
    ) -> Result<Option<Option<Value>>, SyncError> {
        if self.team_library.attached.get().is_none() || key.kind.known().and_then(library_kind).is_none() {
            return Ok(None);
        }
        Ok(
            match begin(&self.state).await?.get(&RowKey::Conflict(key.clone())).await? {
                Some(Row::Conflict(row)) => Some(row.mine),
                _ => None,
            },
        )
    }

    // A choice over a connection settles its envelopes before the conflict goes, under the same session lock, so a
    // failure leaves the conflict open, still holding this device's envelopes back, and the choice can be made again.
    pub(in crate::service) async fn team_choosing(
        &self,
        key: &RecordKey,
        seen: [u8; 32],
        keep: ConflictChoice,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let kind = key.kind.known().and_then(library_kind);
        if kind != Some(TeamLibraryKind::Connection) && keep == ConflictChoice::KeepMine {
            return Ok(());
        }
        let Some(Row::Conflict(row)) = begin(&self.state).await?.get(&RowKey::Conflict(key.clone())).await? else {
            return Err(SyncError::Unknown { what: "conflict" });
        };
        if conflict_digest(row.base.as_ref(), row.mine.as_ref(), row.theirs.as_ref()) != seen {
            return Err(SyncError::Changed { what: "conflict" });
        }
        if let Some(kind) = kind.filter(|kind| *kind != TeamLibraryKind::Connection) {
            // The team ends without what this device moved there, so the move ends before the choice lands.
            return self
                .forget_moves_into(&key.scope.wire(), &[(kind, key.record_id.clone())])
                .await;
        }
        let kept = settled(&row, keep);
        if let (ConflictChoice::KeepMine, Some(kept)) = (keep, &kept) {
            if against_deletion(&row) {
                self.restore_kept(key.scope, &key.record_id, kept, read).await?;
            } else if over_removal(&row) {
                self.replace_copies(key.scope, &key.record_id, kept, read).await?;
            }
        }
        let turned_down = match keep {
            ConflictChoice::KeepMine => ConflictChoice::KeepTheirs,
            ConflictChoice::KeepTheirs => ConflictChoice::KeepMine,
        };
        let turned_down = settled(&row, turned_down);
        let sides = (kept.as_ref(), turned_down.as_ref());
        self.settle_envelopes(key.scope, &key.record_id, sides, keep, read)
            .await
    }

    // Keep Mine over a query that left the team for another place this device reads: under its own id it would be there and
    // here, so the text stays here under a new one (0157, Editing in place). False when the choice is the usual one.
    pub(in crate::service) async fn kept_apart(
        &self,
        key: &RecordKey,
        seen: [u8; 32],
        read: &Arc<tablepro_account::PolicyRead>,
    ) -> Result<bool, SyncError> {
        let kind = match key.kind.known().and_then(library_kind) {
            Some(kind) if kind != TeamLibraryKind::Connection => kind,
            _ => return Ok(false),
        };
        let row = match begin(&self.state).await?.get(&RowKey::Conflict(key.clone())).await? {
            Some(Row::Conflict(row)) if against_deletion(&row) => row,
            _ => return Ok(false),
        };
        let Some(fields) = row.mine.clone() else {
            return Ok(false);
        };
        if conflict_digest(row.base.as_ref(), row.mine.as_ref(), row.theirs.as_ref()) != seen {
            return Err(SyncError::Changed { what: "conflict" });
        }
        let id = key.record_id.clone();
        let local = self.team_local(key.scope).await?;
        let published = published_by(&local, kind, &id);
        let elsewhere = self.placed_outside(key.scope).await?;
        if published && !elsewhere.shares(published, kind, &id) {
            // Else the next publish of everything takes the text kept here for one removed from My Queries.
            let gone = id.clone();
            self.update_local_holding(key.scope, Some(read), move |local| {
                local.published.retain(|held| !held.names(kind, &gone));
                local
                    .claims
                    .retain(|claim| !(claim.kind == kind && library_ids_match(&claim.id, &gone)));
            })
            .await?;
        }
        if kind != TeamLibraryKind::Query || !elsewhere.took(published, kind, &id) {
            return Ok(false);
        }
        let save = TeamLibrarySave {
            items: vec![TeamLibraryItem {
                kind,
                id: uuid_id(Uuid::new_v4()),
                fields,
            }],
            removed_items: vec![(kind, id.clone())],
            ..TeamLibrarySave::default()
        };
        // The answered conflict goes as a save's does, so an app that dies in between keeps one copy of the text.
        let answered = TeamLibraryQuestion {
            kind,
            id,
            base: None,
            mine: None,
            theirs: None,
        };
        let team = key.scope.wire();
        self.team_commit_check()?;
        self.store_write_holding(Some(read), move |store| {
            store.save_with_ledger_blocking(&team, save, |ledger| ledger.local(&team).questions.push(answered))
        })
        .await?;
        self.ask_saved(key.scope, Some(read)).await?;
        Ok(true)
    }

    // Keep Theirs turns this device's copy down, so a later publish leaves the team's alone until the copy here changes,
    // and a deletion the team kept is no longer this device's to make. Keep Mine undoes an earlier Keep Theirs.
    pub(in crate::service) async fn team_resolved(
        &self,
        key: &RecordKey,
        keep: ConflictChoice,
        mine: Option<Value>,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let Some(kind) = key.kind.known().and_then(library_kind) else {
            return Ok(());
        };
        if keep == ConflictChoice::KeepMine {
            self.team_commit_check()?;
        }
        let id = key.record_id.clone();
        self.update_local_holding(key.scope, read, move |local| {
            let named = |held_kind, held_id: &str| held_kind == kind && library_ids_match(held_id, &id);
            if kind == TeamLibraryKind::Connection && keep == ConflictChoice::KeepTheirs {
                drop_kept(&mut local.kept_envelopes, |connection| {
                    !library_ids_match(connection, &id)
                });
            }
            local.declined.retain(|copy| !named(copy.kind, &copy.id));
            if keep == ConflictChoice::KeepMine {
                return;
            }
            local.claims.retain(|claim| !named(claim.kind, &claim.id));
            match mine {
                Some(fields) => local.declined.push(TeamLibraryCopy {
                    kind,
                    id: id.clone(),
                    fields,
                }),
                None => local.published.retain(|held| !named(held.kind, &held.id)),
            }
        })
        .await
    }
}
