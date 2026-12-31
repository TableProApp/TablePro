// Team envelopes (0056, Envelopes and history; Rollback, In order): sealed only under the version the device advanced
// to, by a holder of it, never while the team is due a rotation; opened under a version up to that one, never below the
// version in force at its place in the order or below the copy held. "Credentials to rotate" lists the envelopes an
// account that no longer holds the key could read (0056, Teams, Old data), by the version each value was first sealed
// under (0101).

use std::collections::BTreeSet;

use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tablepro_keys::KeysError;
use tablepro_keys::body::{parse_sealed, sealed_json};
use tablepro_keys::check::check_not_below;
use tablepro_keys::encoding::{AccountId, Scope, TeamId, Version};
use tablepro_keys::envelope::{EnvelopeId, ParentKind, envelope_plaintext, open_envelope, seal_envelope};
use tablepro_keys::json;
use tablepro_keys::scope_key::Start;
use tablepro_keys::wrap::Recipient;

use super::book::TeamBook;
use super::facts::TeamFacts;
use super::roster::holder_accounts;
use super::secrets;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{HeldEnvelope, OpenedEnvelope, Roster};
use crate::api::scopes::Role;
use crate::api::state::{KeyEnvelopeRow, KeyVersionState, Row, RowKey, RowRange, StateTxn, StoppedCause, Table};
use crate::api::transport::RejectedCode;
use crate::keys::KeyService;

fn team_envelope(envelope: &EnvelopeId) -> Result<(), SyncError> {
    if envelope.parent_kind == ParentKind::LibraryConnection {
        Ok(())
    } else {
        Err(KeysError::Encoding {
            what: "a team envelope belongs to a library connection",
        }
        .into())
    }
}

fn to_json(value: &Value) -> Result<json::JsonValue, SyncError> {
    let text = serde_json::to_vec(value).map_err(|_| SyncError::Malformed { what: "JSON value" })?;
    Ok(json::parse(&text)?)
}

fn from_json(value: &json::JsonValue) -> Result<Value, SyncError> {
    serde_json::from_str(&value.to_json()).map_err(|_| SyncError::Malformed { what: "JSON value" })
}

async fn held_kv(
    txn: &mut dyn StateTxn,
    scope: ScopeName,
    envelope: &EnvelopeId,
) -> Result<Option<Version>, SyncError> {
    Ok(match txn.get(&RowKey::KeyEnvelope(scope, envelope.to_wire())).await? {
        Some(Row::KeyEnvelope(row)) => Some(row.kv),
        _ => None,
    })
}

async fn keep_kv(
    txn: &mut dyn StateTxn,
    scope: ScopeName,
    envelope: &EnvelopeId,
    kv: Version,
) -> Result<(), SyncError> {
    if held_kv(txn, scope, envelope).await?.is_some_and(|held| held >= kv) {
        return Ok(());
    }
    txn.put(Row::KeyEnvelope(KeyEnvelopeRow {
        scope,
        record_id: envelope.to_wire(),
        kv,
    }))
    .await?;
    Ok(())
}

// An envelope in order counts only under the version in force at its place; one in a snapshot under any version the
// device holds. Neither is taken below the copy held (0056, Rollback, In order, Snapshots, Per envelope).
pub(crate) fn check_open_kv(
    kv: Version,
    in_force: Option<Version>,
    newest: Version,
    held: Option<Version>,
) -> Result<(), SyncError> {
    if let Some(in_force) = in_force {
        check_not_below(in_force, kv)?;
    }
    if kv > in_force.unwrap_or(newest).min(newest) {
        return Err(SyncError::NotAllowed {
            what: "open a team secret under a version this device has not taken",
        });
    }
    if let Some(held) = held {
        check_not_below(held, kv)?;
    }
    Ok(())
}

// While the team is due a rotation the engine holds new team envelopes in its queue, and a plain member writes none
// (0051, Teams, `rotation_due`; Roles in a team scope).
pub(crate) fn check_not_due(roster: Option<&Roster>, scope_due: bool) -> Result<(), SyncError> {
    if scope_due || roster.is_some_and(|roster| roster.rotation_due) {
        return Err(SyncError::Rejected {
            code: RejectedCode::RotationDue,
        });
    }
    Ok(())
}

pub(crate) fn check_role_seals(roster: Option<&Roster>) -> Result<(), SyncError> {
    if roster.and_then(|roster| roster.role) == Some(Role::Member) {
        return Err(SyncError::Rejected {
            code: RejectedCode::Role,
        });
    }
    Ok(())
}

impl KeyService {
    // The team's book and the version a change goes up under, refused as a push is.
    pub(super) async fn sealing_book(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<(TeamBook, Version), SyncError> {
        let due = self.scope_row(&mut *txn, ScopeName::Team(team)).await?.rotation_due;
        check_not_due(self.current_roster(&mut *txn, team).await?.as_ref(), due)?;
        let sealing = self.holding_book(&mut *txn, team).await?;
        // A computer that is gone may read this version until the person's confirmations end it, whatever the server
        // says of it (0108).
        if self.waits_or_owes(&mut *txn, team).await? {
            return Err(SyncError::Rejected {
                code: RejectedCode::RotationDue,
            });
        }
        // The row still says that this version is in order, and the server may take it: one restored from a backup, or
        // one that wants to read what goes up (0064, 0152).
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        match sealing.0.held_behind_key_change(&mut facts).await? {
            Some((_, Start::Over)) => return Err(KeysError::RestartHeld.into()),
            Some((_, Start::Next)) => {
                return Err(SyncError::NotAllowed {
                    what: "seal under a team key before the words of whoever changed it are compared",
                });
            }
            None => {}
        }
        Ok(sealing)
    }

    // As `sealing_book`, for an envelope that stays on this device until the team is no longer due a rotation, and is
    // sealed again under the next version then (0079).
    pub(super) async fn holding_book(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<(TeamBook, Version), SyncError> {
        self.may_handle_secrets()?;
        let scope = ScopeName::Team(team);
        if self.own_account(&mut *txn).await?.is_none() {
            return Err(SyncError::NotAllowed {
                what: "seal a team secret before this device holds the account's keys",
            });
        }
        if self.needs_newer_suite(&mut *txn, team).await? {
            return Err(SyncError::NotAllowed {
                what: "seal under a team key a version of a newer suite replaced",
            });
        }
        check_role_seals(self.current_roster(&mut *txn, team).await?.as_ref())?;
        let book = self.load_team(&mut *txn, team).await?;
        book.check_anchor()?;
        let Some(version) = book
            .row()
            .filter(|row| row.state == KeyVersionState::Ok)
            .map(|row| row.version)
        else {
            // Nothing is written under the team key while a restart waits for the person's words (0064).
            if book
                .row()
                .is_some_and(|row| row.stopped_cause == Some(StoppedCause::RestartHeld))
            {
                return Err(KeysError::RestartHeld.into());
            }
            return Err(SyncError::NotAllowed {
                what: "seal under a team key this device does not hold as current",
            });
        };
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        // A member not yet confirmed holds no key to seal with (0056, What the server stores and checks).
        if !book.own_holds(&mut facts).await? {
            return Err(SyncError::Rejected {
                code: RejectedCode::Role,
            });
        }
        Ok((book, version))
    }

    pub(super) async fn team_sealing_version(&self, team: TeamId) -> Result<Version, SyncError> {
        let mut txn = self.begin().await?;
        Ok(self.sealing_book(&mut *txn, team).await?.1)
    }

    pub(super) async fn seal_team(
        &self,
        team: TeamId,
        envelope: &EnvelopeId,
        secret: &SecretString,
        dest: &Value,
        since: Option<Version>,
    ) -> Result<Value, SyncError> {
        team_envelope(envelope)?;
        let scope = ScopeName::Team(team);
        let mut txn = self.begin().await?;
        let (book, version) = self.holding_book(&mut *txn, team).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        let key = secrets::team_key(self, team, &book, &mut facts, version, version).await?;
        let since = since.map_or(version, |since| since.min(version));
        let plaintext = envelope_plaintext(secret.expose_secret(), &to_json(dest)?, Some(since))?;
        let sealed = seal_envelope(&key, self.origin(), Scope::Team(team), envelope, version, &plaintext)?;
        // The copy this device holds is the server's: the `kv` it keeps moves when the pushed envelope comes back in a
        // pull, so a push the server refuses leaves the copy it holds openable.
        serde_json::from_str(&sealed_json(&sealed)).map_err(|_| SyncError::Malformed { what: "envelope" })
    }

    pub(super) async fn open_team(
        &self,
        team: TeamId,
        envelope: &EnvelopeId,
        fields: &Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        team_envelope(envelope)?;
        self.may_handle_secrets()?;
        let scope = ScopeName::Team(team);
        let text = serde_json::to_vec(fields).map_err(|_| SyncError::Malformed { what: "envelope" })?;
        let sealed = parse_sealed(&text)?;
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        book.check_anchor()?;
        let newest = book.row().map(|row| row.version).ok_or(SyncError::NotAllowed {
            what: "open a team secret before this device holds the team key",
        })?;
        // In order, an envelope counts only under the version in force at its place; a snapshot's may come under any
        // version the device holds (0056, Rollback, In order and Snapshots).
        check_open_kv(sealed.kv, in_force, newest, held_kv(&mut *txn, scope, envelope).await?)?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        let key = secrets::team_key(self, team, &book, &mut facts, sealed.kv, newest).await?;
        let opened = open_envelope(&key, self.origin(), Scope::Team(team), envelope, &sealed)?;
        keep_kv(&mut *txn, scope, envelope, sealed.kv).await?;
        txn.commit().await?;
        Ok(OpenedEnvelope {
            secret: opened.secret,
            dest: from_json(&opened.dest)?,
            kv: sealed.kv,
            since: since_of(opened.since, sealed.kv),
        })
    }

    pub(super) async fn open_team_held(
        &self,
        team: TeamId,
        envelope: &EnvelopeId,
        fields: &Value,
    ) -> Result<OpenedEnvelope, SyncError> {
        team_envelope(envelope)?;
        self.may_handle_secrets()?;
        let scope = ScopeName::Team(team);
        let text = serde_json::to_vec(fields).map_err(|_| SyncError::Malformed { what: "envelope" })?;
        let sealed = parse_sealed(&text)?;
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        book.check_anchor()?;
        let newest = book.row().map(|row| row.version).ok_or(SyncError::NotAllowed {
            what: "open a team secret before this device holds the team key",
        })?;
        check_open_kv(sealed.kv, None, newest, None)?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        let key = secrets::team_key(self, team, &book, &mut facts, sealed.kv, newest).await?;
        let opened = open_envelope(&key, self.origin(), Scope::Team(team), envelope, &sealed)?;
        Ok(OpenedEnvelope {
            secret: opened.secret,
            dest: from_json(&opened.dest)?,
            kv: sealed.kv,
            since: since_of(opened.since, sealed.kv),
        })
    }

    // Every envelope held under a version a removed party could read, a reader of version w reading every version up
    // to w through the rings. A removed party is an account that no longer holds the team key, or the devices an
    // account left behind when its `av` moved past the one a wrap names, as a device removal does (0056, Teams, Old
    // data). A replace moves the `av` too, so the list can hold more than a removal exposed, never less. An envelope
    // counts by the version of the copy the server last gave this device, or by the `since` of any copy `held` gives:
    // a value first sealed under such a version stays listed once it is sealed again (0101).
    pub(super) async fn readable_by_removed(
        &self,
        scope: ScopeName,
        held: &[HeldEnvelope],
    ) -> Result<Vec<EnvelopeId>, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Err(SyncError::NotAllowed {
                what: "list credentials to rotate outside a team",
            });
        };
        // Key tables still being rebuilt hold no versions yet, which would read as no one removed.
        self.may_handle_secrets()?;
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        let Some(row) = book.row().cloned() else {
            return Ok(Vec::new());
        };
        let pulled: Vec<(EnvelopeId, Version)> = txn
            .scan(&RowRange::Scope(Table::KeyEnvelopes, scope))
            .await?
            .iter()
            .filter_map(|row| match row {
                Row::KeyEnvelope(row) => EnvelopeId::parse(&row.record_id).ok().map(|id| (id, row.kv)),
                _ => None,
            })
            .collect();
        let current = holder_accounts(&row.holders);
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        let versions: Vec<Version> = book
            .versions()
            .map(|record| record.key.version)
            .filter(|version| *version <= row.version)
            .collect();
        let mut limit = None;
        for version in versions {
            if read_by_removed(&book, &mut facts, &current, version).await? {
                limit = limit.max(Some(version));
            }
        }
        let Some(limit) = limit else {
            return Ok(Vec::new());
        };
        // A copy is judged only once this device reads the key it holds now: one that cannot is no answer, never an
        // empty list.
        let judged = pulled
            .iter()
            .any(|(envelope, kv)| *kv > limit && held.iter().any(|copy| copy.id == *envelope));
        if judged {
            secrets::team_key(self, team, &book, &mut facts, row.version, row.version).await?;
        }
        let mut listed = Vec::new();
        for (envelope, kv) in pulled {
            let mut exposed = kv <= limit;
            for copy in held.iter().filter(|copy| copy.id == envelope) {
                if exposed {
                    break;
                }
                exposed = self
                    .held_since(team, &book, &mut facts, row.version, copy)
                    .await?
                    .is_some_and(|since| since <= limit);
            }
            if exposed {
                listed.push(envelope);
            }
        }
        Ok(listed)
    }

    // The version a held copy's value was first sealed under. None for a copy this device cannot open, as one under a
    // version this account was not given: it tells nothing, and the envelope counts by its other copies.
    async fn held_since(
        &self,
        team: TeamId,
        book: &TeamBook,
        facts: &mut dyn TeamFacts,
        newest: Version,
        copy: &HeldEnvelope,
    ) -> Result<Option<Version>, SyncError> {
        let Some(sealed) = serde_json::to_vec(&copy.fields)
            .ok()
            .and_then(|text| parse_sealed(&text).ok())
            .filter(|sealed| sealed.kv <= newest)
        else {
            return Ok(None);
        };
        let key = match secrets::team_key(self, team, book, facts, sealed.kv, newest).await {
            Ok(key) => key,
            Err(error @ (SyncError::NotAllowed { .. } | SyncError::Keys(_))) => {
                tracing::debug!(code = error.code(), "a held team envelope's version does not open here");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Ok(open_envelope(&key, self.origin(), Scope::Team(team), &copy.id, &sealed)
            .map_err(|error| tracing::debug!(code = error.code(), "a held team envelope did not open to list"))
            .ok()
            .map(|opened| since_of(opened.since, sealed.kv)))
    }
}

// No value is sealed under a version above the envelope's own, so a `since` above it reads as that one.
fn since_of(since: Option<Version>, kv: Version) -> Version {
    since.map_or(kv, |since| since.min(kv))
}

async fn read_by_removed(
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    current: &BTreeSet<AccountId>,
    version: Version,
) -> Result<bool, SyncError> {
    let mut readers: Vec<(AccountId, Version)> = book
        .wraps_of(version)
        .filter_map(|wrap| match wrap.target.recipient {
            Recipient::Account(account) => Some((account, wrap.target.recipient_version)),
            Recipient::Device(_) => None,
        })
        .collect();
    if let Some(record) = book.version_record(version) {
        readers.push((record.signer, record.signer_av));
    }
    for (account, av) in readers {
        // Any certificate the team holds counts, whatever its IK, so a reset still under an open alert shows too.
        let newest = facts
            .chain(account)
            .await?
            .iter()
            .map(|certificate| certificate.av)
            .max();
        if !current.contains(&account) || newest.is_some_and(|newest| av < newest) {
            return Ok(true);
        }
    }
    Ok(false)
}
