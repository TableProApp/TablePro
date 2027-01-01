// A publish as the Swift app ran it: a pass first, so the plan reads the team's latest copy, then the plan written to
// the store under the session lock, then a pass that pushes it. What a publish wrote of this device's own items
// becomes this device's to remove once the team holds it as sent.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{
    TeamLibraryCopy, TeamLibraryItem, TeamLibraryKind, TeamLibraryLocal, TeamLibraryMove, TeamLibraryQuestion,
    TeamLibraryRef, TeamLibrarySave, TeamLibraryStore,
};

use super::super::library_seal::{CAPABILITY, pinned};
use super::super::{ServiceSync, Session, begin};
use super::ledger::Ledger;
use super::placed::Placed;
use super::plan::{Plan, Planned, TeamView, kind_of, same_item, secret_targets};
use super::secrets::{EnvelopeWrites, drop_kept};
use super::unsent::{Unsent, settled};
use super::{listed, writes};
use crate::adapters::approval::{self, Contest, split_under};
use crate::adapters::conflict::{contested, left_open, overlay};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::scopes::{LibraryState, Role, ScopePolicies};
use crate::api::state::{ApprovalDecision, ApprovalRow, ConflictRow, Row, RowKey, RowRange, Table};
use crate::api::team_library::{TeamConnection, TeamLibraryError, TeamPublish, UnsentState};
use crate::engine::retryable;

fn removed_connections(planned: &[Planned]) -> Vec<String> {
    let removed = planned.iter().filter_map(|planned| match planned {
        Planned::Delete {
            kind: TeamLibraryKind::Connection,
            id,
        } => Some(id.clone()),
        _ => None,
    });
    removed.collect()
}

// An account that writes a team's library, and the team's switches.
pub(super) struct Writer {
    pub(super) role: Option<Role>,
    pub(super) policies: ScopePolicies,
}

impl ServiceSync {
    // `secrets` names the connections whose secrets go up as team envelopes; a removed connection's go with it.
    pub(super) async fn publish(
        &self,
        team: TeamId,
        plan: impl FnOnce(&TeamView<'_>) -> Result<Plan, TeamLibraryError> + Send,
        secrets: &[TeamConnection],
    ) -> Result<TeamPublish, SyncError> {
        let scope = ScopeName::Team(team);
        self.signed_in()?;
        // What an earlier publish that never ended left is not this one's to bring back.
        self.drop_kept_unasked(scope).await?;
        let publishing = self.publishing(scope, secrets);
        let published = self.publish_named(scope, plan, secrets).await;
        drop(publishing);
        if let Err(error) = self.drop_kept_unasked(scope).await {
            tracing::warn!(code = error.code(), "copies a publish kept wait for the next pass");
        }
        published
    }

    async fn drop_kept_unasked(&self, scope: ScopeName) -> Result<(), SyncError> {
        let _session = self.session.lock().await;
        self.signed_in()?;
        self.ask_saved(scope, None).await?;
        self.drop_uncontested(scope).await
    }

    async fn publish_named(
        &self,
        scope: ScopeName,
        plan: impl FnOnce(&TeamView<'_>) -> Result<Plan, TeamLibraryError> + Send,
        secrets: &[TeamConnection],
    ) -> Result<TeamPublish, SyncError> {
        let shown = self.team_items(scope).await?;
        // The app listed My Queries before this call, so a move the first pass ends is still one its list knows nothing of.
        let moving = self.live_rows().await?;
        let before = self.team_local(scope).await?;
        let first = self.run_pass(PassReason::Person).await;
        self.signed_in()?;
        let session = self.session.lock().await;
        let writer = self.writable_team(&session, scope, first.as_ref().err()).await?;
        self.may_start_library(&session, scope).await?;
        self.ask_saved(scope, None).await?;
        self.settle_ownership(scope).await?;
        let items = self.team_items(scope).await?;
        let bases = self.team_bases(scope).await?;
        let local = self.team_local(scope).await?;
        let mut view = TeamView::new(&items, &bases, &local);
        view.asked = self.asked_about(scope).await?;
        view.mine = self.mine_in_conflict(scope).await?;
        view.contested = self.contested_in(scope).await?;
        let rows = self.live_rows().await?;
        view.published = before.published;
        view.held_back = self.held_back(scope).await?;
        view.review = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        view.elsewhere = self.placed_outside(scope).await?;
        view.moving = moving.into_iter().chain(rows.iter().cloned()).collect();
        let targets = secret_targets(&view, &shown, secrets);
        let Plan {
            writes: planned,
            left_out,
            restored,
        } = plan(&view)?;
        let ledger = Ledger {
            restored,
            changed: edited_on_the_way(scope, &rows, &view, &planned),
            ..Ledger::default()
        };
        let removed = removed_connections(&planned);
        let named: Vec<String> = targets.iter().map(|target| target.id.clone()).collect();
        // Sealed before the policy read is taken: the keys answer from the state file alone.
        let mut envelopes = self.envelope_writes(scope, &writer, targets, &removed).await?;
        self.leave_behind(scope, &planned, &ledger.restored, &mut envelopes)
            .await?;
        let read = self.policy_read().await?;
        self.write_planned(scope, &planned, &envelopes, ledger, &read).await?;
        drop(read);
        drop(session);
        if planned.is_empty() && envelopes.is_empty() {
            let mut publish = TeamPublish {
                secrets_left_out: envelopes.left_out,
                left_out,
                ..TeamPublish::default()
            };
            // An earlier publish may have left the connection waiting for the key, so it isn't up without its secrets.
            if publish.secrets_left_out.is_some()
                && let Some(problem) = self.key_problem(scope).await?
            {
                let _session = self.session.lock().await;
                let waiting = self.team_diff(scope).await?.into_iter().filter(|unsent| {
                    unsent.kind == TeamLibraryKind::Connection
                        && unsent.state != UnsentState::Conflict
                        && named.iter().any(|id| library_ids_match(id, &unsent.key.record_id))
                });
                publish.unsent = u32::try_from(waiting.count()).unwrap_or(u32::MAX);
                publish.problem = (publish.unsent > 0).then_some(problem);
            }
            return Ok(publish);
        }
        let second = self.run_pass(PassReason::Person).await;
        let session = self.session.lock().await;
        let pull_only = self.pull_only(scope, session.body.as_ref()).await?;
        let unsent = self.team_diff(scope).await?;
        let waiting = self.envelopes_waiting(scope, &envelopes).await?;
        let waits = second
            .as_ref()
            .ok()
            .and_then(|report| report.team_problems.get(&scope).cloned());
        let mut publish = outcome(&planned, &unsent, pull_only, second.err(), waits);
        publish.edits = publish
            .edits
            .saturating_add(u32::try_from(envelopes.count()).unwrap_or(u32::MAX));
        publish.unsent = publish
            .unsent
            .saturating_add(u32::try_from(waiting).unwrap_or(u32::MAX));
        if waiting > 0 && publish.problem.is_none() {
            publish.problem = self.envelope_refusal(scope, &envelopes).await?;
            if publish.problem.is_none() && self.waits_for_rotation(scope).await? {
                publish.problem = Some(TeamLibraryError::RotationDue.code().to_owned());
            }
        }
        // A connection waits with a password of an earlier publish too.
        if publish.unsent > 0 && publish.problem.is_none() {
            publish.problem = self.key_problem(scope).await?;
        }
        publish.secrets_left_out = envelopes.left_out;
        publish.left_out = left_out;
        Ok(publish)
    }

    // Why this device can't seal under the team's key now, when the key itself is why.
    async fn key_problem(&self, scope: ScopeName) -> Result<Option<String>, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(None);
        };
        if !self.waits_for_words(scope).await? && !self.hooks.holds_secrets(scope) {
            return Ok(None);
        }
        Ok(Some(self.no_key_error(team).await?.code().to_owned()))
    }

    // An app that can encrypt never starts a team's library unencrypted (0152, New teams). Before the server answered,
    // the push says so.
    pub(super) async fn may_start_library(&self, session: &Session, scope: ScopeName) -> Result<(), SyncError> {
        let listed = session.body.as_ref().is_some_and(|body| body.lists(CAPABILITY));
        let library = session.info(scope).and_then(|info| info.library.as_ref());
        let Some(state) = library.map(|library| library.state).filter(|_| listed) else {
            return Ok(());
        };
        if state == LibraryState::Off {
            let pinned = pinned(begin(&self.state).await?.as_mut(), scope).await?;
            return if !pinned && self.library_empty(scope).await? {
                Err(TeamLibraryError::EncryptionOff.into())
            } else {
                Ok(())
            };
        }
        Ok(())
    }

    // Only a team pulled at least once: an edit planned against nothing would overwrite what the team holds. When the
    // server has not answered since the launch, the last pull says who writes, and each push judges the edit again.
    pub(super) async fn writable_team(
        &self,
        session: &Session,
        scope: ScopeName,
        failed: Option<&SyncError>,
    ) -> Result<Writer, SyncError> {
        let unread = |other: TeamLibraryError| failed.cloned().unwrap_or_else(|| other.into());
        let writer = match (&session.body, failed) {
            (Some(_), _) => {
                let info = session.info(scope).ok_or(TeamLibraryError::UnknownTeam)?;
                Writer {
                    role: info.role,
                    policies: info.policies,
                }
            }
            (None, Some(error)) if retryable(error) => {
                let row = self.scope_row(scope).await?.ok_or_else(|| error.clone())?;
                if !listed(&row) {
                    return Err(TeamLibraryError::UnknownTeam.into());
                }
                Writer {
                    role: row.role,
                    policies: row.policies,
                }
            }
            (None, _) => return Err(unread(TeamLibraryError::UnknownTeam)),
        };
        // Also in a team the account is back in: the pass that finishes the loss would take the edit along.
        if self.team_local(scope).await?.leaving {
            return Err(TeamLibraryError::UnknownTeam.into());
        }
        if !writes(writer.role) {
            return Err(TeamLibraryError::NotWritable.into());
        }
        if !self.team_pulled(scope).await? {
            return Err(unread(TeamLibraryError::NotPulled));
        }
        Ok(writer)
    }

    // One store write holds the items, their envelopes, the claims and the questions, so an app that dies leaves the
    // whole save or none of it, and no password stays sealed for a destination its connection no longer has. The
    // questions then land in the state file: here, or first thing in the next pass, choice or save.
    // An open conflict takes the new copy as its side, so Keep Mine never puts back an older one and a sheet showing
    // that older one is turned away by its digest. The old base no longer says which members this device changed, so
    // the new copy stands against the team's whole, and the store holds the agreed members with the team's value in
    // each contested one, as a pull leaves a conflict. Each write checks the sign-in just before it lands.
    pub(super) async fn write_planned(
        &self,
        scope: ScopeName,
        planned: &[Planned],
        envelopes: &EnvelopeWrites,
        mut moves: Ledger,
        read: &Arc<tablepro_account::PolicyRead>,
    ) -> Result<(), SyncError> {
        // This save's questions take the place of an earlier save's, whose answers may be nowhere else yet.
        self.ask_saved(scope, Some(read)).await?;
        let open: HashMap<RecordKey, ConflictRow> = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) => Some((row.key.clone(), row)),
                _ => None,
            })
            .collect();
        let ConflictWrites { questions, stored } = conflict_writes(scope, planned, &open);
        let items = planned
            .iter()
            .filter_map(|planned| {
                let (Planned::Put { kind, id, fields, .. } | Planned::Contest { kind, id, fields, .. }) = planned
                else {
                    return None;
                };
                let fields = match stored.get(id) {
                    Some(projected) => projected.clone()?,
                    None => fields.clone(),
                };
                Some(TeamLibraryItem {
                    kind: *kind,
                    id: id.clone(),
                    fields,
                })
            })
            .collect();
        let removed_items: Vec<(TeamLibraryKind, String)> = planned
            .iter()
            .filter_map(|planned| match planned {
                Planned::Delete { kind, id } => Some((*kind, id.clone())),
                _ => None,
            })
            .collect();
        let removed: HashSet<String> = removed_items
            .iter()
            .filter(|(kind, _)| *kind == TeamLibraryKind::Connection)
            .map(|(_, id)| id.to_lowercase())
            .collect();
        let save = TeamLibrarySave {
            items,
            removed_items,
            envelopes: envelopes.puts.clone(),
            removed_envelopes: envelopes.removes.clone(),
        };
        let claims = claims_of(planned);
        let restored = std::mem::take(&mut moves.restored);
        let left = envelopes.left.clone();
        let mut settled = envelopes.back.clone();
        settled.extend(envelopes.puts.iter().map(|put| put.id.clone()));
        // One already sealed as this save would seal it gets no new envelope, and is still the person's.
        let set: Vec<String> = envelopes
            .set
            .iter()
            .filter(|id| !envelopes.removes.contains(id))
            .cloned()
            .collect();
        let own: Vec<String> = envelopes.removes.iter().chain(&envelopes.set).cloned().collect();
        let team = scope.wire();
        self.team_commit_check()?;
        self.store_write_holding(Some(read), move |store| {
            store.save_with_ledger_blocking(&team, save, |ledger| {
                moves.write(ledger);
                let local = ledger.local(&team);
                drop_kept(&mut local.kept_envelopes, |connection| {
                    !removed.contains(&connection.to_lowercase())
                });
                // Keep Mine brings back no secret the person cleared or set.
                local.kept_envelopes.retain(|envelope| !own.contains(&envelope.id));
                local.agreed_envelopes.retain(|agreed| !own.contains(&agreed.id));
                // One set or cleared since is the person's latest, so the one left from before (0167) goes.
                for password in &mut local.left_passwords {
                    password.envelopes.retain(|envelope| !own.contains(&envelope.id));
                }
                local.left_passwords.retain(|password| !password.envelopes.is_empty());
                local.left_envelopes.retain(|held| {
                    ![&own, &settled].iter().any(|ids| ids.contains(&held.id))
                        && !left.iter().any(|left| left.id == held.id)
                });
                local.left_envelopes.extend(left);
                local.set_envelopes.retain(|id| !own.contains(id));
                local.set_envelopes.extend(set);
                for (kind, id, claim) in claims {
                    local
                        .claims
                        .retain(|held| !(held.kind == kind && library_ids_match(&held.id, &id)));
                    local.claims.extend(claim);
                }
                local.questions = questions;
                local.restored = restored;
            })
        })
        .await?;
        self.ask_saved(scope, Some(read)).await
    }

    // The rows commit before the store forgets the questions, so an app that dies between the two writes the same rows
    // again.
    pub(in crate::service) async fn ask_saved(
        &self,
        scope: ScopeName,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let TeamLibraryLocal {
            questions, restored, ..
        } = self.team_local(scope).await?;
        if questions.is_empty() && restored.is_empty() {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        for restored in restored {
            let key = RecordKey::new(scope, KindName::of(kind_of(restored.kind)), restored.id);
            let Some(Row::Approval(row)) = txn.get(&RowKey::Approval(key, restored.field)).await? else {
                continue;
            };
            let kept = restored.kept;
            txn.put(Row::Approval(ApprovalRow {
                decision: if restored.answers {
                    ApprovalDecision::Restored { kept }
                } else {
                    ApprovalDecision::Waiting { kept: Some(kept) }
                },
                ..row
            }))
            .await?;
        }
        for question in questions {
            let key = RecordKey::new(scope, KindName::of(kind_of(question.kind)), question.id);
            if question.mine.is_none() && question.theirs.is_none() {
                txn.delete(&RowKey::Conflict(key)).await?;
                continue;
            }
            let row = ConflictRow {
                key,
                base: question.base,
                mine: question.mine,
                theirs: question.theirs,
            };
            // A member the conflict now contests waits for the choice, not in the review as well.
            let open = left_open(Some(&row));
            for waiting in approval::rows_of(txn.as_mut(), &row.key).await? {
                if waiting.decision.is_waiting() && open(&waiting.field) == Contest::Open {
                    txn.delete(&RowKey::Approval(waiting.key, waiting.field)).await?;
                }
            }
            txn.put(Row::Conflict(row)).await?;
        }
        self.team_commit_check()?;
        txn.commit_holding(Box::new(read.cloned())).await?;
        self.team_commit_check()?;
        self.update_local_holding(scope, read, |local| {
            local.questions.clear();
            local.restored.clear();
        })
        .await?;
        self.refresh_counts().await;
        Ok(())
    }

    // Before anything reads the team scopes. A file that does not read says nothing of the personal scope, which syncs on.
    pub(in crate::service) async fn finish_saves_before_pass(&self) -> Result<(), SyncError> {
        match self.unfinished_saves().await {
            Ok(scopes) => self.ask_saved_in(scopes).await,
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    "a save's questions wait for a team library that reads"
                );
                Ok(())
            }
        }
    }

    pub(in crate::service) async fn finish_saves(&self) -> Result<(), SyncError> {
        let scopes = self.unfinished_saves().await?;
        self.ask_saved_in(scopes).await
    }

    // A sign-in that ended finishes nothing: the save waits for the same account.
    async fn unfinished_saves(&self) -> Result<Vec<ScopeName>, SyncError> {
        if self.signed_in().is_err() {
            return Ok(Vec::new());
        }
        let locals = self.store_read(TeamLibraryStore::locals_blocking).await?;
        let asking = locals
            .iter()
            .filter(|local| !(local.questions.is_empty() && local.restored.is_empty()));
        Ok(asking
            .filter_map(|local| ScopeName::parse(&local.team_id).ok())
            .collect())
    }

    async fn ask_saved_in(&self, scopes: Vec<ScopeName>) -> Result<(), SyncError> {
        for scope in scopes {
            self.ask_saved(scope, None).await?;
        }
        Ok(())
    }

    // A claim becomes this device's once the team holds the copy it claimed and nothing of it waits to go up; a team
    // that holds something else, or nothing, ends it. An item the team no longer holds is no longer this device's, so a
    // later publish never removes what someone else brought back. Only against a team pulled to its end.
    pub(super) async fn settle_ownership(&self, scope: ScopeName) -> Result<(), SyncError> {
        if !self.team_pulled(scope).await? {
            return Ok(());
        }
        let local = self.team_local(scope).await?;
        if local.claims.is_empty() && local.published.is_empty() && local.moved_in.is_empty() {
            return Ok(());
        }
        let unsent = self.team_diff(scope).await?;
        let skipped = self.skipped(scope).await?;
        let bases = self.team_bases(scope).await?;
        let live = |kind: TeamLibraryKind, id: &str| {
            bases
                .iter()
                .find(|(held, base)| *held == kind && library_ids_match(&base.key.record_id, id))
                .map(|(_, base)| base)
                .filter(|base| base.deleted.is_none())
        };
        let waiting = |kind: TeamLibraryKind, id: &str| {
            !settled(&unsent, kind, id)
                || skipped
                    .get(&KindName::of(kind_of(kind)))
                    .is_some_and(|held| held.iter().any(|held| library_ids_match(held, id)))
        };
        let mut taken = Vec::new();
        let mut ended = Vec::new();
        for claim in local.claims.iter().filter(|claim| !waiting(claim.kind, &claim.id)) {
            let holds = live(claim.kind, &claim.id)
                .and_then(|base| base.fields.as_ref())
                .is_some_and(|fields| same_item(claim.kind, fields, &claim.fields));
            let named = (claim.kind, claim.id.clone());
            if holds {
                taken.push(named);
            } else {
                ended.push(named);
            }
        }
        let released: Vec<(TeamLibraryKind, String)> = local
            .published
            .iter()
            .filter(|held| live(held.kind, &held.id).is_none() && !waiting(held.kind, &held.id))
            .map(|held| (held.kind, held.id.clone()))
            .collect();
        let left: Vec<(TeamLibraryKind, String)> = local
            .moved_in
            .iter()
            .filter(|held| live(held.kind, &held.id).is_none() && !waiting(held.kind, &held.id))
            .map(|held| (held.kind, held.id.clone()))
            .collect();
        if taken.is_empty() && ended.is_empty() && released.is_empty() && left.is_empty() {
            return Ok(());
        }
        self.update_local(scope, move |local| {
            let named = |kind: TeamLibraryKind, id: &str, list: &[(TeamLibraryKind, String)]| {
                list.iter()
                    .any(|(held, held_id)| *held == kind && library_ids_match(held_id, id))
            };
            local
                .claims
                .retain(|claim| !named(claim.kind, &claim.id, &taken) && !named(claim.kind, &claim.id, &ended));
            local.declined.retain(|copy| !named(copy.kind, &copy.id, &taken));
            local.published.retain(|held| !named(held.kind, &held.id, &released));
            local.moved_in.retain(|held| !named(held.kind, &held.id, &left));
            for (kind, id) in taken {
                if !local.published.iter().any(|held| held.names(kind, &id)) {
                    local.published.push(TeamLibraryRef { kind, id });
                }
            }
        })
        .await
    }
}

// This person's edits of copies still arriving here, so the move does not ask about them. One a teammate changed first
// still asks.
fn edited_on_the_way(
    scope: ScopeName,
    rows: &[TeamLibraryMove],
    view: &TeamView<'_>,
    planned: &[Planned],
) -> Vec<(TeamLibraryMove, TeamLibraryMove)> {
    let team = scope.wire();
    planned
        .iter()
        .filter_map(|planned| {
            let Planned::Put { kind, id, fields, .. } = planned else {
                return None;
            };
            let row = rows
                .iter()
                .find(|row| row.to.as_deref() == Some(&team) && row.names(*kind, id))?;
            let held = Placed::of_team(view.held(*kind, id)?)?;
            let now = Placed::of_team(&TeamLibraryItem {
                kind: *kind,
                id: id.clone(),
                fields: fields.clone(),
            })?;
            held.is_expected(row).then(|| {
                let accepted = TeamLibraryMove {
                    accepted: Some(now.content()),
                    ..row.clone()
                };
                (row.clone(), accepted)
            })
        })
        .collect()
}

// What each planned item does to the conflict open on it, or the ask it opens.
struct ConflictWrites {
    questions: Vec<TeamLibraryQuestion>,
    // The copy the store takes of each conflicted item: None while it stands against a deletion.
    stored: HashMap<String, Option<Value>>,
}

fn conflict_writes(scope: ScopeName, planned: &[Planned], open: &HashMap<RecordKey, ConflictRow>) -> ConflictWrites {
    let mut questions: Vec<TeamLibraryQuestion> = Vec::new();
    let mut stored: HashMap<String, Option<Value>> = HashMap::new();
    for planned in planned {
        let item = planned.item();
        let key = RecordKey::new(scope, KindName::of(kind_of(item.kind)), item.id.clone());
        let question = |base, mine, theirs| TeamLibraryQuestion {
            kind: item.kind,
            id: item.id.clone(),
            base,
            mine,
            theirs,
        };
        let mine = match planned {
            Planned::Put { fields, .. } | Planned::Ask { fields, .. } | Planned::Contest { fields, .. } => {
                Some(fields.clone())
            }
            Planned::Delete { .. } => None,
        };
        let row = match (open.get(&key), planned) {
            (Some(held), _) if mine == held.theirs => {
                questions.push(question(None, None, None));
                continue;
            }
            (Some(held), _) => ConflictRow {
                key,
                base: if mine.is_some() { None } else { held.base.clone() },
                mine,
                theirs: held.theirs.clone(),
            },
            (None, Planned::Contest { base, theirs, .. }) => ConflictRow {
                key,
                base: Some(base.clone()),
                mine,
                theirs: Some(theirs.clone()),
            },
            (None, Planned::Ask { .. }) => {
                questions.push(question(None, mine, None));
                continue;
            }
            (None, _) => continue,
        };
        if let Some(fields) = &row.mine {
            // Against a deletion the store holds nothing until the person answers, as an ask leaves it. A contested
            // member a pull applies only with approval keeps this device's value, as the pull leaves it.
            let projected = row.theirs.as_ref().map(|theirs| {
                let merged = overlay(fields, Some(theirs), &contested(&row));
                split_under(
                    kind_of(item.kind),
                    &row.key,
                    Some(fields),
                    &merged,
                    &[],
                    &left_open(Some(&row)),
                )
                .fields
            });
            stored.insert(item.id.clone(), projected);
        }
        questions.push(question(row.base, row.mine, row.theirs));
    }
    ConflictWrites { questions, stored }
}

// Each planned item's claim: an own item's copy, or none for a move of someone else's item or a removal.
fn claims_of(planned: &[Planned]) -> Vec<(TeamLibraryKind, String, Option<TeamLibraryCopy>)> {
    planned
        .iter()
        .map(|planned| match planned {
            Planned::Put {
                kind, id, fields, own, ..
            }
            | Planned::Ask { kind, id, fields, own } => (
                *kind,
                id.clone(),
                own.then(|| TeamLibraryCopy {
                    kind: *kind,
                    id: id.clone(),
                    fields: fields.clone(),
                }),
            ),
            Planned::Contest { kind, id, .. } | Planned::Delete { kind, id } => (*kind, id.clone(), None),
        })
        .collect()
}

fn outcome(
    planned: &[Planned],
    unsent: &[Unsent],
    pull_only: bool,
    failed: Option<SyncError>,
    waits: Option<String>,
) -> TeamPublish {
    let mine: Vec<&Unsent> = unsent
        .iter()
        .filter(|unsent| {
            planned.iter().any(|planned| {
                planned.item().kind == unsent.kind && library_ids_match(&planned.item().id, &unsent.key.record_id)
            })
        })
        .collect();
    let conflicts = mine
        .iter()
        .filter(|unsent| unsent.state == UnsentState::Conflict)
        .count();
    // Another edit's wait is nothing this publish has to say.
    let waits = waits.filter(|code| {
        code != TeamLibraryError::ItemUnreadable.code()
            || mine.iter().any(|unsent| unsent.state == UnsentState::Waiting)
    });
    let refused = mine.iter().find_map(|unsent| match &unsent.state {
        UnsentState::Refused { code } => Some(code.clone()),
        _ => None,
    });
    let problem = failed
        .map(|error| error.code().to_owned())
        .or_else(|| pull_only.then(|| TeamLibraryError::PullOnly.code().to_owned()))
        .or(waits)
        .or(refused);
    TeamPublish {
        edits: u32::try_from(planned.len()).unwrap_or(u32::MAX),
        conflicts: u32::try_from(conflicts).unwrap_or(u32::MAX),
        unsent: u32::try_from(mine.len() - conflicts).unwrap_or(u32::MAX),
        problem,
        secrets_left_out: None,
        left_out: Vec::new(),
    }
}
