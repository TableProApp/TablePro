// What stays of a team the account lost: the edits and passwords this person made and the team never took (0167). The
// edits wait as `imports` do, outside the library and its diff, so nothing gone here ever reads as a deletion.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{
    TeamLibraryEnvelope, TeamLibraryImported, TeamLibraryKind, TeamLibraryLeavings, TeamLibraryLeftEnvelope,
    TeamLibraryLeftPassword, TeamLibrarySave,
};

use super::super::ServiceSync;
use super::super::scopes::kind_off;
use super::envelope_life::TeamConnections;
use super::placed::digest_of;
use super::secrets::{applies, connection_of};
use super::settling::{Placed, UnsentPassword, placed};
use super::unsent::{Unsent, name_of};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::state::BaseRow;
use crate::api::team_library::{TeamLibraryError, UnsentState};
use crate::engine::JournalEntry;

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

// Whether a left password may go up, by what the team has now.
#[derive(Debug, PartialEq, Eq)]
enum Goes {
    Now,
    Waits,
    No(TeamLibraryError),
}

// What the team has of the connections and passwords, as far as this device reads it.
struct Now {
    // Nothing tells yet: the team's items don't open here, or passwords are off.
    unknown: bool,
    connections: TeamConnections,
    placed: Vec<Placed>,
    // The connections with a left edit still to come back, by lowercase id.
    coming: HashSet<String>,
    live: HashMap<String, Value>,
    // Held here, or taken by a policy: what the team has isn't what the base says.
    unread: HashSet<String>,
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
            // One left before keeps the envelope it replaces.
            let known = passwords.iter().any(|held| {
                password.envelopes.iter().all(|envelope| {
                    held.envelopes
                        .iter()
                        .any(|held| held.id == envelope.id && held.fields == envelope.fields)
                })
            });
            if known {
                continue;
            }
            passwords.retain(|held| !library_ids_match(&held.connection, &password.connection));
            passwords.push(password);
        }
        Ok(TeamLibraryLeavings { edits, passwords })
    }

    // A save over a connection the team deleted asks first, so its password is here and the connection isn't.
    async fn passwords_asked(&self, scope: ScopeName) -> Result<Vec<UnsentPassword>, SyncError> {
        let set = self.team_local(scope).await?.set_envelopes;
        if set.is_empty() {
            return Ok(Vec::new());
        }
        let connections = self.team_connections(scope).await?;
        let mut out: Vec<UnsentPassword> = Vec::new();
        for envelope in self.team_envelopes(scope).await? {
            let Some((connection, _)) = connection_of(&envelope.id) else {
                continue;
            };
            if !set.contains(&envelope.id) || connections.is_here(connection) || !connections.is_open(connection) {
                continue;
            }
            match out.iter_mut().find(|held| held.connection == connection) {
                Some(held) => held.envelopes.push(envelope.id),
                None => out.push(UnsentPassword {
                    connection: connection.to_owned(),
                    envelopes: vec![envelope.id],
                }),
            }
        }
        Ok(out)
    }

    async fn left_passwords(&self, scope: ScopeName) -> Result<Vec<TeamLibraryLeftPassword>, SyncError> {
        let mut unsent = self.unsent_passwords(scope).await?;
        unsent.extend(self.passwords_asked(scope).await?);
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

    async fn team_now(&self, scope: ScopeName, imports: &[TeamLibraryImported]) -> Result<Now, SyncError> {
        let kind = Kind::SecretEnvelope;
        let off = self
            .scope_row(scope)
            .await?
            .is_none_or(|row| kind_off(row.policies, scope, kind));
        let mut unread = self.unopened_envelopes(scope).await?;
        unread.extend(self.taken_by_policy(scope).await?);
        Ok(Now {
            unknown: off || !self.categories().syncs(kind) || self.team_hidden(scope).await?,
            connections: self.team_connections(scope).await?,
            placed: self.placed_connections(scope).await?,
            coming: imports
                .iter()
                .filter(|edit| edit.kind == TeamLibraryKind::Connection)
                .map(|edit| edit.id.to_lowercase())
                .collect(),
            live: self.live_envelopes(scope).await?,
            unread,
        })
    }

    // The one rule for a left password: it goes up as it was sealed, over the envelope it replaces and for the place it
    // was typed for. It is asked after every pull and right before every push, and no answer is kept.
    async fn goes(&self, team: TeamId, password: &TeamLibraryLeftPassword, now: &Now) -> Result<Goes, SyncError> {
        let connection = &password.connection;
        let envelopes = &password.envelopes;
        if now.unknown
            || now.connections.is_open(connection)
            || envelopes.iter().any(|envelope| now.unread.contains(&envelope.id))
        {
            return Ok(Goes::Waits);
        }
        let coming = now.coming.contains(&connection.to_lowercase());
        let Some(placed) = placed(&now.placed, connection) else {
            let comes = coming || now.connections.is_here(connection) || now.connections.team_has(connection);
            return Ok(if comes {
                Goes::Waits
            } else {
                Goes::No(TeamLibraryError::ItemGone)
            });
        };
        let replaces =
            |envelope: &TeamLibraryLeftEnvelope| now.live.get(&envelope.id).map(digest_of) == envelope.base_digest;
        if !envelopes.iter().all(replaces) {
            return Ok(Goes::No(TeamLibraryError::ItemDiffers));
        }
        for envelope in envelopes {
            let Some((_, kind)) = connection_of(&envelope.id) else {
                return Ok(Goes::No(TeamLibraryError::ItemDiffers));
            };
            if placed.waits(&kind) {
                return Ok(Goes::Waits);
            }
            let Some(opened) = self.open_here(team, &envelope.id, &envelope.fields).await? else {
                return Ok(Goes::Waits);
            };
            if !applies(&kind, &placed.here) || opened.dest != placed.place(&kind) {
                return Ok(if coming {
                    Goes::Waits
                } else {
                    Goes::No(TeamLibraryError::ItemDiffers)
                });
            }
        }
        Ok(Goes::Now)
    }

    // A left password is in the library only while it may go up, and stays listed until the team took it.
    pub(super) async fn settle_left_passwords(&self, scope: ScopeName, writable: bool) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        let local = self.team_local(scope).await?;
        if local.left_passwords.is_empty() || (writable && !self.team_pulled(scope).await?) {
            return Ok(());
        }
        let now = self.team_now(scope, &local.imports).await?;
        let here = self.team_envelopes(scope).await?;
        let mut envelopes = Vec::new();
        let mut out = HashSet::new();
        let mut changed = Vec::new();
        let mut written = Vec::new();
        for before in local.left_passwords {
            let mut password = before.clone();
            password
                .envelopes
                .retain(|envelope| now.live.get(&envelope.id) != Some(&envelope.fields));
            if password.envelopes.is_empty() {
                changed.push((before, None));
                continue;
            }
            let goes = if writable {
                self.goes(team, &password, &now).await?
            } else {
                Goes::No(TeamLibraryError::NotWritable)
            };
            password.refused = match &goes {
                Goes::No(error) => Some(error.code().to_owned()),
                Goes::Now | Goes::Waits => None,
            };
            for left in &password.envelopes {
                let inside = here.iter().any(|held| held.id == left.id && held.fields == left.fields);
                if goes == Goes::Now && !inside {
                    envelopes.push(TeamLibraryEnvelope {
                        id: left.id.clone(),
                        fields: left.fields.clone(),
                    });
                    written.push(password.connection.clone());
                } else if goes != Goes::Now && inside {
                    out.insert(left.id.clone());
                }
            }
            if password != before {
                changed.push((before, Some(password)));
            }
        }
        if !out.is_empty() {
            self.revert_envelopes(scope, Some(&out), None).await?;
        }
        if envelopes.is_empty() && out.is_empty() && changed.is_empty() {
            return Ok(());
        }
        let team = scope.wire();
        self.team_commit_check()?;
        self.store_write(move |store| {
            let set: Vec<String> = envelopes.iter().map(|envelope| envelope.id.clone()).collect();
            let save = TeamLibrarySave {
                envelopes,
                ..TeamLibrarySave::default()
            };
            store.save_blocking(&team, save, |local| {
                local.set_envelopes.retain(|id| !set.contains(id) && !out.contains(id));
                local.set_envelopes.extend(set);
                for (before, after) in changed {
                    let Some(index) = local.left_passwords.iter().position(|held| *held == before) else {
                        continue;
                    };
                    match after {
                        Some(after) => local.left_passwords[index] = after,
                        None => {
                            local.left_passwords.remove(index);
                        }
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

// An envelope in the library sealed again under a newer key is still the one left.
pub(super) fn follow_reseal(
    passwords: &mut [TeamLibraryLeftPassword],
    before: &TeamLibraryEnvelope,
    after: &TeamLibraryEnvelope,
) {
    for envelope in passwords.iter_mut().flat_map(|password| &mut password.envelopes) {
        if envelope.id == before.id && envelope.fields == before.fields {
            envelope.fields = after.fields.clone();
        }
    }
}
