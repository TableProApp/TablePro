// A vault item's earlier copies (0161), read from the server each time and kept nowhere here. They open with the vault's
// ring and touch no floor, base or store. A restore is an ordinary edit, under the rules of any other.

use std::collections::HashSet;
use std::sync::{MutexGuard, PoisonError};

use serde_json::Value;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::record_id::library_ids_match;
use tablepro_records::schema::readable;
use tablepro_storage::TeamLibraryKind;

use super::super::sealed::{self, store_fields};
use super::super::{ServiceSync, begin};
use super::plan::{Plan, Planned, TeamView, kind_of, same_item, with_unknown_members};
use super::{LIBRARY_KINDS, writes};
use crate::api::error::SyncError;
use crate::api::history::{CAPABILITY, DeletedItem, HistoryAccess, ItemVersion, KeptCopy, VersionContent};
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody, RecordToOpen};
use crate::api::scopes::{LibraryState, Role, ScopesBody};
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

    pub async fn item_versions(&self, vault: TeamId, item: &TeamItemRef) -> Result<Vec<ItemVersion>, SyncError> {
        self.keeps_history(vault).await?;
        let item = self.stored_item(vault, item).await?;
        self.versions_of(vault, &item).await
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

    // `digest` is the version's as it was shown. It is read again, so what comes back is what the person saw.
    pub async fn restore_version(
        &self,
        vault: TeamId,
        item: &TeamItemRef,
        digest: [u8; 32],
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
            let planned = restored(view, &item, fields)?;
            if planned.is_some() {
                self.restoring().insert(marked);
            }
            Ok(Plan::from(planned.into_iter().collect::<Vec<_>>()))
        };
        let published = self.publish(vault, plan, &[]).await;
        if published.is_err() {
            self.restoring().remove(&key);
        }
        published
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
// None when they are what the vault has.
fn restored(view: &TeamView<'_>, item: &TeamItemRef, mut fields: Value) -> Result<Option<Planned>, TeamLibraryError> {
    let kind = item.kind;
    if view
        .contested
        .iter()
        .any(|held| held.kind == kind && library_ids_match(&held.id, &item.id))
    {
        return Err(TeamLibraryError::InConflict);
    }
    let held = view.held(kind, &item.id);
    let published = view.publishes(kind, &item.id);
    // One id in two places is how a move looks, and the next pass would take one of them away again.
    if held.is_none() && view.elsewhere.took(published, kind, &item.id) {
        return Err(TeamLibraryError::ItemGone);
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
        crate::adapters::fields::set(&mut fields, &format!("/{member}"), None);
    }
    if view.tangled(kind, &item.id, &fields) {
        return Err(TeamLibraryError::IdCaseCollision);
    }
    let fields = with_unknown_members(kind, held.map(|held| &held.fields), fields);
    if held.is_some_and(|held| same_item(kind, &held.fields, &fields)) {
        return Ok(None);
    }
    Ok(Some(Planned::Put {
        kind,
        id: item.id.clone(),
        fields,
        own: held.is_none() && view.deleted(kind, &item.id) && view.elsewhere.shares(published, kind, &item.id),
    }))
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
