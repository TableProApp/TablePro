// The move back to iCloud (0054, Moving between providers, Back to iCloud): after a last service pull, each record the
// person deleted on the service that this device's CloudKit base still names is fetched from the zone, and deleted
// there when its content still equals that base. A `policy` tombstone deletes nothing, since the device keeps its copy
// of what a policy removed (0051), and a copy another device changed on iCloud stays, as a content edit wins.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_records::merge::changes_content;
use tablepro_records::record_id::shortened;
use tablepro_records::schema::schema;

use super::{Mover, icloud_file};
use crate::api::cloudkit::{CloudKitFailure, CloudKitFetched, CloudKitOutcome, CloudKitTransport};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::state::{Row, RowKey, RowRange, StateStore, StateTxn, Table};
use crate::cloudkit::NamedCalls;
use crate::cloudkit::fetch::{SCOPE, wire_fields};
use tablepro_records::cloudkit::record_name;

pub(super) struct MoveBack {
    transport: Option<Arc<dyn CloudKitTransport>>,
    account: String,
    state: Option<Arc<dyn StateStore>>,
    // The zone's records to delete, by name.
    deletions: Vec<Deletion>,
    // The ids the device's personal stores hold, as the zone names them.
    held: HashSet<RecordKey>,
}

// A record the person deleted on the service whose zone copy still has the content of this device's CloudKit base.
struct Deletion {
    name: String,
    // The key of its CloudKit base.
    key: RecordKey,
    base: serde_json::Value,
}

impl Deletion {
    // The zone's copy, read right before the call that deletes it, still has the base's content. One the zone no longer
    // holds goes too, so its base does; one this build cannot read stays.
    fn holds(&self, copies: &Copies) -> bool {
        let Some(kind) = self.key.kind.known() else {
            return false;
        };
        match copies.get(&self.name) {
            None => true,
            Some(None) => false,
            Some(Some(copy)) => !changes_content(&schema(kind), &self.base, copy),
        }
    }
}

impl MoveBack {
    pub(super) fn len(&self) -> usize {
        self.deletions.len()
    }

    // CloudKit deletes without a change tag, so an edit saved between a fetch and the deletion after it is lost, as for
    // any iCloud deletion. Each call's records are fetched again right before it, which keeps that window to one round
    // trip per call however many calls the move back takes, and a copy changed since the plan stays. Each call's
    // deletions are committed before the next goes, so a move back that stops short asks again only for what is left.
    pub(super) async fn delete(&self, fence: &super::MoveFence<'_>) -> Result<(), SyncError> {
        let (Some(transport), Some(state)) = (&self.transport, &self.state) else {
            return Ok(());
        };
        let names: Vec<String> = self.deletions.iter().map(|deletion| deletion.name.clone()).collect();
        let by_name: HashMap<&str, &Deletion> = self
            .deletions
            .iter()
            .map(|deletion| (deletion.name.as_str(), deletion))
            .collect();
        let mut failed = None;
        let mut calls = NamedCalls::new(&names);
        while let Some(call) = calls.next() {
            fence.check().await?;
            // The fetch and the deletion name the same records, so a call CloudKit finds too large goes again in halves
            // whole.
            let copies = match copies_in_one_call(transport.as_ref(), &self.account, call.clone()).await {
                Ok(copies) => copies,
                Err(SyncError::CloudKit(CloudKitFailure::LimitExceeded)) if call.len() > 1 => {
                    calls.halve(call);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let going: Vec<String> = call
                .iter()
                .filter(|name| {
                    by_name
                        .get(name.as_str())
                        .is_some_and(|deletion| deletion.holds(&copies))
                })
                .cloned()
                .collect();
            if going.is_empty() {
                continue;
            }
            let outcomes = match transport.modify(self.account.clone(), Vec::new(), going).await {
                Ok(outcomes) => outcomes,
                Err(CloudKitFailure::LimitExceeded) if call.len() > 1 => {
                    calls.halve(call);
                    continue;
                }
                Err(failure) => return Err(failure.into()),
            };
            let mut txn = state.begin().await?;
            for outcome in outcomes {
                match outcome {
                    CloudKitOutcome::Deleted { name } | CloudKitOutcome::UnknownItem { name } => {
                        if let Some(deletion) = by_name.get(name.as_str()) {
                            txn.delete(&RowKey::Base(deletion.key.clone())).await?;
                        }
                    }
                    CloudKitOutcome::Failed { code, .. } => failed = Some(code),
                    CloudKitOutcome::Saved { .. } | CloudKitOutcome::ServerChanged { .. } => {}
                }
            }
            let _held = fence.hold().await?;
            txn.commit().await?;
        }
        // What did go is settled above; the rest is the person's to try again.
        match failed {
            Some(code) => Err(CloudKitFailure::Other { code }.into()),
            None => Ok(()),
        }
    }

    // The ids the personal stores hold once personal sync rests, so a pass that ran between the plan and the fence
    // leaves no base behind for a record it took off this device.
    pub(super) async fn held_now(&mut self, service: &crate::service::ServiceSync) -> Result<(), SyncError> {
        self.held = held_in_zone(service).await?;
        Ok(())
    }

    // Nothing but what the person confirmed may go from the zone.
    pub(super) async fn keep_the_rest(&self, fence: &super::MoveFence<'_>) -> Result<(), SyncError> {
        let Some(state) = &self.state else {
            return Ok(());
        };
        let mut txn = state.begin().await?;
        reopen_for_icloud(txn.as_mut(), &self.held).await?;
        let _held = fence.hold().await?;
        txn.commit().await?;
        Ok(())
    }
}

// The iCloud file a move to TablePro Sync marked syncs on iCloud again, from a fetch that reads the zone whole. Any
// CloudKit base the device's stores lack (`held`, by the ids the zone names records with), whatever the service did
// meanwhile, loses its base, so the iCloud engine sends no deletion the person did not confirm, and that fetch brings
// the record back.
pub(crate) async fn reopen_for_icloud(txn: &mut dyn StateTxn, held: &HashSet<RecordKey>) -> Result<(), SyncError> {
    for row in txn.scan(&RowRange::Scope(Table::Bases, ScopeName::Personal)).await? {
        if let Row::Base(base) = row
            && !held.contains(&base.key)
        {
            txn.delete(&RowKey::Base(base.key)).await?;
        }
    }
    txn.delete(&RowKey::Move).await?;
    if let Some(Row::Scope(mut scope)) = txn.get(&RowKey::Scope(SCOPE)).await? {
        scope.cursor = None;
        txn.put(Row::Scope(scope)).await?;
    }
    Ok(())
}

// The ids the device's personal stores hold, as the zone names them.
pub(crate) async fn held_in_zone(service: &crate::service::ServiceSync) -> Result<HashSet<RecordKey>, SyncError> {
    Ok(service
        .personal_ids()
        .await?
        .into_iter()
        .flat_map(|(kind, ids)| {
            ids.into_iter()
                .map(move |id| RecordKey::new(ScopeName::Personal, kind, shortened(kind, id)))
        })
        .collect())
}

// The zone's copy of each record one call names, by name: its core fields, or None for one this build cannot read. A
// record the zone no longer holds has no entry.
type Copies = HashMap<String, Option<serde_json::Value>>;

async fn copies_in_one_call(
    transport: &dyn CloudKitTransport,
    account: &str,
    names: Vec<String>,
) -> Result<Copies, SyncError> {
    let mut copies = HashMap::new();
    for answer in transport.fetch_records(account.to_owned(), names).await? {
        match answer {
            CloudKitFetched::Found { record } => {
                let fields = wire_fields(&record).map(|(_, fields)| fields);
                copies.insert(record.name, fields);
            }
            CloudKitFetched::Missing { .. } => {}
            CloudKitFetched::Failed { code, .. } => return Err(CloudKitFailure::Other { code }.into()),
        }
    }
    Ok(copies)
}

// As `copies_in_one_call`, over as many calls as the names take.
async fn zone_copies(transport: &dyn CloudKitTransport, account: &str, names: &[String]) -> Result<Copies, SyncError> {
    let mut copies = HashMap::new();
    let mut calls = NamedCalls::new(names);
    while let Some(call) = calls.next() {
        match copies_in_one_call(transport, account, call.clone()).await {
            Ok(fetched) => copies.extend(fetched),
            Err(SyncError::CloudKit(CloudKitFailure::LimitExceeded)) if call.len() > 1 => calls.halve(call),
            Err(error) => return Err(error),
        }
    }
    Ok(copies)
}

impl Mover {
    pub(super) async fn move_back(&self) -> Result<MoveBack, SyncError> {
        if self.parts.icloud.is_some() {
            return Err(SyncError::NotAllowed {
                what: "move back to iCloud while iCloud is the provider",
            });
        }
        let transport = Arc::clone(self.transport()?);
        self.parts.service.run_pass(PassReason::Person).await?;
        let nothing = |account: String| MoveBack {
            transport: None,
            account,
            state: None,
            deletions: Vec::new(),
            held: HashSet::new(),
        };
        let Some(account) = self.parts.icloud_account.clone() else {
            return Ok(nothing(String::new()));
        };
        // Another Apple ID signed in meanwhile starts from a full fetch of its own zone, so nothing of this file applies.
        let signed_in = transport
            .account_status()
            .await
            .map_err(SyncError::from)?
            .user_record_name;
        if signed_in != account {
            return Ok(nothing(account));
        }
        let state = self.parts.files.open(icloud_file(&account)).await?;
        let mut asked: Vec<(String, RecordKey, serde_json::Value)> = Vec::new();
        let mut txn = state.begin().await?;
        for key in self.parts.service.deleted_by_the_person().await? {
            let Some(kind) = key.kind.known() else { continue };
            let named = RecordKey::new(ScopeName::Personal, kind, shortened(kind, key.record_id.clone()));
            let (Some(Row::Base(base)), Some(name)) = (
                txn.get(&RowKey::Base(named.clone())).await?,
                record_name(kind, &named.record_id),
            ) else {
                continue;
            };
            if let Some(fields) = base.fields {
                asked.push((name, named, fields));
            }
        }
        drop(txn);
        let names: Vec<String> = asked.iter().map(|(name, ..)| name.clone()).collect();
        let copies = zone_copies(transport.as_ref(), &account, &names).await?;
        // A record the zone no longer holds has nothing left to delete there.
        let deletions = asked
            .into_iter()
            .map(|(name, key, base)| Deletion { name, key, base })
            .filter(|deletion| copies.contains_key(&deletion.name) && deletion.holds(&copies))
            .collect();
        let held = held_in_zone(&self.parts.service).await?;
        Ok(MoveBack {
            transport: Some(transport),
            account,
            state: Some(state),
            deletions,
            held,
        })
    }
}
