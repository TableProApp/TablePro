// How a team password still to go up settles once its connection's place or the team's password changed (0152,
// Writing). While a review holds back where the connection goes, or the person refused it, the password stays here with
// the connection as this device has it. Then the last value both sides had tells what the person typed from what a save
// only sealed again. One is sealed for no other place than the store's copy names and the team's copy will.

use std::collections::{HashMap, HashSet};

use secrecy::ExposeSecret;
use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_keys::envelope::EnvelopeId;
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{
    TeamLibraryAgreed, TeamLibraryEnvelope, TeamLibraryKind, TeamLibraryLeft, TeamLibraryLocal, TeamLibraryRestored,
    TeamLibrarySave,
};

use super::super::{ServiceSync, begin};
use super::envelope_life::{cleared_before, last_of, removed_at};
use super::plan::Planned;
use super::secrets::{EnvelopeWrites, applies, connection_of};
use crate::adapters::approval;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::key_flows::OpenedEnvelope;
use crate::api::team_library::UnsentState;
use crate::api::transport::{DeletedReason, PulledRecord};
use crate::engine::{Pending, PendingOp};

// A connection as the store has it, and with every value a review still holds back in it.
pub(super) struct Placed {
    id: String,
    pub(super) here: Value,
    asked: Value,
}

impl Placed {
    pub(super) fn place(&self, kind: &SecretKind) -> Value {
        destination(Kind::LibraryConnection, kind, &self.here)
    }

    pub(super) fn waits(&self, kind: &SecretKind) -> bool {
        self.place(kind) != destination(Kind::LibraryConnection, kind, &self.asked)
            || applies(kind, &self.here) != applies(kind, &self.asked)
    }
}

pub(super) fn placed<'a>(connections: &'a [Placed], id: &str) -> Option<&'a Placed> {
    connections
        .iter()
        .find(|connection| library_ids_match(&connection.id, id))
}

pub(in crate::service) struct UnsentPassword {
    pub(in crate::service) connection: String,
    pub(super) envelopes: Vec<String>,
}

// The value both sides last had of envelope `id`, None when the team's is still it. A copy from before a removal says it
// too, once the team has a password again.
fn agreed_of<'a>(local: &'a TeamLibraryLocal, id: &str, theirs: Option<&Value>) -> Option<Option<&'a Value>> {
    let agreed = local.agreed_envelopes.iter().find(|agreed| agreed.id == id);
    let kept = local
        .kept_envelopes
        .iter()
        .find(|kept| kept.id == id && theirs.is_some());
    agreed
        .map(|agreed| agreed.fields.as_ref())
        .or(kept.map(|kept| Some(&kept.fields)))
}

// A save that moved the connection and named no password left this envelope for the old place, or password sync went off
// while the team had it so. No one typed it for another.
fn left_behind(local: &TeamLibraryLocal, id: &str, mine: &OpenedEnvelope) -> bool {
    let left = local.left_envelopes.iter().find(|left| left.id == id);
    left.is_some_and(|left| left.place.as_ref().is_none_or(|place| *place == mine.dest))
}

fn same(one: &OpenedEnvelope, other: &OpenedEnvelope) -> bool {
    one.secret.expose_secret() == other.secret.expose_secret()
}

// The last value both sides had, which the team has replaced or cleared since: sent, it would undo the teammate's.
fn outdated(mine: &OpenedEnvelope, theirs: Option<&OpenedEnvelope>, agreed: &OpenedEnvelope) -> bool {
    same(agreed, mine) && theirs.is_none_or(|theirs| !same(theirs, mine))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    // Mine goes up, or waits, as it is sealed.
    AsItIs,
    MineSealedAgain,
    Theirs,
    TheirsSealedAgain,
}

// The value both sides last had.
#[derive(Debug, Clone, Copy)]
enum Agreed<'a> {
    // The team's is still it.
    Theirs,
    NoPassword,
    // One that does not open here: nothing says the person typed theirs.
    Unread,
    Was(&'a OpenedEnvelope),
}

impl Agreed<'_> {
    fn is(self, secret: &OpenedEnvelope) -> bool {
        matches!(self, Self::Was(agreed) if same(agreed, secret))
    }
}

// `place` is where the connection goes here and in the team alike, and None while the two differ for another reason than
// a review, or the person moved it without the password; then nothing is sealed.
fn settle(
    mine: &OpenedEnvelope,
    theirs: Option<&OpenedEnvelope>,
    agreed: Agreed<'_>,
    team_place: &Value,
    place: Option<&Value>,
) -> Settled {
    let mine_fits = mine.dest == *team_place;
    let Some(theirs) = theirs else {
        // The team cleared the password this one only sealed again.
        return if agreed.is(mine) {
            Settled::Theirs
        } else if mine_fits || place.is_none() {
            Settled::AsItIs
        } else {
            Settled::MineSealedAgain
        };
    };
    let theirs_fits = theirs.dest == *team_place;
    let differ = !same(mine, theirs);
    if differ && agreed.is(mine) {
        return match (theirs_fits, place) {
            (true, _) => Settled::Theirs,
            (false, Some(_)) => Settled::TheirsSealedAgain,
            (false, None) => Settled::AsItIs,
        };
    }
    if mine_fits {
        return Settled::AsItIs;
    }
    let only_moved = differ && (matches!(agreed, Agreed::Theirs) || agreed.is(theirs));
    match place {
        Some(_) if only_moved => Settled::MineSealedAgain,
        _ if theirs_fits => Settled::Theirs,
        // Neither was sealed for it. The person's goes up, as over a teammate's at one place.
        Some(_) if differ && !matches!(agreed, Agreed::Unread) => Settled::MineSealedAgain,
        Some(_) => Settled::TheirsSealedAgain,
        None => Settled::AsItIs,
    }
}

// What an envelope still to go up meets once no review holds its connection's place back.
struct Sides<'a> {
    here: Value,
    // Where the team's copy goes, with this device's own edit still to go up in it.
    team_place: Value,
    local: &'a TeamLibraryLocal,
    theirs: Option<&'a Value>,
    // None when the team's is still what both sides had, and Some(None) when they had no password.
    agreed: Option<Option<&'a Value>>,
    // A question about the connection is open.
    asked: bool,
}

enum Outcome {
    Stays,
    Theirs,
    Sealed(TeamLibraryEnvelope),
    // The team's password sealed again: from now on it is the one both sides had.
    TheirsSealed(TeamLibraryEnvelope),
}

impl ServiceSync {
    pub(super) async fn placed_connections(&self, scope: ScopeName) -> Result<Vec<Placed>, SyncError> {
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let kind = KindName::of(Kind::LibraryConnection);
        Ok(self
            .team_items(scope)
            .await?
            .into_iter()
            .filter(|item| item.kind == TeamLibraryKind::Connection)
            .map(|item| Placed {
                asked: held.with_held_back(&kind, &item.id, &item.fields),
                id: item.id,
                here: item.fields,
            })
            .collect())
    }

    // The envelopes here the team does not have as they are.
    pub(super) async fn unsent_envelopes(&self, scope: ScopeName) -> Result<Vec<TeamLibraryEnvelope>, SyncError> {
        let mut held = self.team_envelopes(scope).await?;
        if !held.is_empty() {
            let live = self.live_envelopes(scope).await?;
            held.retain(|envelope| live.get(&envelope.id) != Some(&envelope.fields));
        }
        Ok(held)
    }

    // The connections here with a password this device set or cleared and the team does not have so yet. One a policy
    // took from the team is no save (0051), nor is the team's own sealed again for a move, unless the person set it.
    pub(in crate::service) async fn unsent_passwords(
        &self,
        scope: ScopeName,
    ) -> Result<Vec<UnsentPassword>, SyncError> {
        if self.readable().is_err() {
            return Ok(Vec::new());
        }
        let connections = self.team_connections(scope).await?;
        let taken = self.taken_by_policy(scope).await?;
        let local = self.team_local(scope).await?;
        let mut envelopes: Vec<String> = self
            .unsent_envelopes(scope)
            .await?
            .into_iter()
            .map(|held| held.id)
            .collect();
        envelopes.retain(|id| {
            local.set_envelopes.contains(id)
                || !(taken.contains(id) || local.agreed_envelopes.iter().any(|agreed| agreed.id == *id))
        });
        if self.categories().syncs(Kind::SecretEnvelope) {
            let here: HashSet<String> = self
                .team_envelopes(scope)
                .await?
                .into_iter()
                .map(|held| held.id)
                .collect();
            let skipped = self.skipped(scope).await?;
            let waiting = skipped.get(&KindName::of(Kind::SecretEnvelope));
            envelopes.extend(self.live_envelopes(scope).await?.into_keys().filter(|id| {
                !here.contains(id)
                    && waiting.is_none_or(|waiting| !waiting.contains(id))
                    && connection_of(id).is_some_and(|(connection, _)| connections.in_team(connection))
            }));
        }
        let mut out: Vec<UnsentPassword> = Vec::new();
        for id in envelopes {
            let Some((connection, _)) = connection_of(&id).filter(|(connection, _)| connections.is_here(connection))
            else {
                continue;
            };
            match out
                .iter_mut()
                .find(|held| library_ids_match(&held.connection, connection))
            {
                Some(held) => held.envelopes.push(id),
                None => out.push(UnsentPassword {
                    connection: connection.to_owned(),
                    envelopes: vec![id],
                }),
            }
        }
        Ok(out)
    }

    pub(super) async fn open_here(
        &self,
        team: TeamId,
        id: &str,
        fields: &Value,
    ) -> Result<Option<OpenedEnvelope>, SyncError> {
        let Ok(id) = EnvelopeId::parse(id) else {
            return Ok(None);
        };
        self.check_stop()?;
        match self.keys.open_held_team_envelope(team, id, fields.clone()).await {
            Ok(opened) => Ok(Some(opened)),
            // A store that does not answer says nothing of the envelope.
            Err(
                error @ (SyncError::State(_)
                | SyncError::DeviceStore(_)
                | SyncError::Adapter(_)
                | SyncError::Transport(_)
                | SyncError::Cancelled),
            ) => Err(error),
            Err(error) => {
                tracing::debug!(code = error.code(), "a team envelope did not open to settle");
                Ok(None)
            }
        }
    }

    // The envelopes a push leaves here: those of a connection whose place a review holds back or that uses no such
    // secret, any sealed for a place its connection does not have, which would leave everyone with a password that opens
    // nowhere, and one older than the team's, which waits when this device could not seal the team's in its place.
    pub(in crate::service) async fn envelopes_out_of_place(
        &self,
        scope: ScopeName,
    ) -> Result<HashSet<String>, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(HashSet::new());
        };
        if self.readable().is_err() {
            return Ok(HashSet::new());
        }
        let unsent = self.unsent_envelopes(scope).await?;
        if unsent.is_empty() {
            return Ok(HashSet::new());
        }
        let connections = self.placed_connections(scope).await?;
        let live = self.live_envelopes(scope).await?;
        let local = self.team_local(scope).await?;
        let off = self.taken_by_policy(scope).await?;
        let mut out = HashSet::new();
        for envelope in unsent {
            let Some((connection, kind)) = connection_of(&envelope.id) else {
                continue;
            };
            let Some(placed) = placed(&connections, connection) else {
                continue;
            };
            if placed.waits(&kind) || !applies(&kind, &placed.here) {
                out.insert(envelope.id);
                continue;
            }
            let Some(mine) = self.open_here(team, &envelope.id, &envelope.fields).await? else {
                continue;
            };
            let theirs = live.get(&envelope.id);
            let stays = mine.dest != placed.place(&kind)
                || match agreed_of(&local, &envelope.id, theirs)
                    .flatten()
                    .filter(|_| !off.contains(&envelope.id))
                {
                    Some(agreed) => self.is_outdated(team, &envelope.id, &mine, theirs, agreed).await?,
                    None => false,
                };
            if stays {
                out.insert(envelope.id);
            }
        }
        Ok(out)
    }

    // By lowercase id, as `library_ids_match` compares them.
    pub(in crate::service) async fn connections_with_waiting_passwords(
        &self,
        scope: ScopeName,
    ) -> Result<HashSet<String>, SyncError> {
        let stay = self.envelopes_out_of_place(scope).await?;
        let mut unsent = self.unsent_envelopes(scope).await?;
        unsent.retain(|envelope| !stay.contains(&envelope.id));
        Ok(unsent
            .iter()
            .filter_map(|envelope| connection_of(&envelope.id))
            .map(|(connection, _)| connection.to_lowercase())
            .collect())
    }

    async fn is_outdated(
        &self,
        team: TeamId,
        id: &str,
        mine: &OpenedEnvelope,
        theirs: Option<&Value>,
        agreed: &Value,
    ) -> Result<bool, SyncError> {
        let Some(agreed) = self.open_here(team, id, agreed).await? else {
            return Ok(false);
        };
        let theirs = match theirs {
            Some(theirs) => self.open_here(team, id, theirs).await?,
            None => None,
        };
        Ok(outdated(mine, theirs.as_ref(), &agreed))
    }

    // Before every push, and once the person answered a review, for `only` that connection. A password from before the
    // account lost the team has its own rule (0167).
    pub(in crate::service) async fn settle_unsent_envelopes(
        &self,
        scope: ScopeName,
        only: Option<&str>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if self.readable().is_err() {
            return Ok(());
        }
        let mut unsent = self.unsent_envelopes(scope).await?;
        unsent.retain(|envelope| {
            connection_of(&envelope.id)
                .is_some_and(|(connection, _)| only.is_none_or(|only| library_ids_match(only, connection)))
        });
        let local = self.team_local(scope).await?;
        unsent.retain(|envelope| {
            let mut left = local.left_passwords.iter().flat_map(|password| &password.envelopes);
            !left.any(|left| left.id == envelope.id && left.fields == envelope.fields)
        });
        if unsent.is_empty() {
            return Ok(());
        }
        let live = self.live_envelopes(scope).await?;
        let connections = self.placed_connections(scope).await?;
        let known = self.team_connections(scope).await?;
        let edits = self.team_diff(scope).await?;
        let bases = self.bases_in(scope, Kind::LibraryConnection).await?;
        let off = self.taken_by_policy(scope).await?;
        let mut puts = Vec::new();
        let mut reverting = HashSet::new();
        let mut taken = Vec::new();
        for envelope in unsent {
            let Some((connection, kind)) = connection_of(&envelope.id) else {
                continue;
            };
            let Some(placed) = placed(&connections, connection) else {
                continue;
            };
            let edit = edits.iter().find(|edit| {
                edit.kind == TeamLibraryKind::Connection && library_ids_match(&edit.key.record_id, connection)
            });
            let asked = edit.is_some_and(|edit| edit.state == UnsentState::Conflict);
            let pulled = bases
                .iter()
                .find(|base| base.deleted.is_none() && library_ids_match(&base.key.record_id, connection))
                .and_then(|base| base.fields.as_ref());
            let team_fields = edit.map_or(pulled, |edit| edit.fields.as_ref());
            let theirs = live.get(&envelope.id);
            // With none of the team's, only a connection the team has says where the password goes.
            if theirs.is_none() && !known.in_team(connection) && !(asked && known.team_has(connection)) {
                continue;
            }
            let agreed = agreed_of(&local, &envelope.id, theirs);
            let here = placed.place(&kind);
            if placed.waits(&kind) {
                if applies(&kind, &placed.here) {
                    puts.extend(
                        self.kept_open_here(team, &envelope, here, &local, agreed.unwrap_or(theirs))
                            .await?,
                    );
                }
                continue;
            }
            // Under a question its envelopes wait for the answer, and a review can move the connection before it.
            let team_fields = if asked { Some(&placed.here) } else { team_fields };
            let Some(team_fields) = team_fields else { continue };
            // The tunnel it was for is off on both sides.
            if !applies(&kind, &placed.here) && !applies(&kind, team_fields) {
                reverting.insert(envelope.id);
                continue;
            }
            // A policy's deletion is no clear (0051), so the copy here stays.
            let agreed = agreed.filter(|_| !off.contains(&envelope.id));
            let sides = Sides {
                team_place: destination(Kind::LibraryConnection, &kind, team_fields),
                local: &local,
                here,
                theirs,
                agreed,
                asked,
            };
            match self.settled(team, &envelope, sides).await? {
                Outcome::Stays => {}
                Outcome::Theirs => {
                    reverting.insert(envelope.id);
                }
                Outcome::Sealed(sealed) => puts.push(sealed),
                Outcome::TheirsSealed(sealed) => {
                    taken.push(TeamLibraryAgreed {
                        id: sealed.id.clone(),
                        fields: theirs.cloned(),
                    });
                    puts.push(sealed);
                }
            }
        }
        self.write_settled(scope, puts, reverting, taken).await
    }

    // What a save leaves for the old place, written with it: each envelope here of a connection it moves and seals no
    // secret for, as when it names none or this device cannot seal now. No later pass sends one to the new place. The
    // team's own counts too: a connection that comes back over a half sent removal sends it again. So does one a restore
    // puts back over a move this device did not take: the team's password was typed for the place that move went to.
    pub(super) async fn leave_behind(
        &self,
        scope: ScopeName,
        planned: &[Planned],
        restored: &[TeamLibraryRestored],
        writes: &mut EnvelopeWrites,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        let before = self.team_items(scope).await?;
        for envelope in self.team_envelopes(scope).await? {
            if writes.removes.contains(&envelope.id) || writes.puts.iter().any(|put| put.id == envelope.id) {
                continue;
            }
            let Some((connection, secret)) = connection_of(&envelope.id) else {
                continue;
            };
            let moved = planned.iter().find_map(|planned| match planned {
                Planned::Put { kind, id, fields, .. } | Planned::Ask { kind, id, fields, .. }
                    if *kind == TeamLibraryKind::Connection && library_ids_match(id, connection) =>
                {
                    Some(destination(Kind::LibraryConnection, &secret, fields))
                }
                _ => None,
            });
            let Some(moved) = moved else { continue };
            let stood = before
                .iter()
                .find(|item| item.kind == TeamLibraryKind::Connection && library_ids_match(&item.id, connection))
                .map(|item| destination(Kind::LibraryConnection, &secret, &item.fields));
            let put_back = restored.iter().any(|restored| {
                restored.answers
                    && restored.kind == TeamLibraryKind::Connection
                    && library_ids_match(&restored.id, connection)
            });
            if stood.as_ref() == Some(&moved) && !put_back {
                continue;
            }
            let opened = self
                .open_here(team, &envelope.id, &envelope.fields)
                .await
                .ok()
                .flatten();
            let place = opened.map(|opened| opened.dest);
            if place.as_ref() == Some(&moved) && !put_back {
                writes.back.push(envelope.id);
            } else {
                writes.left.push(TeamLibraryLeft { id: envelope.id, place });
            }
        }
        Ok(())
    }

    // Before a page settles that turns password sync off: what this device has as the team had it goes up again once it is
    // on, and only for the place it was sealed for. No one typed it for another since.
    pub(super) async fn keep_places(&self, scope: ScopeName, records: &[PulledRecord]) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        let off: HashSet<&str> = records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::SecretEnvelope))
            .filter(|record| record.deleted == Some(DeletedReason::Policy))
            .map(|record| record.record_id.as_str())
            .collect();
        if off.is_empty() || self.readable().is_err() {
            return Ok(());
        }
        let live = self.live_envelopes(scope).await?;
        let mut left = Vec::new();
        for envelope in self.team_envelopes(scope).await? {
            if !off.contains(envelope.id.as_str()) || live.get(&envelope.id) != Some(&envelope.fields) {
                continue;
            }
            let opened = self
                .open_here(team, &envelope.id, &envelope.fields)
                .await
                .ok()
                .flatten();
            left.push(TeamLibraryLeft {
                id: envelope.id,
                place: opened.map(|opened| opened.dest),
            });
        }
        if left.is_empty() {
            return Ok(());
        }
        self.update_local(scope, move |local| {
            local
                .left_envelopes
                .retain(|held| !left.iter().any(|left| left.id == held.id));
            local.set_envelopes.retain(|id| !left.iter().any(|left| left.id == *id));
            local.left_envelopes.extend(left);
        })
        .await
    }

    pub(super) async fn taken_by_policy(&self, scope: ScopeName) -> Result<HashSet<String>, SyncError> {
        Ok(self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted == Some(DeletedReason::Policy))
            .map(|base| base.key.record_id)
            .collect())
    }

    async fn write_settled(
        &self,
        scope: ScopeName,
        puts: Vec<TeamLibraryEnvelope>,
        reverting: HashSet<String>,
        taken: Vec<TeamLibraryAgreed>,
    ) -> Result<(), SyncError> {
        if !reverting.is_empty() {
            self.revert_envelopes(scope, Some(&reverting), None).await?;
        }
        if puts.is_empty() {
            return Ok(());
        }
        let team = scope.wire();
        let save = TeamLibrarySave {
            envelopes: puts,
            ..TeamLibrarySave::default()
        };
        self.team_commit_check()?;
        // In one write: a taken password with the older agreed one beside it would read as one the person typed.
        self.store_write(move |store| {
            store.save_blocking(&team, save, |local| {
                local
                    .agreed_envelopes
                    .retain(|agreed| !taken.iter().any(|taken| taken.id == agreed.id));
                local
                    .set_envelopes
                    .retain(|id| !taken.iter().any(|taken| taken.id == *id));
                // Under an open question the copy that tells the team's password from the person's is this one now.
                for kept in &mut local.kept_envelopes {
                    let taken = taken.iter().find(|taken| taken.id == kept.id);
                    if let Some(fields) = taken.and_then(|taken| taken.fields.as_ref()) {
                        kept.fields = fields.clone();
                    }
                }
                local.agreed_envelopes.extend(taken);
            })
        })
        .await
    }

    // While a review holds the place back: the envelope sealed for where the connection goes here, when the person typed
    // its password and an answer to one of several values moved the connection. None leaves it as it is.
    async fn kept_open_here(
        &self,
        team: TeamId,
        envelope: &TeamLibraryEnvelope,
        here: Value,
        local: &TeamLibraryLocal,
        agreed: Option<&Value>,
    ) -> Result<Option<TeamLibraryEnvelope>, SyncError> {
        let Some(mine) = self.open_here(team, &envelope.id, &envelope.fields).await? else {
            return Ok(None);
        };
        if mine.dest == here || left_behind(local, &envelope.id, &mine) {
            return Ok(None);
        }
        if let Some(agreed) = agreed {
            let agreed = self.open_here(team, &envelope.id, agreed).await?;
            if agreed.is_none_or(|agreed| same(&agreed, &mine)) {
                return Ok(None);
            }
        }
        self.sealed_again(team, &envelope.id, mine, here).await
    }

    async fn settled(
        &self,
        team: TeamId,
        envelope: &TeamLibraryEnvelope,
        sides: Sides<'_>,
    ) -> Result<Outcome, SyncError> {
        let theirs = match sides.theirs {
            Some(fields) => self.open_here(team, &envelope.id, fields).await?,
            None => None,
        };
        let theirs_or_stays = |takes: bool| if takes { Outcome::Theirs } else { Outcome::Stays };
        let Some(mine) = self.open_here(team, &envelope.id, &envelope.fields).await? else {
            return Ok(theirs_or_stays(
                !sides.asked && theirs.is_some_and(|theirs| theirs.dest == sides.team_place),
            ));
        };
        if sides.asked && mine.dest == sides.here {
            return Ok(Outcome::Stays);
        }
        // Theirs is there and does not open: nothing tells the two apart.
        if sides.theirs.is_some() && theirs.is_none() {
            return Ok(Outcome::Stays);
        }
        let agreed = match sides.agreed {
            Some(Some(fields)) => Some(self.open_here(team, &envelope.id, fields).await?),
            _ => None,
        };
        let agreed = match (sides.agreed, &agreed) {
            (None, _) => Agreed::Theirs,
            (Some(None), _) => Agreed::NoPassword,
            (_, Some(Some(agreed))) => Agreed::Was(agreed),
            _ => Agreed::Unread,
        };
        let place =
            (sides.here == sides.team_place && !left_behind(sides.local, &envelope.id, &mine)).then_some(&sides.here);
        let settled = settle(&mine, theirs.as_ref(), agreed, &sides.team_place, place);
        Ok(match (settled, theirs) {
            (Settled::Theirs, _) => Outcome::Theirs,
            (Settled::MineSealedAgain, _) => {
                let sealed = self.sealed_again(team, &envelope.id, mine, sides.here).await?;
                sealed.map_or(Outcome::Stays, Outcome::Sealed)
            }
            (Settled::TheirsSealedAgain, Some(theirs)) => {
                let sealed = self.sealed_again(team, &envelope.id, theirs, sides.here).await?;
                sealed.map_or(Outcome::Stays, Outcome::TheirsSealed)
            }
            (Settled::AsItIs | Settled::TheirsSealedAgain, _) => Outcome::Stays,
        })
    }

    // The secret sealed for `place`, or None while this device cannot seal it.
    async fn sealed_again(
        &self,
        team: TeamId,
        id: &str,
        opened: OpenedEnvelope,
        place: Value,
    ) -> Result<Option<TeamLibraryEnvelope>, SyncError> {
        let Ok(envelope) = EnvelopeId::parse(id) else {
            return Ok(None);
        };
        self.check_stop()?;
        Ok(self
            .keys
            .seal_team_envelope(team, envelope, opened.secret, place, Some(opened.since))
            .await
            .map_err(|error| tracing::debug!(code = error.code(), "a team password waits for keys that seal it"))
            .ok()
            .map(|fields| TeamLibraryEnvelope {
                id: id.to_owned(),
                fields,
            }))
    }

    // The answer to a review changed where a connection goes here. One this device cannot settle now waits for the next
    // pass, and the answer stands.
    pub(in crate::service) async fn team_decided(&self, key: &RecordKey) {
        if key.kind != KindName::of(Kind::LibraryConnection) || !self.has_team_library() {
            return;
        }
        if let Err(error) = self.settle_unsent_envelopes(key.scope, Some(&key.record_id)).await {
            tracing::warn!(
                code = error.code(),
                "a team password waits for the next pass after a review"
            );
        }
    }

    fn wrote(&self, record: &PulledRecord) -> bool {
        let device = record.service.as_ref().and_then(|meta| meta.updated_device.as_ref());
        device.is_some_and(|device| self.keys.is_this_device(device))
    }

    // Before a page removes a connection: an envelope here that is still the last value both sides had, and that the team
    // cleared or replaced before the removal, is no password the person typed. The team's last one takes its place, for
    // where the person keeps the connection, or none does.
    pub(super) async fn give_up_untyped(
        &self,
        scope: ScopeName,
        records: &[PulledRecord],
        lost: &HashSet<String>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if self.readable().is_err() {
            return Ok(());
        }
        let unsent = self.unsent_envelopes(scope).await?;
        if unsent.is_empty() {
            return Ok(());
        }
        let bases = self.bases_in(scope, Kind::LibraryConnection).await?;
        let live = self.live_envelopes(scope).await?;
        let agreed = self.team_local(scope).await?.agreed_envelopes;
        let mut writes = EnvelopeWrites::default();
        let mut taken = Vec::new();
        for envelope in unsent {
            let Some((connection, _)) = connection_of(&envelope.id) else {
                continue;
            };
            let Some(removal) = removed_at(&bases, records, connection) else {
                continue;
            };
            let had = live.get(&envelope.id);
            let agreed = agreed.iter().find(|agreed| agreed.id == envelope.id);
            let Some(last) = agreed.map_or(had, |agreed| agreed.fields.as_ref()) else {
                continue;
            };
            let pulled = last_of(records, Kind::SecretEnvelope, &envelope.id).filter(|_| !lost.contains(&envelope.id));
            // What waits here was typed after the write it tells of.
            if pulled.is_some_and(|record| self.wrote(record)) {
                continue;
            }
            let now = match pulled {
                Some(record) if record.deleted.is_none() => record.fields.as_ref(),
                Some(record) if cleared_before(record, removal) => None,
                _ => had,
            };
            if now == Some(last) {
                continue;
            }
            let (Some(mine), Some(last), Ok(id)) = (
                self.open_here(team, &envelope.id, &envelope.fields).await?,
                self.open_here(team, &envelope.id, last).await?,
                EnvelopeId::parse(&envelope.id),
            ) else {
                continue;
            };
            if !same(&mine, &last) {
                continue;
            }
            match now {
                Some(now) => {
                    writes.puts.push(TeamLibraryEnvelope {
                        fields: self.sealed_for(team, id, now, mine.dest).await?,
                        id: envelope.id.clone(),
                    });
                    taken.push(TeamLibraryAgreed {
                        id: envelope.id,
                        fields: Some(now.clone()),
                    });
                }
                None => writes.removes.push(envelope.id),
            }
        }
        // The copy an earlier page kept for the open question moves with it.
        self.write_settled(scope, std::mem::take(&mut writes.puts), HashSet::new(), taken)
            .await?;
        self.write_envelopes(scope, &writes, None).await
    }

    // Before a page settles: the team's envelope it replaces or clears while another waits here is the last value both
    // sides had, and none is when it brings the first. That stands until this device's went up, also when only this page
    // tells that it did, or the connection is removed, whose question has its own copy.
    pub(super) async fn keep_agreed(
        &self,
        scope: ScopeName,
        records: &[PulledRecord],
        lost: &HashSet<String>,
    ) -> Result<(), SyncError> {
        if self.readable().is_err() {
            return Ok(());
        }
        let mut agreed = self.team_local(scope).await?.agreed_envelopes;
        let before = agreed.clone();
        let unsent = self.unsent_envelopes(scope).await?;
        agreed.retain(|agreed| unsent.iter().any(|envelope| envelope.id == agreed.id));
        let gone: Vec<&str> = records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::LibraryConnection) && record.deleted.is_some())
            .map(|record| record.record_id.as_str())
            .collect();
        let removed = |id: &str| {
            connection_of(id).is_none_or(|(connection, _)| gone.iter().any(|gone| library_ids_match(gone, connection)))
        };
        agreed.retain(|agreed| !removed(&agreed.id));
        // A policy's deletion clears nothing here (0051).
        let pulled: HashMap<&str, &PulledRecord> = records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::SecretEnvelope))
            .filter(|record| matches!(record.deleted, None | Some(DeletedReason::User)))
            .filter(|record| !lost.contains(&record.record_id))
            .map(|record| (record.record_id.as_str(), record))
            .collect();
        if !pulled.is_empty() {
            let known = self.team_connections(scope).await?;
            let live = self.live_envelopes(scope).await?;
            let kept = self.team_local(scope).await?.kept_envelopes;
            for TeamLibraryEnvelope { id, .. } in unsent {
                let Some(record) = pulled.get(id.as_str()) else {
                    continue;
                };
                let had = live.get(&id);
                let has = record.fields.as_ref().filter(|_| record.deleted.is_none());
                let in_team = connection_of(&id).is_some_and(|(connection, _)| known.team_has(connection));
                if had == has || !in_team || removed(&id) {
                    continue;
                }
                // A copy from before a removal says itself what the team had.
                let had = had.or_else(|| kept.iter().find(|kept| kept.id == id).map(|kept| &kept.fields));
                if self.wrote(record) {
                    agreed.retain(|agreed| agreed.id != id);
                } else if !agreed.iter().any(|agreed| agreed.id == id) {
                    let fields = had.cloned();
                    agreed.push(TeamLibraryAgreed { id, fields });
                }
            }
        }
        if agreed == before {
            return Ok(());
        }
        self.update_local(scope, move |local| local.agreed_envelopes = agreed)
            .await
    }

    // After a push: what this device sent and the team took is the last value both sides have now.
    pub(in crate::service) async fn drop_agreed(&self, scope: ScopeName, sent: &[Pending]) -> Result<(), SyncError> {
        if self.readable().is_err() {
            return Ok(());
        }
        let local = self.team_local(scope).await?;
        if local.agreed_envelopes.is_empty() && local.kept_envelopes.is_empty() {
            return Ok(());
        }
        let waiting = self.unsent_envelopes(scope).await?;
        let landed: HashSet<String> = sent
            .iter()
            .filter(|pending| pending.key.kind.known() == Some(Kind::SecretEnvelope))
            .map(|pending| pending.key.record_id.clone())
            .filter(|id| !waiting.iter().any(|envelope| envelope.id == *id))
            .collect();
        if landed.is_empty() {
            return Ok(());
        }
        self.update_local(scope, move |local| {
            local.agreed_envelopes.retain(|agreed| !landed.contains(&agreed.id));
            local.kept_envelopes.retain(|copy| !landed.contains(&copy.id));
        })
        .await
    }

    // The envelopes of `pending` the team has no place for: their connection, or its move to the place they are sealed
    // for, was refused by the server and goes up no more. They wait until it takes one.
    pub(in crate::service) async fn drop_strays(
        &self,
        scope: ScopeName,
        pending: &mut Vec<Pending>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else { return Ok(()) };
        let write = |pending: &Pending| match (&pending.op, pending.key.kind.known()) {
            (PendingOp::Write { fields, .. }, Some(Kind::SecretEnvelope)) => Some(fields.clone()),
            _ => None,
        };
        if !pending.iter().any(|pending| write(pending).is_some()) || self.readable().is_err() {
            return Ok(());
        }
        let bases = self.bases_in(scope, Kind::LibraryConnection).await?;
        let mut strays = HashSet::new();
        for pending in pending.iter() {
            let id = &pending.key.record_id;
            let (Some(envelope), Some((connection, kind))) = (write(pending), connection_of(id)) else {
                continue;
            };
            let Some(theirs) = bases
                .iter()
                .find(|base| base.deleted.is_none() && library_ids_match(&base.key.record_id, connection))
            else {
                strays.insert(pending.key.clone());
                continue;
            };
            let Some(theirs) = &theirs.fields else { continue };
            let place = destination(Kind::LibraryConnection, &kind, theirs);
            let opened = self.open_here(team, id, &envelope).await?;
            if !applies(&kind, theirs) || opened.is_some_and(|opened| opened.dest != place) {
                strays.insert(pending.key.clone());
            }
        }
        pending.retain(|pending| !strays.contains(&pending.key));
        Ok(())
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing here"
)]
mod tests {
    use secrecy::SecretString;
    use serde_json::json;
    use tablepro_keys::encoding::Version;

    use super::*;

    fn sealed(secret: &str, port: u16) -> OpenedEnvelope {
        OpenedEnvelope {
            secret: SecretString::from(secret.to_owned()),
            dest: json!({ "port": port }),
            kv: Version::FIRST,
            since: Version::FIRST,
        }
    }

    #[test]
    fn an_older_password_is_outdated_until_the_team_has_it_again() {
        let [old, typed, new] = ["old", "typed", "new"].map(|secret| sealed(secret, 7000));

        assert!(outdated(&old, Some(&new), &old));
        assert!(outdated(&old, None, &old));
        assert!(!outdated(&old, Some(&sealed("old", 5432)), &old));
        assert!(!outdated(&typed, Some(&new), &old));
        assert!(!outdated(&typed, None, &old));
    }

    // The team's connection is at 7000. `differs` is a copy here that goes elsewhere with no review holding it.
    #[test]
    fn the_last_agreed_value_tells_what_the_person_typed() {
        use Settled::{AsItIs, MineSealedAgain, Theirs, TheirsSealedAgain};

        let typed = |port| Some(sealed("typed", port));
        let old = |port| Some(sealed("old", port));
        let new = |port| Some(sealed("new", port));
        let was = sealed("old", 5432);
        let was = Agreed::Was(&was);
        for (mine, theirs, agreed, settled, differs) in [
            // Only the teammate's move is new.
            (typed(5432), old(7000), Agreed::Theirs, MineSealedAgain, Theirs),
            (typed(5432), old(7000), was, MineSealedAgain, Theirs),
            (typed(5432), old(5432), Agreed::Theirs, MineSealedAgain, AsItIs),
            (typed(5432), None, Agreed::Theirs, MineSealedAgain, AsItIs),
            (typed(7000), old(5432), Agreed::Theirs, AsItIs, AsItIs),
            // The person typed nothing.
            (old(7000), new(5432), was, TheirsSealedAgain, AsItIs),
            (old(5432), new(7000), was, Theirs, Theirs),
            (old(7000), new(7000), was, Theirs, Theirs),
            // Nor when both sides have one value.
            (old(5432), old(7000), Agreed::Theirs, Theirs, Theirs),
            (old(5432), old(5432), Agreed::Theirs, TheirsSealedAgain, AsItIs),
            (old(7000), old(5432), Agreed::Theirs, AsItIs, AsItIs),
            // The teammate cleared it, and the person typed another or none.
            (old(5432), None, was, Theirs, Theirs),
            (old(7000), None, was, Theirs, Theirs),
            (typed(5432), None, was, MineSealedAgain, AsItIs),
            // Both typed one.
            (typed(5432), new(7000), was, Theirs, Theirs),
            (typed(7000), new(5432), was, AsItIs, AsItIs),
            (typed(5432), new(5432), was, MineSealedAgain, AsItIs),
            (typed(5432), new(5432), Agreed::NoPassword, MineSealedAgain, AsItIs),
            (typed(5432), new(5432), Agreed::Unread, TheirsSealedAgain, AsItIs),
            (typed(5432), new(7000), Agreed::NoPassword, Theirs, Theirs),
            (typed(7000), new(5432), Agreed::NoPassword, AsItIs, AsItIs),
            (typed(5432), new(7000), Agreed::Unread, Theirs, Theirs),
        ] {
            let mine = mine.unwrap();
            let place = json!({"port": 7000});
            let case = format!("{mine:?}, {theirs:?}, {agreed:?}");
            for (sealing, expected) in [(Some(&place), settled), (None, differs)] {
                assert_eq!(
                    settle(&mine, theirs.as_ref(), agreed, &place, sealing),
                    expected,
                    "{case}, sealing {sealing:?}"
                );
            }
        }
    }
}
