// A vault item's earlier copies (0161), read from the server each time and kept nowhere here. They open with the vault's
// ring and touch no floor, base or store. A restore is an ordinary edit, under the rules of any other.

use std::collections::{BTreeSet, HashSet};
use std::sync::{MutexGuard, PoisonError};

use serde_json::Value;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_records::record_id::library_ids_match;
use tablepro_records::schema::readable;
use tablepro_storage::{TeamLibraryKind, TeamLibraryRestored};

use super::super::sealed::{self, store_fields};
use super::super::{ServiceSync, begin};
use super::placed::digest_of;
use super::plan::{Plan, Planned, TeamView, kind_of, same_item, with_unknown_members};
use super::secrets::{applies, connection_of};
use super::{LIBRARY_KINDS, writes};
use crate::adapters::approval;
use crate::adapters::fields::{get, set, with_members_of};
use crate::api::error::SyncError;
use crate::api::history::{
    CAPABILITY, CLEAR_VAULT, DeletedItem, HistoryAccess, ItemHistory, ItemVersion, KeptCopy, VersionContent,
};
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody, RecordToOpen};
use crate::api::scopes::{LibraryState, Role, ScopesBody};
use crate::api::state::{ApprovalDecision, BaseRow};
use crate::api::team_library::{TeamItemRef, TeamLibraryError, TeamPublish};
use crate::api::transport::TransportError;
use crate::engine::{Pending, PendingOp};

impl ServiceSync {
    pub async fn history_access(&self, vault: TeamId) -> Result<HistoryAccess, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let Some(body) = &session.body else {
            return Ok(HistoryAccess::Unknown);
        };
        let info = session
            .info(ScopeName::Team(vault))
            .filter(|_| body.lists(CAPABILITY))
            .filter(|info| {
                info.library
                    .as_ref()
                    .is_some_and(|library| library.state != LibraryState::Off)
            });
        Ok(
            info.map_or(HistoryAccess::Unavailable, |info| HistoryAccess::Available {
                restores: writes(info.role),
                clears: info.role.is_some_and(Role::manages_keys),
                clears_vault: info.role.is_some_and(Role::manages_keys) && body.lists(CLEAR_VAULT),
            }),
        )
    }

    // As a server without the call would answer.
    async fn keeps_history(&self, vault: TeamId) -> Result<(), SyncError> {
        match self.history_access(vault).await? {
            HistoryAccess::Unavailable => Err(TransportError::NotFound.into()),
            HistoryAccess::Unknown | HistoryAccess::Available { .. } => Ok(()),
        }
    }

    pub async fn item_versions(&self, vault: TeamId, item: &TeamItemRef) -> Result<ItemHistory, SyncError> {
        self.keeps_history(vault).await?;
        let item = self.stored_item(vault, item).await?;
        let mut versions = self.versions_of(vault, &item).await?;
        let scope = ScopeName::Team(vault);
        let bases = self.bases_in(scope, kind_of(item.kind)).await?;
        let current = team_copy(bases.iter().find(|base| base.key.record_id == item.id)).cloned();
        if item.kind == TeamLibraryKind::Connection {
            let passwords = self.vault_passwords(vault, &item.id).await?;
            for version in &mut versions {
                if let VersionContent::Readable { fields, .. } = &version.content {
                    version.asks_password = asks_password(&passwords, current.is_some(), fields);
                }
            }
        }
        let key = RecordKey::new(scope, kind_of(item.kind), item.id);
        let unsent_edit = self.team_diff(scope).await?.iter().any(|unsent| unsent.key == key);
        self.signed_in()?;
        Ok(ItemHistory {
            current_digest: current.as_ref().map(digest_of),
            current,
            unsent_edit,
            versions,
        })
    }

    async fn vault_passwords(&self, vault: TeamId, connection: &str) -> Result<Vec<(SecretKind, Password)>, SyncError> {
        let scope = ScopeName::Team(vault);
        let of = |id: &str| {
            connection_of(id)
                .filter(|(held, _)| library_ids_match(held, connection))
                .map(|(_, kind)| kind)
        };
        let unopened = self.unopened_envelopes(scope).await?;
        let mut passwords: Vec<(SecretKind, Password)> = unopened
            .iter()
            .filter_map(|id| of(id).map(|kind| (kind, Password::Unread)))
            .collect();
        for base in self.bases_in(scope, Kind::SecretEnvelope).await? {
            let id = &base.key.record_id;
            let Some(kind) = of(id).filter(|_| !unopened.contains(id)) else {
                continue;
            };
            let password = match base.fields.as_ref().filter(|_| base.deleted.is_none()) {
                Some(sealed) => match self.open_here(vault, id, sealed).await? {
                    Some(opened) => Password::For(opened.dest),
                    None => Password::Unread,
                },
                None => Password::Gone,
            };
            passwords.push((kind, password));
        }
        Ok(passwords)
    }

    // The server finds a record by the id exactly as it is stored.
    async fn stored_item(&self, vault: TeamId, item: &TeamItemRef) -> Result<TeamItemRef, SyncError> {
        let bases = self.bases_in(ScopeName::Team(vault), kind_of(item.kind)).await?;
        let ids: Vec<String> = bases.into_iter().map(|base| base.key.record_id).collect();
        if ids.contains(&item.id) {
            return Ok(item.clone());
        }
        let id = ids.into_iter().find(|id| library_ids_match(id, &item.id));
        Ok(TeamItemRef {
            kind: item.kind,
            id: id.unwrap_or_else(|| item.id.clone()),
        })
    }

    async fn versions_of(&self, vault: TeamId, item: &TeamItemRef) -> Result<Vec<ItemVersion>, SyncError> {
        let kind = kind_of(item.kind);
        let mut copies = self.transport.record_versions(vault, kind, item.id.clone()).await?;
        copies.sort_by_key(|copy| std::cmp::Reverse(copy.version));
        let asked: Vec<RecordToOpen> = copies
            .iter()
            .map(|copy| RecordToOpen {
                kind: KindName::of(kind),
                wire_id: item.id.clone(),
                fields: copy.fields.clone(),
            })
            .collect();
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        let opened = self.keys.open_team_records(vault, asked).await?.records;
        if opened.len() != copies.len() {
            return Err(SyncError::Malformed { what: "opened records" });
        }
        let opened = opened.into_iter().map(if_it_opens).collect::<Result<Vec<_>, _>>()?;
        self.signed_in()?;
        Ok(versions(item, copies, opened))
    }

    // `digest` is the version's as it was shown, and `current` the `current_digest` beside it. Both are read again, so what
    // comes back and what it replaces are what the person saw.
    pub async fn restore_version(
        &self,
        vault: TeamId,
        item: &TeamItemRef,
        digest: [u8; 32],
        current: Option<String>,
    ) -> Result<TeamPublish, SyncError> {
        self.keeps_history(vault).await?;
        let item = self.stored_item(vault, item).await?;
        let fields = self
            .versions_of(vault, &item)
            .await?
            .into_iter()
            .find_map(|version| match version.content {
                VersionContent::Readable { digest: held, fields } if held == digest => Some(fields),
                _ => None,
            })
            .ok_or(SyncError::Changed {
                what: "an item's version",
            })?;
        let key = RecordKey::new(ScopeName::Team(vault), kind_of(item.kind), item.id.clone());
        let marked = key.clone();
        // Marked only once it is planned, so an edit the first pass sends is not taken for it.
        let plan = move |view: &TeamView<'_>| {
            if team_copy(view.base(item.kind, &item.id)).map(digest_of) != current {
                return Err(SyncError::Changed {
                    what: "an item's current copy",
                });
            }
            let plan = restored(view, ScopeName::Team(vault), &item, fields)?;
            if !plan.writes.is_empty() {
                self.restoring().insert(marked);
            }
            Ok(plan)
        };
        let published = self.publish(vault, plan, &[]).await;
        // A publish can fail after its write, which then goes up later and is still a restore.
        if self.nothing_unsent(&key).await {
            self.restoring().remove(&key);
        }
        if let Err(SyncError::TeamLibrary(TeamLibraryError::NeedsApproval)) = &published {
            self.review_again(&key).await?;
        }
        published
    }

    // No review lists a refused connection, so one refused here could never be decided again, nor restored.
    async fn review_again(&self, key: &RecordKey) -> Result<(), SyncError> {
        let session = self.session.lock().await;
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        approval::ask_refused(txn.as_mut(), key).await?;
        txn.commit().await?;
        drop(session);
        self.refresh_counts().await;
        Ok(())
    }

    pub async fn clear_item_history(&self, vault: TeamId, item: &TeamItemRef) -> Result<(), SyncError> {
        self.keeps_history(vault).await?;
        let item = self.stored_item(vault, item).await?;
        let proof = self.vault_proof().await?;
        let kind = kind_of(item.kind);
        self.transport
            .clear_record_versions(vault, kind, item.id, proof)
            .await?;
        Ok(())
    }

    pub async fn clear_vault_history(&self, vault: TeamId) -> Result<(), SyncError> {
        self.keeps_history(vault).await?;
        let session = self.session.lock().await;
        if session.body.as_ref().is_some_and(|body| !body.lists(CLEAR_VAULT)) {
            return Err(TransportError::NotFound.into());
        }
        drop(session);
        let proof = self.vault_proof().await?;
        self.transport.clear_vault_versions(vault, proof).await?;
        Ok(())
    }

    // What was deleted from the vault, as this device last had it. Whether the server still has a version of one, only
    // `item_versions` tells.
    pub async fn deleted_items(&self, vault: TeamId) -> Result<Vec<DeletedItem>, SyncError> {
        let scope = ScopeName::Team(vault);
        if self.history_access(vault).await? == HistoryAccess::Unavailable || self.team_hidden(scope).await? {
            return Ok(Vec::new());
        }
        let held = self.team_items(scope).await?;
        let asked = self.asked_about(scope).await?;
        let local = self.team_local(scope).await?;
        let elsewhere = self.placed_outside(scope).await?;
        let mut txn = begin(&self.state).await?;
        let mut deleted = Vec::new();
        for kind in LIBRARY_KINDS {
            for (id, floor) in sealed::floors(txn.as_mut(), scope, &KindName::of(kind_of(kind))).await? {
                let there = held
                    .iter()
                    .chain(&asked)
                    .any(|item| item.kind == kind && library_ids_match(&item.id, &id));
                let published = super::plan::published_by(&local, kind, &id);
                let Some(copy) = floor.copy.filter(|copy| copy.deleted && !there) else {
                    continue;
                };
                if elsewhere.took(published, kind, &id) {
                    continue;
                }
                deleted.push(DeletedItem {
                    item: TeamItemRef { kind, id },
                    fields: copy.fields.as_ref().map(store_fields),
                });
            }
        }
        drop(txn);
        deleted.sort_by(|a, b| a.item.id.cmp(&b.item.id));
        self.signed_in()?;
        Ok(deleted)
    }

    // The server can't tell a sealed deletion or a restore from an edit, so the app says it. One that lists no
    // `record_versions` refuses the member and the whole push with it.
    pub(in crate::service) fn keeps_replaced(&self, body: &ScopesBody, pending: &Pending) -> bool {
        body.lists(CAPABILITY) && (pending.op == PendingOp::Delete || self.restoring().contains(&pending.key))
    }

    async fn nothing_unsent(&self, key: &RecordKey) -> bool {
        let unsent = self.team_diff(key.scope).await;
        unsent.is_ok_and(|unsent| !unsent.iter().any(|unsent| unsent.key == *key))
    }

    // A dropped restore answers nothing, so what it answered is in review again.
    pub(super) async fn drop_restores(&self, scope: ScopeName) -> Result<(), SyncError> {
        self.restoring().retain(|key| key.scope != scope);
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        approval::ask_restored(txn.as_mut(), scope).await?;
        txn.commit().await?;
        Ok(())
    }

    pub(in crate::service) fn restore_landed(&self, key: &RecordKey) {
        self.restoring().remove(key);
    }

    // Only while the app runs. A restore still unsent as it quits goes up as an edit, and then the server may leave out the
    // copy it replaces when the same person wrote it within 10 minutes.
    fn restoring(&self) -> MutexGuard<'_, HashSet<RecordKey>> {
        self.team_library
            .restoring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn if_it_opens(opened: Result<OpenedRecord, SyncError>) -> Result<Option<OpenedRecord>, SyncError> {
    match opened {
        Ok(record) => Ok(Some(record)),
        Err(SyncError::Keys(_) | SyncError::NotAllowed { .. } | SyncError::Locked { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

// A version nobody can open, and one whose revision doesn't fit its place, say nothing. Each write goes one revision up,
// under the same key or a later one, so two copies the wrong way round can't both be where the server puts them.
fn versions(item: &TeamItemRef, copies: Vec<KeptCopy>, opened: Vec<Option<OpenedRecord>>) -> Vec<ItemVersion> {
    let revisions: Vec<Option<(Version, Version)>> = opened
        .iter()
        .map(|record| record.as_ref().map(|record| (record.kv, record.rv)))
        .collect();
    let fits = |at: usize| {
        let Some(own) = revisions[at] else { return false };
        let newer = revisions[..at].iter().flatten().all(|revision| *revision > own);
        newer && revisions[at + 1..].iter().flatten().all(|revision| *revision < own)
    };
    copies
        .into_iter()
        .zip(opened)
        .enumerate()
        .map(|(at, (copy, opened))| ItemVersion {
            version: copy.version,
            written_at_ms: copy.written_at_ms,
            writer: copy.writer,
            writer_name: copy.writer_name,
            device: copy.device,
            asks_password: false,
            content: match opened.filter(|_| fits(at)) {
                Some(OpenedRecord {
                    body: RecordBody::Deleted,
                    ..
                }) => VersionContent::Deleted,
                Some(OpenedRecord {
                    body: RecordBody::Fields(fields),
                    digest,
                    ..
                }) if readable(kind_of(item.kind), &item.id, &fields) => VersionContent::Readable {
                    digest,
                    fields: store_fields(&fields),
                },
                _ => VersionContent::Unreadable,
            },
        })
        .collect()
}

// The old fields over the copy the vault has now, or over its deletion, which this person knows of: so it asks nothing.
// Judged by the team's copy, as this device may hold an older value of one in review. A value in review that the restore
// changes for everyone is answered by it. One it leaves as the team has it stays in review, at this device's value.
fn restored(
    view: &TeamView<'_>,
    scope: ScopeName,
    item: &TeamItemRef,
    mut fields: Value,
) -> Result<Plan, TeamLibraryError> {
    let kind = item.kind;
    if view
        .contested
        .iter()
        .any(|held| held.kind == kind && library_ids_match(&held.id, &item.id))
    {
        return Err(TeamLibraryError::InConflict);
    }
    let held = view.held(kind, &item.id);
    let team = team_copy(view.base(kind, &item.id));
    let published = view.publishes(kind, &item.id);
    // One id in two places is how a move looks, and the next pass would take one of them away again.
    if held.is_none() && view.elsewhere.took(published, kind, &item.id) {
        return Err(TeamLibraryError::ItemGone);
    }
    let name = KindName::of(kind_of(kind));
    // One the person deleted here has open values too, but this device had it, and no review lists it.
    let whole = view.held_back.iter().any(|held| held == item);
    if held.is_none() && whole && view.review.contains(&name, &item.id) {
        return Err(TeamLibraryError::NeedsApproval);
    }
    let member = match kind {
        TeamLibraryKind::Folder => Some("parent_client_id"),
        TeamLibraryKind::Query => Some("folder_client_id"),
        TeamLibraryKind::Connection => None,
    };
    if let Some(member) = member
        && let Some(folder) = fields.get(member).and_then(Value::as_str)
        && !takes_in(view, folder, item)
    {
        set(&mut fields, &format!("/{member}"), None);
    }
    if view.tangled(kind, &item.id, &fields) {
        return Err(TeamLibraryError::IdCaseCollision);
    }
    let here = held.map(|held| &held.fields);
    let fields = with_unknown_members(kind, here, with_unknown_members(kind, team, fields));
    let in_vault = team.is_some_and(|team| same_item(kind, team, &fields));
    // A member a vault never carries stays as it is here, whatever the version says of it.
    let mut fields = with_members_of(kind_of(kind), scope, &fields, here, &BTreeSet::new());
    let mut reviewed = Vec::new();
    for row in view.review.rows(&name, &item.id) {
        let answers = get(Some(&fields), &row.field) != get(team, &row.field);
        let kept = row.decision.held_back().or(get(here, &row.field));
        let kept = kept.cloned().unwrap_or(Value::Null);
        if !answers {
            set(&mut fields, &row.field, (!kept.is_null()).then(|| kept.clone()));
        }
        if answers != matches!(row.decision, ApprovalDecision::Restored { .. }) {
            reviewed.push(TeamLibraryRestored {
                kind,
                id: row.key.record_id.clone(),
                field: row.field.clone(),
                kept,
                answers,
            });
        }
    }
    if in_vault && reviewed.is_empty() && held.is_some_and(|held| same_item(kind, &held.fields, &fields)) {
        return Ok(Plan::default());
    }
    Ok(Plan {
        writes: vec![Planned::Put {
            kind,
            id: item.id.clone(),
            fields,
            own: held.is_none() && view.deleted(kind, &item.id) && view.elsewhere.shares(published, kind, &item.id),
        }],
        restored: reviewed,
        ..Plan::default()
    })
}

fn team_copy(base: Option<&BaseRow>) -> Option<&Value> {
    base.filter(|base| base.deleted.is_none())
        .and_then(|base| base.fields.as_ref())
}

// The vault's password of a connection, as this device reads it.
enum Password {
    For(Value),
    // It doesn't open here, so nothing says where it goes.
    Unread,
    Gone,
}

// By the address the password was sealed for, which can still be the old one when a move left it alone. One cleared
// while the connection stayed was nobody's to bring back.
fn asks_password(passwords: &[(SecretKind, Password)], lives: bool, then: &Value) -> bool {
    passwords.iter().any(|(kind, password)| {
        applies(kind, then)
            && match password {
                Password::For(place) => !lives || *place != destination(Kind::LibraryConnection, kind, then),
                Password::Unread => true,
                Password::Gone => !lives,
            }
    })
}

// Whether the folder is still there, and not inside the one that comes back.
fn takes_in(view: &TeamView<'_>, folder: &str, item: &TeamItemRef) -> bool {
    let mut next = Some(folder.to_owned());
    for depth in 0..=view.items.len() {
        let Some(id) = next else { return true };
        if item.kind == TeamLibraryKind::Folder && library_ids_match(&id, &item.id) {
            return false;
        }
        let Some(held) = view.held(TeamLibraryKind::Folder, &id) else {
            return depth > 0;
        };
        next = held
            .fields
            .get("parent_client_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    false
}
