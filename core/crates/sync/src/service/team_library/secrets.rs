// A team connection's secrets as team envelopes (0056, Envelopes and history; 0079): sealed under the team key when a
// publish names them, kept sealed in the Team Library store beside the copy they belong to, sent and pulled as the
// engine sends and pulls any record, and opened to give the app a secret only for the destination the store's copy
// names then, otherwise only to compare, seal again or settle a copy this device writes. Nothing plaintext is written
// anywhere.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use secrecy::ExposeSecret;
use serde_json::Value;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_records::record_id::{library_ids_match, parse_envelope_id};
use tablepro_storage::{TeamLibraryEnvelope, TeamLibraryKind, TeamLibraryLeft, TeamLibrarySave};

use super::super::scopes::kind_off;
use super::super::{ServiceSync, begin};
use super::left::follow_reseal;
use super::plan::changes_secrets;
use super::publish::Writer;
use super::writes;
use crate::adapters::envelopes::team_envelope_of;
use crate::api::control::ConflictChoice;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, ScopeName};
use crate::api::key_flows::{HeldEnvelope, OpenedEnvelope};
use crate::api::scopes::Role;
use crate::api::state::{Row, RowKey, RowRange, Table};
use crate::api::team_library::{SecretsLeftOut, TeamSecret};
use crate::api::transport::RejectedCode;

// A connection a publish carries secrets for: the id the team stores it under, the fields it goes up with, the secrets
// it sets and the kinds an edit cleared, and the copy the team's library holds now, whose destination a kept secret
// must open for before it is sealed again for the published one.
pub(super) struct SecretTarget {
    pub(super) id: String,
    pub(super) fields: Value,
    pub(super) secrets: Vec<TeamSecret>,
    pub(super) cleared: Vec<SecretKind>,
    pub(super) held: Option<Value>,
    // The team deleted the connection, so the last copies of its secrets may be the ones kept beside the store.
    pub(super) against_deletion: bool,
}

// What takes the place of an envelope that is only a copy.
pub(super) enum InPlace {
    Theirs,
    // The team's value, for the destination this device's person chose.
    Sealed(Value),
}

// What one connection's publish writes of its envelopes, or why this device could not seal them.
enum TargetWrites {
    Writes {
        puts: Vec<TeamLibraryEnvelope>,
        removes: Vec<String>,
    },
    LeftOut(SecretsLeftOut),
}

// The team's copy of a secret against the value a publish seals.
enum Compared {
    // It opens to the same value: a seal of it carries its `since`, and one that also fits as written stays.
    Same(OpenedEnvelope),
    // It opens to another value, or there is none: a new value starts at the version written now.
    Other,
    // It does not open here, so it may hold this value, first sealed under any version up to its own: a seal carries the
    // first version, which lists more, never less.
    Unread,
}

// What a publish writes of the team's envelopes, and why it left its connections' secrets out, when it did.
#[derive(Debug, Default)]
pub(super) struct EnvelopeWrites {
    pub(super) puts: Vec<TeamLibraryEnvelope>,
    pub(super) removes: Vec<String>,
    // Those of a connection the publish removes, which stay in the store until the team took its deletion.
    pub(super) with_connection: Vec<String>,
    // Those the person set in this save, which no copy of the team's stands for.
    pub(super) set: Vec<String>,
    // Those the save leaves for the place they are sealed for, and those whose connection it brings back to theirs.
    pub(super) left: Vec<TeamLibraryLeft>,
    pub(super) back: Vec<String>,
    pub(super) left_out: Option<SecretsLeftOut>,
}

impl EnvelopeWrites {
    pub(super) fn is_empty(&self) -> bool {
        self.count() == 0
    }

    pub(super) fn count(&self) -> usize {
        self.puts.len() + self.removes.len() + self.with_connection.len()
    }
}

// The secrets a team connection's envelopes hold, as 0056 lists them.
pub(super) const TEAM_SECRETS: [SecretKind; 5] = [
    SecretKind::Password,
    SecretKind::SslKeyPassphrase,
    SecretKind::SshPassword,
    SecretKind::SshKeyPassphrase,
    SecretKind::SshTotpSecret,
];

// Whether the copy uses the secret at all: the SSH ones only through a tunnel that is on, and the TOTP secret only when
// it asks for a code. A key passphrase never: it opens a key file on the device that published, which a team copy does
// not name. A driver's own fields have no store here.
pub(super) fn applies(kind: &SecretKind, fields: &Value) -> bool {
    let ssh = fields
        .get("sshConfig")
        .filter(|ssh| ssh.get("enabled") == Some(&Value::Bool(true)));
    match kind {
        SecretKind::Password => true,
        SecretKind::SshPassword => ssh.is_some(),
        SecretKind::SslKeyPassphrase | SecretKind::SshKeyPassphrase => false,
        SecretKind::SshTotpSecret => ssh
            .and_then(|ssh| ssh.get("totpMode"))
            .and_then(Value::as_str)
            .is_some_and(|mode| mode != "none"),
        SecretKind::Plugin(_) | SecretKind::AiKey(_) => false,
    }
}

// The copies a connection's choice no longer needs: its own once Keep Mine or Keep Theirs settled it, and every one
// whose connection has no open conflict against a deletion left, as after a pull that ended it.
pub(super) fn drop_kept(kept: &mut Vec<TeamLibraryEnvelope>, still_kept: impl Fn(&str) -> bool) {
    kept.retain(|envelope| connection_of(&envelope.id).is_some_and(|(parent, _)| still_kept(parent)));
}

// The connection a held envelope belongs to and the secret it holds, for a team connection's envelope only.
fn parent_of(envelope: &TeamLibraryEnvelope) -> Option<(&str, SecretKind)> {
    connection_of(&envelope.id)
}

pub(super) fn connection_of(envelope: &str) -> Option<(&str, SecretKind)> {
    match parse_envelope_id(envelope) {
        Some((Kind::LibraryConnection, parent, kind)) => Some((parent, kind)),
        _ => None,
    }
}

fn belongs_to(envelope: &str, connection: &str) -> bool {
    connection_of(envelope).is_some_and(|(parent, _)| library_ids_match(parent, connection))
}

// Why a seal was refused, as the publish reports it; anything that is not about the keys fails the publish.
fn left_out(error: SyncError, role: Option<Role>) -> Result<SecretsLeftOut, SyncError> {
    match error {
        SyncError::Rejected {
            code: RejectedCode::RotationDue,
        } => Ok(SecretsLeftOut::RotationDue),
        SyncError::Rejected {
            code: RejectedCode::Role,
        } if role == Some(Role::Member) => Ok(SecretsLeftOut::Role),
        SyncError::Rejected {
            code: RejectedCode::Role,
        }
        | SyncError::NotAllowed { .. }
        | SyncError::Locked { .. }
        | SyncError::Keys(_)
        | SyncError::Unimplemented { .. } => Ok(SecretsLeftOut::NotConfirmed),
        error => Err(error),
    }
}

impl ServiceSync {
    // A license key's sign-in holds no account keys and writes no envelope, so no owner or admin can confirm it: its
    // sign-in is the reason (core ADR 0112).
    fn left_out(&self, error: SyncError, role: Option<Role>) -> Result<SecretsLeftOut, SyncError> {
        left_out(error, role).map(|reason| match reason {
            SecretsLeftOut::NotConfirmed if self.keys.license_key_sign_in() => {
                SecretsLeftOut::InteractiveSignInRequired
            }
            reason => reason,
        })
    }

    pub(in crate::service) async fn team_envelopes(
        &self,
        scope: ScopeName,
    ) -> Result<Vec<TeamLibraryEnvelope>, SyncError> {
        let team = scope.wire();
        let held = self.store_read(move |store| store.team_blocking(&team)).await?;
        Ok(held.map(|team| team.envelopes).unwrap_or_default())
    }

    // The team's envelopes as this device last took them.
    pub(super) async fn live_envelopes(&self, scope: ScopeName) -> Result<HashMap<String, Value>, SyncError> {
        Ok(self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted.is_none())
            .filter_map(|base| base.fields.map(|fields| (base.key.record_id, fields)))
            .collect())
    }

    // The team's envelopes this device can't open yet. One has no base, or an older one.
    pub(super) async fn unopened_envelopes(&self, scope: ScopeName) -> Result<HashSet<String>, SyncError> {
        let held = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?;
        Ok(held
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row)
                    if row.key.kind.known() == Some(Kind::SecretEnvelope) && row.record.deleted.is_none() =>
                {
                    Some(row.key.record_id)
                }
                _ => None,
            })
            .collect())
    }

    // "Credentials to rotate" for a team (0056, Teams, Old data): the keys judge each envelope by the copy the server
    // last gave this device and the one this store holds, so a value a removed member read stays listed once it is
    // sealed again under a later version, and until a new value or a removal of it reaches the team (0101).
    pub async fn credentials_to_rotate(&self, scope: ScopeName) -> Result<Vec<EnvelopeId>, SyncError> {
        let mut copies: Vec<(String, Value)> = Vec::new();
        if let ScopeName::Team(_) = scope {
            copies.extend(
                self.bases_in(scope, Kind::SecretEnvelope)
                    .await?
                    .into_iter()
                    .filter(|base| base.deleted.is_none())
                    .filter_map(|base| base.fields.map(|fields| (base.key.record_id, fields))),
            );
            if self.readable().is_ok() {
                copies.extend(
                    self.team_envelopes(scope)
                        .await?
                        .into_iter()
                        .map(|envelope| (envelope.id, envelope.fields)),
                );
            }
        }
        let held = copies
            .into_iter()
            .filter_map(|(id, fields)| {
                Some(HeldEnvelope {
                    id: EnvelopeId::parse(&id).ok()?,
                    fields,
                })
            })
            .collect();
        self.keys.credentials_to_rotate(scope, held).await
    }

    // What the team's copy of a secret says of the value a publish seals. A failure that is not about the copy, as a
    // locked device store, is the caller's: treating it as a new value would drop the version the value was first
    // sealed under (0101).
    async fn compared(
        &self,
        team: TeamId,
        envelope: &EnvelopeId,
        held: &Value,
        secret: &TeamSecret,
    ) -> Result<Compared, SyncError> {
        match self
            .keys
            .open_held_team_envelope(team, envelope.clone(), held.clone())
            .await
        {
            Ok(opened) if opened.secret.expose_secret() == secret.value.expose_secret() => Ok(Compared::Same(opened)),
            Ok(_) => Ok(Compared::Other),
            Err(error @ (SyncError::Keys(_) | SyncError::NotAllowed { .. })) => {
                tracing::debug!(code = error.code(), "a held team envelope did not open to compare");
                Ok(Compared::Unread)
            }
            Err(error) => Err(error),
        }
    }

    // What the store takes in place of `mine`, an envelope that may hold no more than `copy`, the team's before a
    // removal, once the team has `theirs`. None when it holds a value of the person's own, or cannot be told here. A
    // connection this device moved keeps the destination the person gave it, with the team's value.
    pub(super) async fn in_place_of(
        &self,
        team: TeamId,
        copy: &TeamLibraryEnvelope,
        mine: &TeamLibraryEnvelope,
        theirs: &TeamLibraryEnvelope,
    ) -> Result<Option<InPlace>, SyncError> {
        let Ok(id) = EnvelopeId::parse(&copy.id) else {
            return Ok(None);
        };
        let mut opened = Vec::new();
        for envelope in [copy, mine, theirs] {
            self.check_stop()?;
            match self
                .keys
                .open_held_team_envelope(team, id.clone(), envelope.fields.clone())
                .await
            {
                Ok(open) => opened.push(open),
                Err(error) => {
                    tracing::debug!(code = error.code(), "a kept team envelope did not open to compare");
                    return Ok(None);
                }
            }
        }
        let Ok([copy, mine, theirs]) = <[_; 3]>::try_from(opened) else {
            return Ok(None);
        };
        if copy.secret.expose_secret() != mine.secret.expose_secret() {
            return Ok(None);
        }
        if mine.dest == theirs.dest {
            return Ok(Some(InPlace::Theirs));
        }
        match self
            .keys
            .seal_team_envelope(team, id, theirs.secret, mine.dest, Some(theirs.since))
            .await
        {
            Ok(fields) => Ok(Some(InPlace::Sealed(fields))),
            Err(error) => {
                tracing::debug!(code = error.code(), "a newer team password waits for keys that seal it");
                Ok(Some(InPlace::Theirs))
            }
        }
    }

    // A removed connection's envelopes go once the team took its deletion. A connection whose secrets the publish names
    // gets one sealed copy per secret it sets, keeps the team's for each other kind it uses and loses the rest. When the
    // team's or this device's password sync is off, none of its envelopes change. When this device can't seal, only what
    // `clear_unsent` drops does. The publish says why.
    pub(super) async fn envelope_writes(
        &self,
        scope: ScopeName,
        writer: &Writer,
        targets: Vec<SecretTarget>,
        removed: &[String],
    ) -> Result<EnvelopeWrites, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(EnvelopeWrites::default());
        };
        if targets.is_empty() && removed.is_empty() {
            return Ok(EnvelopeWrites::default());
        }
        let held = self.team_envelopes(scope).await?;
        let of = |connection: &str| -> Vec<&TeamLibraryEnvelope> {
            held.iter()
                .filter(|envelope| belongs_to(&envelope.id, connection))
                .collect()
        };
        let kept = self.team_local(scope).await?.kept_envelopes;
        let last_copies = |target: &SecretTarget| -> Vec<&TeamLibraryEnvelope> {
            let mut copies = of(&target.id);
            if target.against_deletion {
                let here: HashSet<&str> = copies.iter().map(|envelope| envelope.id.as_str()).collect();
                let gone = |envelope: &&TeamLibraryEnvelope| {
                    belongs_to(&envelope.id, &target.id) && !here.contains(envelope.id.as_str())
                };
                let gone: Vec<&TeamLibraryEnvelope> = kept.iter().filter(gone).collect();
                copies.extend(gone);
            }
            copies
        };
        let mut writes = EnvelopeWrites::default();
        for connection in removed {
            writes
                .with_connection
                .extend(of(connection).into_iter().map(|envelope| envelope.id.clone()));
        }
        if targets.is_empty() {
            return Ok(writes);
        }
        if kind_off(writer.policies, scope, Kind::SecretEnvelope) || !self.categories().syncs(Kind::SecretEnvelope) {
            writes.left_out = Some(SecretsLeftOut::PasswordsOff);
            return Ok(writes);
        }
        let version = match self.keys.team_holding_version(team).await {
            Ok(version) => version,
            Err(error) => {
                let reason = self.left_out(error, writer.role)?;
                let done = self.clear_unsent(scope, &targets, &held, &kept, &mut writes).await?;
                writes.left_out = (!done).then_some(reason);
                return Ok(writes);
            }
        };
        let mut puts = Vec::new();
        let mut removes = Vec::new();
        for target in targets {
            let set: Vec<String> = target
                .secrets
                .iter()
                .filter_map(|secret| team_envelope_of(&target.id, &secret.kind))
                .map(|envelope| envelope.to_wire())
                .collect();
            writes.set.extend(set);
            match self
                .target_writes(team, version, writer.role, &target, &last_copies(&target))
                .await?
            {
                TargetWrites::Writes {
                    puts: sealed,
                    removes: gone,
                } => {
                    puts.extend(sealed);
                    removes.extend(gone);
                }
                TargetWrites::LeftOut(reason) => {
                    writes.left_out = Some(reason);
                    writes.set.clear();
                    return Ok(writes);
                }
            }
        }
        writes.puts = puts;
        writes.removes = removes;
        Ok(writes)
    }

    // Without a key to seal under, only a secret the team doesn't have can be cleared, by dropping the copies here.
    // Returns whether that was all the publish asked of its secrets. One that also sets a secret waits whole.
    async fn clear_unsent(
        &self,
        scope: ScopeName,
        targets: &[SecretTarget],
        held: &[TeamLibraryEnvelope],
        kept: &[TeamLibraryEnvelope],
        writes: &mut EnvelopeWrites,
    ) -> Result<bool, SyncError> {
        let mut team_has: HashSet<String> = self.live_envelopes(scope).await?.into_keys().collect();
        team_has.extend(self.unopened_envelopes(scope).await?);
        let mut done = true;
        for target in targets {
            let moved = target
                .held
                .as_ref()
                .is_some_and(|held| changes_secrets(held, &target.fields));
            done &= target.secrets.is_empty() && !moved;
            if !target.secrets.is_empty() {
                continue;
            }
            for cleared in &target.cleared {
                let names = |envelope: &str| {
                    connection_of(envelope)
                        .is_some_and(|(parent, kind)| kind == *cleared && library_ids_match(parent, &target.id))
                };
                if team_has.iter().any(|id| names(id)) {
                    done = false;
                    continue;
                }
                let copies = held.iter().chain(kept).filter(|envelope| names(&envelope.id));
                let copies: BTreeSet<&str> = copies.map(|envelope| envelope.id.as_str()).collect();
                writes.removes.extend(copies.into_iter().map(str::to_owned));
            }
        }
        Ok(done)
    }

    // One sealed copy per secret the copy uses, each kept while it still opens to the same value for the same destination
    // under the version written now, so publishing twice sends nothing the second time; the team's other envelopes of
    // the connection go, but those the publish leaves as they are.
    async fn target_writes(
        &self,
        team: TeamId,
        version: Version,
        role: Option<Role>,
        target: &SecretTarget,
        theirs: &[&TeamLibraryEnvelope],
    ) -> Result<TargetWrites, SyncError> {
        let (sealing, mut kept) = self.published_secrets(team, target, theirs).await?;
        let mut puts = Vec::new();
        for secret in sealing.iter().filter(|secret| applies(&secret.kind, &target.fields)) {
            let Some(envelope) = team_envelope_of(&target.id, &secret.kind) else {
                continue;
            };
            let id = envelope.to_wire();
            if !kept.insert(id.clone()) {
                continue;
            }
            let dest = destination(Kind::LibraryConnection, &secret.kind, &target.fields);
            let compared = match theirs.iter().find(|held| held.id == id) {
                Some(held) => match self.compared(team, &envelope, &held.fields, secret).await {
                    Ok(compared) => compared,
                    Err(error) => return Ok(TargetWrites::LeftOut(self.left_out(error, role)?)),
                },
                None => Compared::Other,
            };
            let since = match compared {
                Compared::Same(opened) if opened.kv == version && opened.dest == dest => {
                    // Set by the person, so it goes up as theirs and not as a kept copy.
                    if target.against_deletion && target.secrets.iter().any(|set| set.kind == secret.kind) {
                        puts.extend(theirs.iter().find(|held| held.id == id).map(|held| (*held).clone()));
                    }
                    continue;
                }
                Compared::Same(opened) => Some(opened.since),
                Compared::Unread => Some(Version::FIRST),
                Compared::Other => None,
            };
            match self
                .keys
                .seal_team_envelope(team, envelope, secret.value.clone(), dest, since)
                .await
            {
                Ok(fields) => puts.push(TeamLibraryEnvelope { id, fields }),
                Err(error) => return Ok(TargetWrites::LeftOut(self.left_out(error, role)?)),
            }
        }
        let removes = theirs
            .iter()
            .filter(|held| !kept.contains(&held.id))
            .map(|held| held.id.clone())
            .collect();
        Ok(TargetWrites::Writes { puts, removes })
    }

    // The secrets a publish seals, and the team's envelopes it leaves as they are: those it sets, and each other the
    // team keeps for a kind the published copy uses, opened here for the destination the team's copy names now. One
    // that does not open, or was sealed for another destination, stays as it is, since only the person's own clear
    // removes a secret; a publish with no value here for a kind is no clear (0101).
    async fn published_secrets(
        &self,
        team: TeamId,
        target: &SecretTarget,
        theirs: &[&TeamLibraryEnvelope],
    ) -> Result<(Vec<TeamSecret>, HashSet<String>), SyncError> {
        let mut sealing = target.secrets.clone();
        let mut left = HashSet::new();
        for held in theirs {
            let Some((_, kind)) = parent_of(held) else {
                continue;
            };
            if sealing.iter().any(|secret| secret.kind == kind)
                || target.cleared.contains(&kind)
                || !applies(&kind, &target.fields)
            {
                continue;
            }
            self.check_stop()?;
            let opened = match EnvelopeId::parse(&held.id) {
                Ok(id) => self
                    .keys
                    .open_held_team_envelope(team, id, held.fields.clone())
                    .await
                    .map_err(|error| tracing::debug!(code = error.code(), "a kept team secret did not open"))
                    .ok(),
                Err(_) => None,
            };
            let sealed_for_copy = |dest: &Value| {
                target
                    .held
                    .as_ref()
                    .is_some_and(|copy| *dest == destination(Kind::LibraryConnection, &kind, copy))
            };
            match opened {
                Some(opened) if sealed_for_copy(&opened.dest) => sealing.push(TeamSecret {
                    kind,
                    value: opened.secret,
                }),
                _ => {
                    left.insert(held.id.clone());
                }
            }
        }
        Ok((sealing, left))
    }

    // Under the publish's session lock and policy read, each write checking the sign-in just before it lands.
    pub(super) async fn write_envelopes(
        &self,
        scope: ScopeName,
        writes: &EnvelopeWrites,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let team = scope.wire();
        if !writes.puts.is_empty() {
            let (team, puts) = (team.clone(), writes.puts.clone());
            self.team_commit_check()?;
            self.store_write_holding(read, move |store| store.put_envelopes_blocking(&team, puts))
                .await?;
        }
        if !writes.removes.is_empty() {
            let removes = writes.removes.clone();
            self.team_commit_check()?;
            self.store_write_holding(read, move |store| store.remove_envelopes_blocking(&team, &removes))
                .await?;
            // Keep Mine brings back no secret the person cleared.
            let kept = self.team_local(scope).await?.kept_envelopes;
            if kept.iter().any(|envelope| writes.removes.contains(&envelope.id)) {
                let removes = writes.removes.clone();
                self.update_local_holding(scope, read, move |local| {
                    local.kept_envelopes.retain(|envelope| !removes.contains(&envelope.id));
                })
                .await?;
            }
        }
        Ok(())
    }

    // The envelope writes the team has not taken yet: a copy the server's base does not hold as written, or a removal
    // whose base still stands.
    pub(super) async fn envelopes_waiting(
        &self,
        scope: ScopeName,
        writes: &EnvelopeWrites,
    ) -> Result<usize, SyncError> {
        if writes.is_empty() {
            return Ok(0);
        }
        let live = self.live_envelopes(scope).await?;
        // The push may have sealed one again, for the team's current key or in place of an older password.
        let unsent = self.unsent_envelopes(scope).await?;
        let puts = writes
            .puts
            .iter()
            .filter(|put| unsent.iter().any(|envelope| envelope.id == put.id))
            .count();
        let removes = writes.removes.iter().chain(&writes.with_connection);
        let removes = removes.filter(|id| live.contains_key(*id)).count();
        Ok(puts + removes)
    }

    // An envelope written here that has not gone up yet is sealed again once the team key moved on, as after a rotation
    // between a publish and its push: the server takes a team envelope only under the current version, and a device
    // never writes under one below the highest it took (0056, Writing). One the keys cannot seal now waits as it is.
    // The envelopes of a connection that comes back over its deletion are sealed again too, so another device's deletion of
    // the old ones finds a newer copy.
    pub(in crate::service) async fn reseal_unsent_envelopes(&self, scope: ScopeName) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if self.readable().is_err() {
            return Ok(());
        }
        let role = self.scope_row(scope).await?.and_then(|row| row.role);
        self.settle_left_passwords(scope, writes(role)).await?;
        self.settle_unsent_envelopes(scope, None).await?;
        let held = self.team_envelopes(scope).await?;
        if held.is_empty() {
            return Ok(());
        }
        let live = self.live_envelopes(scope).await?;
        let connections = self.team_connections(scope).await?;
        let back = |envelope: &TeamLibraryEnvelope| {
            live.get(&envelope.id) == Some(&envelope.fields) && connections.brings_envelope_back(&envelope.id)
        };
        let unsent: Vec<&TeamLibraryEnvelope> = held
            .iter()
            .filter(|envelope| live.get(&envelope.id) != Some(&envelope.fields) || back(envelope))
            .collect();
        if unsent.is_empty() {
            return Ok(());
        }
        let Ok(version) = self.keys.team_writing_version(team).await else {
            return Ok(());
        };
        let mut resealed = Vec::new();
        for envelope in unsent {
            let behind = envelope
                .fields
                .get("kv")
                .and_then(Value::as_u64)
                .is_some_and(|kv| kv < u64::from(version.get()));
            let Ok(id) = EnvelopeId::parse(&envelope.id) else {
                continue;
            };
            if !behind && !back(envelope) {
                continue;
            }
            self.check_stop()?;
            let opened = match self
                .keys
                .open_held_team_envelope(team, id.clone(), envelope.fields.clone())
                .await
            {
                Ok(opened) => opened,
                Err(error) => {
                    tracing::debug!(
                        code = error.code(),
                        "an unsent team envelope did not open to seal again"
                    );
                    continue;
                }
            };
            match self
                .keys
                .seal_team_envelope(team, id, opened.secret, opened.dest, Some(opened.since))
                .await
            {
                Ok(fields) => resealed.push((
                    envelope.clone(),
                    TeamLibraryEnvelope {
                        id: envelope.id.clone(),
                        fields,
                    },
                )),
                Err(error) => tracing::debug!(
                    code = error.code(),
                    "an unsent team envelope waits for keys that seal it"
                ),
            }
        }
        if resealed.is_empty() {
            return Ok(());
        }
        let team = scope.wire();
        self.team_commit_check()?;
        self.store_write(move |store| {
            let save = TeamLibrarySave {
                envelopes: resealed.iter().map(|(_, after)| after.clone()).collect(),
                ..TeamLibrarySave::default()
            };
            store.save_blocking(&team, save, |local| {
                for (before, after) in &resealed {
                    follow_reseal(&mut local.left_passwords, before, after);
                }
            })
        })
        .await
    }

    pub(in crate::service) async fn waits_for_rotation(&self, scope: ScopeName) -> Result<bool, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(false);
        };
        Ok(self.scope_row(scope).await?.is_some_and(|row| row.rotation_due)
            || self.keys.team_rotation_blocked(team).await?)
    }

    // Whether the version the team's passwords would go up under is one whose successor waits behind a changed key.
    pub(in crate::service) async fn waits_for_words(&self, scope: ScopeName) -> Result<bool, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(false);
        };
        Ok(self.keys.version_behind_key_change(team).await?.is_some())
    }

    // Why the server turned down an envelope write that still waits, for the publish to report.
    pub(super) async fn envelope_refusal(
        &self,
        scope: ScopeName,
        writes: &EnvelopeWrites,
    ) -> Result<Option<String>, SyncError> {
        let written: HashSet<&str> = writes
            .puts
            .iter()
            .map(|put| put.id.as_str())
            .chain(writes.removes.iter().chain(&writes.with_connection).map(String::as_str))
            .collect();
        Ok(self
            .refused_in(scope)
            .await?
            .into_iter()
            .find(|(key, _)| key.kind == KindName::of(Kind::SecretEnvelope) && written.contains(key.record_id.as_str()))
            .map(|(_, refusal)| refusal.code))
    }

    // A discard puts the team's sealed copies back as the server last agreed on them, and a choice over a connection
    // those it settles on the team's.
    pub(super) async fn revert_envelopes(
        &self,
        scope: ScopeName,
        only: Option<&HashSet<String>>,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let named = |id: &str| only.is_none_or(|only| only.contains(id));
        let live: HashMap<String, Value> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted.is_none() && named(&base.key.record_id))
            .filter_map(|base| base.fields.map(|fields| (base.key.record_id, fields)))
            .collect();
        let held: Vec<TeamLibraryEnvelope> = self
            .team_envelopes(scope)
            .await?
            .into_iter()
            .filter(|envelope| named(&envelope.id))
            .collect();
        let removes: Vec<String> = held
            .iter()
            .filter(|envelope| !live.contains_key(&envelope.id))
            .map(|envelope| envelope.id.clone())
            .collect();
        let puts: Vec<TeamLibraryEnvelope> = live
            .into_iter()
            .filter(|(id, fields)| {
                !held
                    .iter()
                    .any(|envelope| envelope.id == *id && envelope.fields == *fields)
            })
            .map(|(id, fields)| TeamLibraryEnvelope { id, fields })
            .collect();
        self.write_envelopes(
            scope,
            &EnvelopeWrites {
                puts,
                removes,
                ..EnvelopeWrites::default()
            },
            read,
        )
        .await?;
        // What is here is the team's again, so nothing waits to be told apart from it.
        if self
            .team_local(scope)
            .await?
            .agreed_envelopes
            .iter()
            .any(|agreed| named(&agreed.id))
        {
            let only = only.cloned();
            self.update_local(scope, move |local| {
                local
                    .agreed_envelopes
                    .retain(|agreed| only.as_ref().is_some_and(|only| !only.contains(&agreed.id)));
            })
            .await?;
        }
        // A refusal goes with what it refused.
        let refused: Vec<RowKey> = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Refused, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Refused(row)
                    if row.key.kind == KindName::of(Kind::SecretEnvelope) && named(&row.key.record_id) =>
                {
                    Some(RowKey::Refused(row.key))
                }
                _ => None,
            })
            .collect();
        if !refused.is_empty() {
            self.check_stop()?;
            let mut txn = begin(&self.state).await?;
            for key in refused {
                txn.delete(&key).await?;
            }
            txn.commit_holding(Box::new(read.cloned())).await?;
        }
        Ok(())
    }

    // A pulled deletion of a connection's envelopes while this device keeps the connection against that deletion: the
    // team's copies as the store held them, kept beside the store for Keep Mine (0085).
    pub(in crate::service) async fn keep_against_deletion(
        &self,
        scope: ScopeName,
        kept: Vec<TeamLibraryEnvelope>,
    ) -> Result<(), SyncError> {
        if kept.is_empty() {
            return Ok(());
        }
        self.update_local(scope, move |local| {
            for envelope in kept {
                local.kept_envelopes.retain(|held| held.id != envelope.id);
                local.kept_envelopes.push(envelope);
            }
        })
        .await
    }

    // Keep Mine against a deletion sends back the team's copies the deletion took, each that opens for the kept copy;
    // one the store holds already is this device's own, which the choice settles as any other.
    pub(super) async fn restore_kept(
        &self,
        scope: ScopeName,
        connection: &str,
        kept: &Value,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        let local = self.team_local(scope).await?;
        let held: HashSet<String> = self
            .team_envelopes(scope)
            .await?
            .into_iter()
            .map(|envelope| envelope.id)
            .collect();
        let mut puts = Vec::new();
        for envelope in local
            .kept_envelopes
            .into_iter()
            .filter(|envelope| belongs_to(&envelope.id, connection) && !held.contains(&envelope.id))
        {
            if self.fits(team, &envelope.id, Some(&envelope.fields), Some(kept)).await {
                puts.push(envelope);
            }
        }
        self.write_envelopes(
            scope,
            &EnvelopeWrites {
                puts,
                ..EnvelopeWrites::default()
            },
            read,
        )
        .await
    }

    // Keep Mine over a connection a teammate brought back: an envelope here that is only the team's, from before the
    // removal or since, gives way to what the team has now, sealed for the place the person keeps. The team may have none,
    // and then it goes. One the person set stays.
    pub(super) async fn replace_copies(
        &self,
        scope: ScopeName,
        connection: &str,
        kept: &Value,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        let copies = self.team_local(scope).await?.kept_envelopes;
        let theirs = self.live_envelopes(scope).await?;
        let mut writes = EnvelopeWrites::default();
        for mine in self.team_envelopes(scope).await? {
            let (Some((parent, kind)), Ok(id)) = (connection_of(&mine.id), EnvelopeId::parse(&mine.id)) else {
                continue;
            };
            if !library_ids_match(parent, connection) || !applies(&kind, kept) {
                continue;
            }
            let theirs = theirs.get(&mine.id);
            let copy = copies.iter().find(|copy| copy.id == mine.id);
            let only_a_copy = theirs == Some(&mine.fields)
                || match copy {
                    Some(copy) => self.is_same_secret(team, copy, &mine).await?,
                    None => false,
                };
            match theirs {
                _ if !only_a_copy => {}
                None => writes.removes.push(mine.id),
                Some(theirs) => writes.puts.push(TeamLibraryEnvelope {
                    fields: self
                        .sealed_for(team, id, theirs, destination(Kind::LibraryConnection, &kind, kept))
                        .await?,
                    id: mine.id,
                }),
            }
        }
        self.write_envelopes(scope, &writes, read).await
    }

    // The team's envelope sealed for `place`, or as the team has it when this device cannot seal it: the app then asks for
    // the password, and no older one goes over it.
    pub(super) async fn sealed_for(
        &self,
        team: TeamId,
        id: EnvelopeId,
        theirs: &Value,
        place: Value,
    ) -> Result<Value, SyncError> {
        self.check_stop()?;
        let sealed = match self
            .keys
            .open_held_team_envelope(team, id.clone(), theirs.clone())
            .await
        {
            Ok(opened) if opened.dest == place => return Ok(theirs.clone()),
            Ok(opened) => {
                self.keys
                    .seal_team_envelope(team, id, opened.secret, place, Some(opened.since))
                    .await
            }
            Err(error) => Err(error),
        };
        Ok(sealed.unwrap_or_else(|error| {
            tracing::debug!(code = error.code(), "a team password waits for keys that seal it");
            theirs.clone()
        }))
    }

    // Whether two envelopes of one secret open here to the same value.
    pub(super) async fn is_same_secret(
        &self,
        team: TeamId,
        one: &TeamLibraryEnvelope,
        other: &TeamLibraryEnvelope,
    ) -> Result<bool, SyncError> {
        let Ok(id) = EnvelopeId::parse(&one.id) else {
            return Ok(false);
        };
        self.check_stop()?;
        let one = self
            .keys
            .open_held_team_envelope(team, id.clone(), one.fields.clone())
            .await;
        let other = self.keys.open_held_team_envelope(team, id, other.fields.clone()).await;
        Ok(match (one, other) {
            (Ok(one), Ok(other)) => one.secret.expose_secret() == other.secret.expose_secret(),
            (Err(error), _) | (_, Err(error)) => {
                tracing::debug!(code = error.code(), "a kept team envelope did not open to compare");
                false
            }
        })
    }

    // A choice over a connection keeps, of each of its secrets, the envelope that opens for the copy the team holds once
    // the choice is sent: the chosen side's first, the other side's when only it does, as when this device's own move of
    // the connection outlives Keep Theirs, else the chosen side's. A secret this device removed stays removed under Keep
    // Mine, as the side the person chose (0101). This device's goes up once the conflict is gone; the team's is put back
    // here.
    pub(super) async fn settle_envelopes(
        &self,
        scope: ScopeName,
        connection: &str,
        (kept, turned_down): (Option<&Value>, Option<&Value>),
        keep: ConflictChoice,
        read: Option<&Arc<tablepro_account::PolicyRead>>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        // Whether the choice decides where the secret goes: then the side turned down takes its password with it.
        let decides_the_place = |id: &str| {
            let place = |fields: &Value, kind: &SecretKind| destination(Kind::LibraryConnection, kind, fields);
            match (kept, turned_down, connection_of(id)) {
                (Some(kept), Some(turned_down), Some((_, kind))) => place(kept, &kind) != place(turned_down, &kind),
                _ => true,
            }
        };
        let theirs: HashMap<String, Value> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted.is_none() && belongs_to(&base.key.record_id, connection))
            .filter_map(|base| base.fields.map(|fields| (base.key.record_id, fields)))
            .collect();
        let mine: HashMap<String, Value> = self
            .team_envelopes(scope)
            .await?
            .into_iter()
            .filter(|envelope| belongs_to(&envelope.id, connection))
            .map(|envelope| (envelope.id, envelope.fields))
            .collect();
        let here = self
            .team_items(scope)
            .await?
            .into_iter()
            .find(|item| item.kind == TeamLibraryKind::Connection && library_ids_match(&item.id, connection));
        let here = here.as_ref().map(|item| &item.fields);
        let ids: BTreeSet<&String> = theirs.keys().chain(mine.keys()).collect();
        let mut reverting = HashSet::new();
        for id in ids {
            let (held, team_held) = (mine.get(id), theirs.get(id));
            if held == team_held {
                continue;
            }
            let mine_fits = self.fits(team, id, held, kept).await;
            let theirs_fit = self.fits(team, id, team_held, kept).await;
            let waits = !mine_fits
                && (self.fits(team, id, held, here).await
                    || match held {
                        // An answer to part of a review moved the connection from under it.
                        Some(held) if !theirs_fit && !decides_the_place(id) => {
                            self.open_here(team, id, held).await?.is_some()
                        }
                        _ => false,
                    });
            let take_theirs = match keep {
                // One that opens here waits for the review that holds the team's place back, and when neither side's
                // fits, `settle_unsent_envelopes` seals one of them for the place both make.
                _ if kept.is_some() && waits => {
                    keep == ConflictChoice::KeepTheirs && (theirs_fit || decides_the_place(id))
                }
                ConflictChoice::KeepTheirs => theirs_fit || !mine_fits,
                ConflictChoice::KeepMine => held.is_some() && theirs_fit && !mine_fits,
            };
            if take_theirs {
                reverting.insert(id.clone());
            }
        }
        if reverting.is_empty() {
            return Ok(());
        }
        self.revert_envelopes(scope, Some(&reverting), read).await
    }

    // Whether a sealed copy opens here for the copy a choice leaves. A deletion fits nothing.
    async fn fits(&self, team: TeamId, id: &str, sealed: Option<&Value>, kept: Option<&Value>) -> bool {
        let (Some(sealed), Some(kept), Some((_, kind)), Ok(envelope)) =
            (sealed, kept, connection_of(id), EnvelopeId::parse(id))
        else {
            return false;
        };
        match self.keys.open_held_team_envelope(team, envelope, sealed.clone()).await {
            Ok(opened) => opened.dest == destination(Kind::LibraryConnection, &kind, kept),
            Err(error) => {
                tracing::debug!(code = error.code(), "a team envelope under a conflict did not open");
                false
            }
        }
    }

    // The envelopes of the connections with an open conflict, as this device and the server last agreed on them hold
    // them. Each is sealed for one side's destination, so what this device wrote of them waits with the conflict: Keep
    // Mine sends it and Keep Theirs puts the team's back, and meanwhile the team keeps a password sealed for the copy it
    // holds.
    pub(in crate::service) async fn contested_envelopes(
        &self,
        scope: ScopeName,
        connections: &[String],
    ) -> Result<HashSet<String>, SyncError> {
        let contested = |id: &str| connections.iter().any(|connection| belongs_to(id, connection));
        let mut ids: HashSet<String> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .map(|base| base.key.record_id)
            .filter(|id| contested(id))
            .collect();
        if self.team_library.attached.get().is_some() {
            ids.extend(
                self.team_envelopes(scope)
                    .await?
                    .into_iter()
                    .map(|envelope| envelope.id)
                    .filter(|id| contested(id)),
            );
        }
        Ok(ids)
    }

    // Each secret the team keeps for the connection that opens here, sealed for the destination the store's copy of it
    // names now. One sealed for another destination waits for a writer to seal it again; the app asks the person.
    pub(super) async fn connection_secrets(
        &self,
        scope: ScopeName,
        connection: &str,
    ) -> Result<Vec<TeamSecret>, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(Vec::new());
        };
        let team_id = scope.wire();
        let Some(held) = self.store_read(move |store| store.team_blocking(&team_id)).await? else {
            return Ok(Vec::new());
        };
        let mut copies = held
            .items
            .iter()
            .filter(|item| item.kind == TeamLibraryKind::Connection && library_ids_match(&item.id, connection));
        // Two copies whose ids match without case are the collision 0052 leaves both of out.
        let (Some(copy), None) = (copies.next(), copies.next()) else {
            return Ok(Vec::new());
        };
        let mut secrets: Vec<TeamSecret> = Vec::new();
        for envelope in &held.envelopes {
            let Some((parent, kind)) = parent_of(envelope) else {
                continue;
            };
            // An older build's key passphrase is never opened, as none goes up (`applies`).
            if !library_ids_match(parent, &copy.id)
                || secrets.iter().any(|secret| secret.kind == kind)
                || matches!(kind, SecretKind::SshKeyPassphrase | SecretKind::SslKeyPassphrase)
            {
                continue;
            }
            let Ok(id) = EnvelopeId::parse(&envelope.id) else {
                continue;
            };
            self.check_stop()?;
            match self
                .keys
                .open_held_team_envelope(team, id, envelope.fields.clone())
                .await
            {
                Ok(opened) if opened.dest == destination(Kind::LibraryConnection, &kind, &copy.fields) => {
                    secrets.push(TeamSecret {
                        kind,
                        value: opened.secret,
                    });
                }
                Ok(_) => tracing::debug!("a team secret was sealed for another destination"),
                Err(error) => tracing::debug!(code = error.code(), "a team secret did not open"),
            }
        }
        Ok(secrets)
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing here"
)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_secret_goes_up_only_when_the_copy_uses_it_and_a_key_passphrase_never() {
        let plain = json!({"host": "db"});
        let tunnel = json!({"host": "db", "sshConfig": {"enabled": true, "host": "bastion", "privateKeyPath": "",
            "totpMode": "none"}});
        let keyed = json!({"host": "db", "sshConfig": {"enabled": true, "host": "bastion",
            "privateKeyPath": "~/.ssh/id", "totpMode": "Auto Generate"}, "sslConfig": {"clientKeyPath": "/k.pem"}});
        let off = json!({"host": "db", "sshConfig": {"enabled": false, "privateKeyPath": "~/.ssh/id"}});

        assert!(applies(&SecretKind::Password, &plain));
        assert!(!applies(&SecretKind::SshPassword, &plain));
        assert!(applies(&SecretKind::SshPassword, &tunnel));
        assert!(!applies(&SecretKind::SshKeyPassphrase, &tunnel));
        assert!(!applies(&SecretKind::SshTotpSecret, &tunnel));
        assert!(!applies(&SecretKind::SshKeyPassphrase, &keyed));
        assert!(applies(&SecretKind::SshTotpSecret, &keyed));
        assert!(!applies(&SecretKind::SslKeyPassphrase, &keyed));
        assert!(!applies(&SecretKind::SslKeyPassphrase, &plain));
        assert!(!applies(&SecretKind::SshKeyPassphrase, &off));
        assert!(!applies(&SecretKind::Plugin("token".to_owned()), &plain));
    }

    #[test]
    fn a_seal_the_keys_refuse_is_a_reason_and_any_other_failure_fails_the_publish() {
        let rejected = |code| SyncError::Rejected { code };

        assert_eq!(
            left_out(rejected(RejectedCode::RotationDue), Some(Role::Editor)).unwrap(),
            SecretsLeftOut::RotationDue
        );
        assert_eq!(
            left_out(rejected(RejectedCode::Role), Some(Role::Member)).unwrap(),
            SecretsLeftOut::Role
        );
        assert_eq!(
            left_out(rejected(RejectedCode::Role), Some(Role::Editor)).unwrap(),
            SecretsLeftOut::NotConfirmed
        );
        assert_eq!(
            left_out(SyncError::NotAllowed { what: "x" }, Some(Role::Owner)).unwrap(),
            SecretsLeftOut::NotConfirmed
        );
        assert!(left_out(SyncError::Malformed { what: "x" }, Some(Role::Owner)).is_err());
    }
}
