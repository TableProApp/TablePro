// What stays of a team the account lost: the edits and passwords this person made and the team never took (0167). The
// edits wait as `imports` do, outside the library and its diff, so nothing gone here ever reads as a deletion.

use std::collections::HashMap;

use serde_json::Value;
use tablepro_records::Kind;
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{
    TeamLibraryEnvelope, TeamLibraryImported, TeamLibraryKind, TeamLibraryLeavings, TeamLibraryLeftEnvelope,
    TeamLibraryLeftPassword, TeamLibrarySave,
};

use super::super::{ServiceSync, Session};
use super::import::refuse_by_role;
use super::placed::digest_of;
use super::unsent::{Unsent, name_of};
use super::writes;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::state::BaseRow;
use crate::api::team_library::{TeamLibraryError, UnsentState};
use crate::engine::JournalEntry;

fn same_connection(edit: &TeamLibraryImported, connection: &str) -> bool {
    edit.kind == TeamLibraryKind::Connection && library_ids_match(&edit.id, connection)
}

// None for a deletion: what the team still has isn't this person's.
fn left_edit(unsent: Unsent) -> Option<TeamLibraryImported> {
    let fields = unsent.fields.filter(|_| !unsent.deletion)?;
    let base: Option<&BaseRow> = unsent.base.as_ref();
    let asked = unsent.state == UnsentState::Conflict;
    Some(TeamLibraryImported {
        kind: unsent.kind,
        id: unsent.key.record_id,
        // A version with no digest is a base nobody can compare, so the person is asked.
        base_version: base.map(|base| base.version.unwrap_or_default()).or(asked.then_some(0)),
        base_fields: None,
        base_digest: base
            .filter(|base| base.deleted.is_none())
            .and_then(|base| base.fields.as_ref())
            .map(digest_of),
        fields: Some(fields),
        moved: false,
        refused: unknown_team(),
    })
}

fn unknown_team() -> Option<String> {
    Some(TeamLibraryError::UnknownTeam.code().to_owned())
}

fn unchanged(password: &TeamLibraryLeftPassword, live: &HashMap<String, Value>) -> bool {
    password
        .envelopes
        .iter()
        .all(|envelope| live.get(&envelope.id).map(digest_of) == envelope.base_digest)
}

impl ServiceSync {
    pub(super) async fn leavings(&self, scope: ScopeName) -> Result<TeamLibraryLeavings, SyncError> {
        self.readable()?;
        let local = self.team_local(scope).await?;
        let mut edits = local.imports;
        edits.retain(|edit| edit.fields.is_some());
        for edit in &mut edits {
            edit.refused = unknown_team();
            if let Some(base) = edit.base_fields.take() {
                edit.base_digest = Some(digest_of(&base));
            }
        }
        for edit in self.team_diff(scope).await?.into_iter().filter_map(left_edit) {
            edits.retain(|held| held.kind != edit.kind || !library_ids_match(&held.id, &edit.id));
            edits.push(edit);
        }
        let mut passwords = local.left_passwords;
        for password in &mut passwords {
            password.refused = unknown_team();
        }
        for password in self.left_passwords(scope).await? {
            passwords.retain(|held| !library_ids_match(&held.connection, &password.connection));
            passwords.push(password);
        }
        Ok(TeamLibraryLeavings { edits, passwords })
    }

    async fn left_passwords(&self, scope: ScopeName) -> Result<Vec<TeamLibraryLeftPassword>, SyncError> {
        let unsent = self.unsent_passwords(scope).await?;
        if unsent.is_empty() {
            return Ok(Vec::new());
        }
        let live = self.live_envelopes(scope).await?;
        // The value both sides last had, where the team has a newer one: against that one it would go over a teammate's.
        let agreed = self.team_local(scope).await?.agreed_envelopes;
        let base_digest = |id: &str| match agreed.iter().find(|agreed| agreed.id == id) {
            Some(agreed) => agreed.fields.as_ref().map(digest_of),
            None => live.get(id).map(digest_of),
        };
        let here = self.team_envelopes(scope).await?;
        let items = self.team_items(scope).await?;
        let hidden = self.team_hidden(scope).await?;
        Ok(unsent
            .into_iter()
            .map(|password| TeamLibraryLeftPassword {
                name: items
                    .iter()
                    .filter(|_| !hidden)
                    .find(|item| {
                        item.kind == TeamLibraryKind::Connection && library_ids_match(&item.id, &password.connection)
                    })
                    .and_then(|item| name_of(Some(&item.fields))),
                envelopes: here
                    .iter()
                    .filter(|held| password.envelopes.contains(&held.id))
                    .map(|held| TeamLibraryLeftEnvelope {
                        id: held.id.clone(),
                        fields: held.fields.clone(),
                        base_digest: base_digest(&held.id),
                    })
                    .collect(),
                connection: password.connection,
                refused: unknown_team(),
            })
            // One only cleared is a deletion.
            .filter(|password| !password.envelopes.is_empty())
            .collect())
    }

    // Once the team is pulled and the edits left with these are back. A password the team changed meanwhile stays its
    // own, and this one stays listed.
    pub(super) async fn apply_left_passwords(&self, session: &Session, scope: ScopeName) -> Result<(), SyncError> {
        let Some(info) = session.info(scope) else {
            return Ok(());
        };
        if self.team_local(scope).await?.left_passwords.is_empty() {
            return Ok(());
        }
        let writable = writes(info.role);
        let local = self
            .update_local(scope, move |local| {
                for password in &mut local.left_passwords {
                    refuse_by_role(&mut password.refused, writable);
                }
                local.clone()
            })
            .await?;
        if !writable || !self.team_pulled(scope).await? {
            return Ok(());
        }
        let connections = self.team_connections(scope).await?;
        let live = self.live_envelopes(scope).await?;
        let asked = self.asked_in(scope).await?;
        let mut back = Vec::new();
        let mut refused = Vec::new();
        for password in local
            .left_passwords
            .iter()
            .filter(|password| password.refused.is_none())
        {
            let connection = &password.connection;
            if connections.is_here(connection) {
                if unchanged(password, &live) {
                    back.push(password.clone());
                } else {
                    refused.push((password.clone(), TeamLibraryError::ItemDiffers));
                }
                continue;
            }
            let comes = connections.team_has(connection)
                || local.imports.iter().any(|edit| same_connection(edit, connection))
                || asked.contains(&(TeamLibraryKind::Connection, connection.to_lowercase()));
            if !comes {
                refused.push((password.clone(), TeamLibraryError::ItemGone));
            }
        }
        if back.is_empty() && refused.is_empty() {
            return Ok(());
        }
        let written: Vec<String> = back.iter().map(|password| password.connection.clone()).collect();
        let envelopes: Vec<TeamLibraryEnvelope> = back
            .iter()
            .flat_map(|password| &password.envelopes)
            .map(|envelope| TeamLibraryEnvelope {
                id: envelope.id.clone(),
                fields: envelope.fields.clone(),
            })
            .collect();
        let team = scope.wire();
        self.team_commit_check()?;
        self.store_write(move |store| {
            let set: Vec<String> = envelopes.iter().map(|envelope| envelope.id.clone()).collect();
            let save = TeamLibrarySave {
                envelopes,
                ..TeamLibrarySave::default()
            };
            store.save_blocking(&team, save, |local| {
                local.set_envelopes.retain(|id| !set.contains(id));
                local.set_envelopes.extend(set);
                local.left_passwords.retain(|held| !back.contains(held));
                for (password, error) in refused {
                    if let Some(held) = local.left_passwords.iter_mut().find(|held| **held == password) {
                        held.refused = Some(error.code().to_owned());
                    }
                }
            })
        })
        .await?;
        if !written.is_empty() {
            // An envelope goes up with the pass its connection asks for.
            self.journal.changed(&[JournalEntry {
                kind: Kind::LibraryConnection,
                written,
                deleted: Vec::new(),
            }]);
        }
        self.refresh_counts().await;
        Ok(())
    }
}
