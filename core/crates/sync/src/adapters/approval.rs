// The approval queue (0044, Fields a pull applies only with approval; 0054, Rules for both providers; 0061, 2), in team
// scopes only (0114, Approvals). A pulled change to an approval-required member never lands in the store: the store
// keeps the device's value and the pulled one waits for the person on this device. A rejection keeps the device's value
// as a local override, which never goes up. The diff leaves both out, so the device never pushes its old value back
// over the pulled one. A row holds its member back only while the store keeps the value the row held back: the person's
// own later edit goes up as any edit does, and the write the server takes ends the row (0085). A record new to the
// device that has a member waiting is held whole until each one is decided, since a connection with no host is no
// connection. The check is against what the store holds, so a value the device applied before it ran the engine counts
// as approved and the upgrade asks nothing new.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_records::Kind;
use tablepro_records::merge::Merged;

use super::carry::holds;
use super::fields::{Rule, get, members, set};
use crate::api::adapter::{LocalChange, LocalRecords, RecordAdapter};
use crate::api::control::{PendingApproval, RecordApproval, approval_digest, record_approval_digest};
use crate::api::error::{AdapterError, SyncError};
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{
    ApprovalDecision, ApprovalRow, HeldReason, HeldRow, Row, RowKey, RowRange, Standing, StateStore, StateTxn, Table,
};
use crate::engine::{Adapters, Fence};

// What the store takes of a pulled record, and the queue's rows for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Split {
    // The pulled record with each waiting member at the device's value, and what the device keeps to itself put back.
    pub fields: Value,
    // A record the store does not hold with a member still waiting or refused: it stays out of the store.
    pub hold: bool,
    pub put: Vec<ApprovalRow>,
    // Members whose row goes: settled, or no longer pulled.
    pub clear: Vec<String>,
}

fn pulled_value(value: Option<&Value>) -> Value {
    value.cloned().unwrap_or(Value::Null)
}

fn as_member(value: &Value) -> Option<Value> {
    (!value.is_null()).then(|| value.clone())
}

// Only a team's values ask the person (0114, Approvals). A personal row is one a build before it left, which the next
// pass settles, or a later one when the store cannot be read: no review lists, counts or decides it meanwhile.
fn asks(key: &RecordKey) -> bool {
    matches!(key.scope, ScopeName::Team(_))
}

// Whether the row still holds its member back in `copy`, the store's copy of the record: a waiting or refused row whose
// member the store keeps at the value the row held back. One a build before 0085 wrote holds whatever the store holds.
pub fn holds_back(row: &ApprovalRow, copy: Option<&Value>) -> bool {
    match &row.decision {
        ApprovalDecision::Approved | ApprovalDecision::Restored { .. } => false,
        decision => decision
            .held_back()
            .is_none_or(|kept| *kept == pulled_value(get(copy, &row.field))),
    }
}

// The row with `held` as the value it holds back, keeping its decision.
fn holding(row: &ApprovalRow, held: Value) -> ApprovalRow {
    let decision = match &row.decision {
        ApprovalDecision::Rejected { .. } => ApprovalDecision::Rejected { local: held },
        ApprovalDecision::Waiting { .. } => ApprovalDecision::Waiting { kept: Some(held) },
        ApprovalDecision::Approved => ApprovalDecision::Approved,
        ApprovalDecision::Restored { .. } => ApprovalDecision::Restored { kept: held },
    };
    ApprovalRow {
        decision,
        ..row.clone()
    }
}

// The copy with each member a row holds back in `stored` at the value the row asks about, as the pull merged it, so a
// split of it keeps those rows instead of taking the store's old value for an edit. A member the person set since stays
// theirs. `skip` names members another answer decides.
pub fn as_pulled(fields: &mut Value, rows: &[ApprovalRow], stored: Option<&Value>, skip: impl Fn(&str) -> bool) {
    for row in rows.iter().filter(|row| holds_back(row, stored) && !skip(&row.field)) {
        set(fields, &row.field, as_member(&row.pulled));
    }
}

// How a team conflict stands on a member. Keep Mine or Keep Theirs decides a member the conflict contests, so it never
// waits in the review as well: while the conflict is open the store keeps the device's value, and Keep Theirs takes the
// value the conflict showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contest {
    None,
    Open,
    KeptTheirs,
}

// `stored` is the store's copy, None when it holds none; `merged` what the merge would write; `rows` the queue's rows
// of this record.
pub fn split(kind: Kind, key: &RecordKey, stored: Option<&Value>, merged: &Value, rows: &[ApprovalRow]) -> Split {
    split_under(kind, key, stored, merged, rows, &|_| Contest::None)
}

// As `split`, with `contest` saying how a team conflict stands on each member's pointer.
pub fn split_under(
    kind: Kind,
    key: &RecordKey,
    stored: Option<&Value>,
    merged: &Value,
    rows: &[ApprovalRow],
    contest: &dyn Fn(&str) -> Contest,
) -> Split {
    let mut out = Split {
        fields: merged.clone(),
        ..Split::default()
    };
    let mut seen = BTreeSet::new();
    let mut waiting = false;
    for member in members(kind, key.scope, stored, Some(merged)) {
        let pointer = member.pointer;
        let (old, new) = (get(stored, &pointer), get(Some(merged), &pointer));
        // A member the store has no place for rides on the base, so it never needs the person; the store keeps what
        // it holds, so an adapter that does keep it never takes the pulled value unasked.
        let approval = match member.rule {
            Rule::Applies => continue,
            Rule::Waits(approval) if holds(kind, &pointer) => approval,
            Rule::Stays | Rule::Waits(_) => {
                set(&mut out.fields, &pointer, old.cloned());
                continue;
            }
        };
        seen.insert(pointer.clone());
        let row = rows.iter().find(|row| row.field == pointer);
        if old == new {
            // A merge that kept the person's own later edit says nothing of what the server holds: that row still asks
            // until the server takes the edit, unless the edit is the value it asks about.
            if row.is_some_and(|row| holds_back(row, stored) || row.pulled == pulled_value(old)) {
                out.clear.push(pointer);
            }
            continue;
        }
        match contest(&pointer) {
            Contest::None => {}
            // Only a waiting row would show in the review; a refusal stays for the choice to settle.
            Contest::Open => {
                if row.is_some_and(|row| row.decision.is_waiting()) {
                    out.clear.push(pointer.clone());
                }
                // A record the store lacks lands only whole, so the choice brings it in.
                waiting |= stored.is_none();
                set(&mut out.fields, &pointer, old.cloned());
                continue;
            }
            Contest::KeptTheirs => {
                if row.is_some() {
                    out.clear.push(pointer.clone());
                }
                // A record the store lacks keeps the answer for when the rest of it is decided.
                if stored.is_none() {
                    out.put.push(ApprovalRow {
                        key: key.clone(),
                        field: pointer,
                        pulled: pulled_value(new),
                        decision: ApprovalDecision::Approved,
                    });
                }
                continue;
            }
        }
        let asked_for = |row: &ApprovalRow| row.pulled == pulled_value(new);
        match row {
            // The person already said yes to this value of a record not yet in the store.
            Some(row) if row.decision == ApprovalDecision::Approved && asked_for(row) => continue,
            // Still asked about the store's value as it is now, which the row then holds back, as a row a build before
            // 0085 wrote learns it.
            Some(row) if asked_for(row) => {
                let restored = matches!(row.decision, ApprovalDecision::Restored { .. });
                if !restored && row.decision.held_back() != Some(&pulled_value(old)) {
                    out.put.push(holding(row, pulled_value(old)));
                }
            }
            _ if !approval.waits(old, new) => {
                if row.is_some() {
                    out.clear.push(pointer);
                }
                continue;
            }
            _ => out.put.push(ApprovalRow {
                key: key.clone(),
                field: pointer.clone(),
                pulled: pulled_value(new),
                decision: ApprovalDecision::Waiting {
                    kept: Some(pulled_value(old)),
                },
            }),
        }
        waiting = true;
        set(&mut out.fields, &pointer, old.cloned());
    }
    out.clear.extend(
        rows.iter()
            .filter(|row| !seen.contains(&row.field))
            .map(|row| row.field.clone()),
    );
    out.hold = stored.is_none() && waiting;
    // A pull brought a value the person has not seen, so they decide the record as it is now.
    if out.hold && out.put.iter().any(|put| put.decision.is_waiting()) {
        ask_again(&mut out, rows);
    }
    if !out.hold {
        out.put.retain(|put| put.decision != ApprovalDecision::Approved);
    }
    out
}

// A record new to the device lands only whole, so the values refused with it wait again.
pub fn ask_again(held: &mut Split, rows: &[ApprovalRow]) {
    let again: Vec<ApprovalRow> = rows
        .iter()
        .filter(|row| matches!(row.decision, ApprovalDecision::Rejected { .. }))
        .filter(|row| !held.clear.contains(&row.field) && !held.put.iter().any(|put| put.field == row.field))
        .map(|row| ApprovalRow {
            decision: ApprovalDecision::Waiting {
                kept: Some(Value::Null),
            },
            ..row.clone()
        })
        .collect();
    held.put.extend(again);
}

// A row the person's own later edit released ends once the server holds that edit, as a pull shows it when the answer
// to the push that sent it was lost. `server` is the copy the pull brought.
pub fn taken(split: &mut Split, rows: &[ApprovalRow], stored: Option<&Value>, server: Option<&Value>) {
    let Some(server) = server else {
        return;
    };
    for row in rows.iter().filter(|row| !holds_back(row, stored)) {
        if get(Some(server), &row.field) == get(stored, &row.field) && !split.clear.contains(&row.field) {
            split.put.retain(|put| put.field != row.field);
            split.clear.push(row.field.clone());
        }
    }
}

// The same for a pull that changes nothing else of the record, as a snapshot serving the copy the base holds.
pub fn taken_alone(rows: &[ApprovalRow], stored: Option<&Value>, server: Option<&Value>) -> Split {
    let mut split = Split::default();
    taken(&mut split, rows, stored, server);
    split
}

// What a pull may write once the queue has seen it.
#[derive(Debug, Clone, PartialEq)]
pub enum Gated {
    Apply(Merged),
    // Hold the pulled copy by id with `HeldReason::AwaitingApproval`; the store writes nothing.
    Hold,
}

// The queue's rows of one record.
pub async fn rows_of(txn: &mut dyn StateTxn, key: &RecordKey) -> Result<Vec<ApprovalRow>, SyncError> {
    let rows = txn
        .scan(&RowRange::ScopeKind(Table::Approvals, key.scope, key.kind.clone()))
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| match row {
            Row::Approval(row) if row.key.record_id == key.record_id => Some(row),
            _ => None,
        })
        .collect())
}

// The sides a merge reads, for a pull that settles inside one state transaction, as the CloudKit fetch does: a record
// held whole until the person decides merges as one new to the device, and the device's side has the base's value in
// each member that waits or was refused, so the merge never reads a value the device did not take as its own edit.
// The caller merges these, then passes the result to `gate`.
pub async fn merge_sides(
    txn: &mut dyn StateTxn,
    key: &RecordKey,
    kind: Kind,
    base: Option<&Value>,
    stored: Option<&Value>,
) -> Result<(Option<Value>, Option<Value>), SyncError> {
    if stored.is_none() && awaits(txn, key).await? {
        return Ok((None, None));
    }
    let held: BTreeSet<String> = rows_of(txn, key)
        .await?
        .into_iter()
        .filter(|row| holds_back(row, stored))
        .map(|row| row.field)
        .collect();
    let local = stored.map(|stored| super::local_view(kind, key.scope, stored, base, &held));
    Ok((base.cloned(), local))
}

// Whether the record is held whole until the person decides.
pub async fn awaits(txn: &mut dyn StateTxn, key: &RecordKey) -> Result<bool, SyncError> {
    Ok(matches!(
        txn.get(&RowKey::Held(key.clone())).await?,
        Some(Row::Held(held)) if held.reason == HeldReason::AwaitingApproval
    ))
}

// For a pull that settles inside one state transaction, as the CloudKit fetch does: called with the result of merging
// `merge_sides` before the store's copy is planned, and the copy the pull brought, if any. A deletion clears the
// record's rows; a copy the device keeps as it is, as a contested deletion or an envelope sealed again, passes as it
// came.
pub async fn gate(
    txn: &mut dyn StateTxn,
    key: &RecordKey,
    kind: Kind,
    stored: Option<&Value>,
    merged: Merged,
    server: Option<&Value>,
) -> Result<Gated, SyncError> {
    let rows = rows_of(txn, key).await?;
    let fields = match &merged {
        Merged::Record(fields) | Merged::Contested { record: fields, .. } => fields,
        Merged::Deleted => {
            for row in rows {
                txn.delete(&RowKey::Approval(row.key, row.field)).await?;
            }
            txn.delete(&RowKey::Held(key.clone())).await?;
            return Ok(Gated::Apply(merged));
        }
        Merged::DeletionContested { .. } | Merged::Reseal => return Ok(Gated::Apply(merged)),
    };
    let mut split = split(kind, key, stored, fields, &rows);
    taken(&mut split, &rows, stored, server);
    write(txn, key, &split).await?;
    if split.hold {
        return Ok(Gated::Hold);
    }
    // A record that waited whole and now goes in is no longer held, so no later decision writes the held copy over it.
    if awaits(txn, key).await? {
        txn.delete(&RowKey::Held(key.clone())).await?;
    }
    Ok(Gated::Apply(match merged {
        Merged::Contested { fields, .. } => Merged::Contested {
            record: split.fields,
            fields,
        },
        _ => Merged::Record(split.fields),
    }))
}

pub async fn write(txn: &mut dyn StateTxn, key: &RecordKey, split: &Split) -> Result<(), SyncError> {
    for field in &split.clear {
        txn.delete(&RowKey::Approval(key.clone(), field.clone())).await?;
    }
    for row in &split.put {
        txn.put(Row::Approval(row.clone())).await?;
    }
    Ok(())
}

// The waiting and refused rows of each record of a scope, whose members the diff leaves at the base's value while the
// store keeps the value each row held back.
#[derive(Debug, Clone, Default)]
pub struct Held(BTreeMap<(KindName, String), Vec<ApprovalRow>>);

impl Held {
    // The members the rows still hold back in `copy`, the store's copy of the record.
    pub fn members(&self, kind: &KindName, record_id: &str, copy: Option<&Value>) -> BTreeSet<String> {
        self.rows(kind, record_id)
            .filter(|row| holds_back(row, copy))
            .map(|row| row.field.clone())
            .collect()
    }

    // Whether the person refused a value of the record; None when nothing of it was ever asked and not approved.
    pub fn refused(&self, kind: &KindName, record_id: &str) -> Option<bool> {
        let mut rows = self.rows(kind, record_id).peekable();
        rows.peek()?;
        Some(rows.any(|row| matches!(row.decision, ApprovalDecision::Rejected { .. })))
    }

    // Every member a row waits on or was refused for, whatever the store holds now.
    pub fn asked(&self, kind: &KindName, record_id: &str) -> BTreeSet<String> {
        self.rows(kind, record_id).map(|row| row.field.clone()).collect()
    }

    // `copy` with each member a row asks about at the value the row held back, as the store held it before the person's
    // own later edit; a row that does not know it keeps the copy's.
    pub fn as_held_back(&self, kind: &KindName, record_id: &str, copy: &Value) -> Value {
        let mut out = copy.clone();
        for row in self.rows(kind, record_id) {
            if let Some(kept) = row.decision.held_back() {
                set(&mut out, &row.field, as_member(kept));
            }
        }
        out
    }

    // `copy` with every value a row still holds back in it.
    pub fn with_held_back(&self, kind: &KindName, record_id: &str, copy: &Value) -> Value {
        let mut out = copy.clone();
        for row in self.rows(kind, record_id).filter(|row| holds_back(row, Some(copy))) {
            set(&mut out, &row.field, as_member(&row.pulled));
        }
        out
    }

    pub fn contains(&self, kind: &KindName, record_id: &str) -> bool {
        self.0.contains_key(&(kind.clone(), record_id.to_owned()))
    }

    pub fn records(&self) -> impl Iterator<Item = &(KindName, String)> {
        self.0.keys()
    }

    pub fn rows(&self, kind: &KindName, record_id: &str) -> impl Iterator<Item = &ApprovalRow> {
        self.0.get(&(kind.clone(), record_id.to_owned())).into_iter().flatten()
    }
}

pub async fn held_members(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<Held, SyncError> {
    let mut held: BTreeMap<(KindName, String), Vec<ApprovalRow>> = BTreeMap::new();
    for row in txn.scan(&RowRange::Scope(Table::Approvals, scope)).await? {
        let Row::Approval(row) = row else { continue };
        if row.decision == ApprovalDecision::Approved {
            continue;
        }
        held.entry((row.key.kind.clone(), row.key.record_id.clone()))
            .or_default()
            .push(row);
    }
    Ok(Held(held))
}

// The rows of a record a write the server took answered: each member the write moved off the base it was diffed
// against. A member a row still held went up at the base's value, so only the person's own later edit moves one.
pub async fn answered(
    txn: &mut dyn StateTxn,
    key: &RecordKey,
    sent: &Value,
    base: Option<&Value>,
) -> Result<(), SyncError> {
    for row in rows_of(txn, key).await? {
        if row.decision != ApprovalDecision::Approved && get(Some(sent), &row.field) != get(base, &row.field) {
            txn.delete(&RowKey::Approval(row.key, row.field)).await?;
        }
    }
    Ok(())
}

// The restores of a scope that did not go up are dropped, so each value they answered asks again.
pub async fn ask_restored(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<(), SyncError> {
    for row in txn.scan(&RowRange::Scope(Table::Approvals, scope)).await? {
        if let Row::Approval(
            row @ ApprovalRow {
                decision: ApprovalDecision::Restored { .. },
                ..
            },
        ) = row
        {
            let kept = row.decision.held_back().cloned();
            txn.put(Row::Approval(ApprovalRow {
                decision: ApprovalDecision::Waiting { kept },
                ..row
            }))
            .await?;
        }
    }
    Ok(())
}

// The values of a record refused whole wait again, so the review lists it once more.
pub async fn ask_refused(txn: &mut dyn StateTxn, key: &RecordKey) -> Result<(), SyncError> {
    if !awaits(txn, key).await? {
        return Ok(());
    }
    for row in rows_of(txn, key).await? {
        if matches!(row.decision, ApprovalDecision::Rejected { .. }) {
            txn.put(Row::Approval(ApprovalRow {
                decision: ApprovalDecision::Waiting {
                    kept: Some(Value::Null),
                },
                ..row
            }))
            .await?;
        }
    }
    Ok(())
}

// What the person calls a record: its name, else its settings category.
fn display_name(fields: &Value) -> Option<String> {
    ["name", "category"]
        .into_iter()
        .find_map(|member| fields.get(member).and_then(Value::as_str))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    // Records with at least one value waiting.
    pub records: u32,
    // SHA-256 over every waiting value, so a listener hears of a change the count alone would hide.
    pub mark: [u8; 32],
}

// Over the rows the caller shows, in the state file's order.
pub fn tally<'a>(rows: impl Iterator<Item = &'a ApprovalRow>) -> Tally {
    let mut records = BTreeSet::new();
    let mut hasher = Sha256::new();
    for row in rows.filter(|row| row.decision.is_waiting() && asks(&row.key)) {
        for part in [
            row.key.scope.to_string().as_str(),
            row.key.kind.as_str(),
            row.key.record_id.as_str(),
            row.field.as_str(),
        ] {
            hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
            hasher.update(part.as_bytes());
        }
        hasher.update(approval_digest(&row.pulled));
        records.insert(&row.key);
    }
    Tally {
        records: u32::try_from(records.len()).unwrap_or(u32::MAX),
        mark: hasher.finalize().into(),
    }
}

// The store's copy of a record an approval waits on.
enum StoreCopy {
    Held { fields: Value, standing: Standing },
    Unreadable,
    Gone,
}

impl StoreCopy {
    fn of(records: &LocalRecords, record_id: &str) -> Self {
        if records.unreadable.iter().any(|unreadable| unreadable == record_id) {
            return Self::Unreadable;
        }
        records
            .records
            .iter()
            .find(|record| record.record_id == record_id)
            .map_or(Self::Gone, |record| Self::Held {
                fields: record.fields.clone(),
                standing: record.standing,
            })
    }

    // A record this device keeps to itself takes nothing a pull brings (0054, Rules for both providers).
    fn kept_here(&self) -> bool {
        matches!(
            self,
            Self::Held {
                standing: Standing::LocalOnly,
                ..
            }
        )
    }
}

// The `legacy_mirror` items a build before 0114 kept of an iCloud record's copy from before the pull that started its
// wait, which no mirror reads now.
const PRIOR: &str = "prior/";

// Where the personal rows a build before 0114 left are settled (0114, Approvals).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Earlier {
    // iCloud: what waited and each record held whole land, as Approve does, and a refusal goes, so the value it kept
    // goes up as the person's edit.
    Land,
    // TablePro Sync: a server that could write those values wrote them, so nothing lands. The start-over sends the
    // device's own.
    Drop,
}

// The personal rows a build before 0114 left.
#[derive(Default)]
struct Left {
    rows: BTreeMap<RecordKey, Vec<ApprovalRow>>,
    held: BTreeMap<RecordKey, HeldRow>,
    prior: Vec<String>,
}

impl Left {
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.held.is_empty() && self.prior.is_empty()
    }
}

// The person's side of the queue, over one state file and its stores.
pub struct Queue<'a> {
    pub state: &'a Arc<dyn StateStore>,
    pub adapters: &'a Adapters,
    // Checked before each store write and commit, so a provider stop keeps a decision out (P1-M4).
    pub fence: &'a dyn Fence,
}

impl Queue<'_> {
    fn adapter(&self, key: &RecordKey) -> Option<Arc<dyn RecordAdapter>> {
        let kind = key.kind.known()?;
        self.adapters
            .in_scope(key.scope)
            .into_iter()
            .find(|adapter| adapter.kind() == kind)
    }

    async fn copy(&self, key: &RecordKey) -> Result<StoreCopy, SyncError> {
        let Some(adapter) = self.adapter(key) else {
            return Ok(StoreCopy::Gone);
        };
        Ok(StoreCopy::of(&adapter.records(key.scope).await?, &key.record_id))
    }

    // The copies of these records, each store read once. A store that cannot be read now names none of its records,
    // which keep their rows as they are.
    async fn copies(&self, keys: &BTreeSet<RecordKey>) -> BTreeMap<RecordKey, StoreCopy> {
        let mut read: BTreeMap<(ScopeName, KindName), Option<LocalRecords>> = BTreeMap::new();
        let mut out = BTreeMap::new();
        for key in keys {
            let group = (key.scope, key.kind.clone());
            if !read.contains_key(&group) {
                let records = match self.adapter(key) {
                    Some(adapter) => match adapter.records(key.scope).await {
                        Ok(records) => Some(records),
                        Err(error) => {
                            tracing::debug!(
                                code = error.code(),
                                "a store the queue reads before a pass did not read"
                            );
                            None
                        }
                    },
                    None => Some(LocalRecords::default()),
                };
                read.insert(group.clone(), records);
            }
            if let Some(Some(records)) = read.get(&group) {
                out.insert(key.clone(), StoreCopy::of(records, &key.record_id));
            }
        }
        out
    }

    // One entry per record with a value waiting, its values in the state file's order, which `decide_record` reads
    // them in too.
    pub async fn waiting(&self) -> Result<Vec<RecordApproval>, SyncError> {
        let mut txn = self.state.begin().await?;
        let rows = txn.scan(&RowRange::Table(Table::Approvals)).await?;
        let mut grouped: BTreeMap<RecordKey, Vec<ApprovalRow>> = BTreeMap::new();
        for row in rows {
            let Row::Approval(row) = row else { continue };
            if row.decision.is_waiting() && asks(&row.key) {
                grouped.entry(row.key.clone()).or_default().push(row);
            }
        }
        let mut pulled_copies = BTreeMap::new();
        for key in grouped.keys() {
            if let Some(Row::Held(held)) = txn.get(&RowKey::Held(key.clone())).await?
                && held.reason == HeldReason::AwaitingApproval
            {
                pulled_copies.insert(key.clone(), held.record.fields);
            }
        }
        drop(txn);
        let mut out = Vec::new();
        for (key, rows) in grouped {
            let stored = match self.copy(&key).await? {
                copy if copy.kept_here() => continue,
                StoreCopy::Held { fields, .. } => Some(fields),
                StoreCopy::Unreadable | StoreCopy::Gone => None,
            };
            let held = pulled_copies.remove(&key);
            let fields: Vec<PendingApproval> = rows
                .into_iter()
                .map(|row| PendingApproval {
                    current: get(stored.as_ref(), &row.field).cloned(),
                    digest: approval_digest(&row.pulled),
                    field: row.field,
                    pulled: row.pulled,
                })
                .collect();
            let name = stored
                .as_ref()
                .or(held.as_ref().and_then(Option::as_ref))
                .and_then(display_name);
            out.push(RecordApproval {
                new_record: held.is_some() && stored.is_none(),
                digest: record_approval_digest(&fields),
                key,
                name,
                fields,
            });
        }
        Ok(out)
    }

    // `seen` names the value the person was shown. A pull that changed it since leaves nothing decided, and the person
    // is asked about the new value (0066, Rules).
    pub async fn decide(&self, key: &RecordKey, field: &str, seen: [u8; 32], approve: bool) -> Result<(), SyncError> {
        if !asks(key) {
            return Err(SyncError::Unknown { what: "approval" });
        }
        let mut txn = self.state.begin().await?;
        let Some(Row::Approval(row)) = txn.get(&RowKey::Approval(key.clone(), field.to_owned())).await? else {
            return Err(SyncError::Unknown { what: "approval" });
        };
        if approval_digest(&row.pulled) != seen {
            return Err(SyncError::Changed { what: "approval" });
        }
        drop(txn);
        self.decide_rows(key, vec![row], approve).await
    }

    // Every value of the record that waits, as `waiting` listed them under `seen`.
    pub async fn decide_record(&self, key: &RecordKey, seen: [u8; 32], approve: bool) -> Result<(), SyncError> {
        if !asks(key) {
            return Err(SyncError::Unknown { what: "approval" });
        }
        let mut txn = self.state.begin().await?;
        let rows: Vec<ApprovalRow> = rows_of(txn.as_mut(), key)
            .await?
            .into_iter()
            .filter(|row| row.decision.is_waiting())
            .collect();
        drop(txn);
        if rows.is_empty() {
            return Err(SyncError::Unknown { what: "approval" });
        }
        let listed: Vec<PendingApproval> = rows
            .iter()
            .map(|row| PendingApproval {
                field: row.field.clone(),
                pulled: row.pulled.clone(),
                digest: approval_digest(&row.pulled),
                current: None,
            })
            .collect();
        if record_approval_digest(&listed) != seen {
            return Err(SyncError::Changed { what: "approval" });
        }
        self.decide_rows(key, rows, approve).await
    }

    // Each write lands on the copy read just before it, so a store that checks its writes against its last read still
    // refuses one the person's own edit made stale. A take-up ends the wait whole, so the next turn decides a stored
    // record; one that met a copy changed between its reads leaves the wait, and the next turn reads the copy again.
    async fn decide_rows(&self, key: &RecordKey, mut rows: Vec<ApprovalRow>, approve: bool) -> Result<(), SyncError> {
        for _ in 0..3 {
            let mut txn = self.state.begin().await?;
            let held = match txn.get(&RowKey::Held(key.clone())).await? {
                Some(Row::Held(held)) if held.reason == HeldReason::AwaitingApproval => Some(held),
                _ => None,
            };
            drop(txn);
            let adapter = self.adapter(key);
            let stored = match (self.copy(key).await?, held) {
                // One the store holds but cannot read is still the device's: no decision lands on it, and the rows
                // wait until it reads again.
                (StoreCopy::Unreadable, _) => {
                    return Err(AdapterError::Unreadable {
                        detail: "the record an approval waits on".to_owned(),
                    }
                    .into());
                }
                (copy, _) if copy.kept_here() => return self.drop_kept_here(key).await,
                (StoreCopy::Held { .. }, Some(_)) => {
                    self.take_up(key).await?;
                    rows = self.still_waiting(key, &rows).await?;
                    if rows.is_empty() {
                        return Ok(());
                    }
                    continue;
                }
                (StoreCopy::Held { fields, .. }, None) => Some(fields),
                (StoreCopy::Gone, Some(held)) => {
                    return self.decide_held(key, rows, held.record.fields, approve).await;
                }
                (StoreCopy::Gone, None) => None,
            };
            return self.decide_stored(key, stored, adapter, rows, approve).await;
        }
        Err(SyncError::Changed { what: "approval" })
    }

    // The rows a decision named that still wait, as the state file holds them now.
    async fn still_waiting(&self, key: &RecordKey, named: &[ApprovalRow]) -> Result<Vec<ApprovalRow>, SyncError> {
        let mut txn = self.state.begin().await?;
        Ok(rows_of(txn.as_mut(), key)
            .await?
            .into_iter()
            .filter(|row| named.iter().any(|named| named.field == row.field) && row.decision.is_waiting())
            .collect())
    }

    async fn decide_stored(
        &self,
        key: &RecordKey,
        stored: Option<Value>,
        adapter: Option<Arc<dyn RecordAdapter>>,
        rows: Vec<ApprovalRow>,
        approve: bool,
    ) -> Result<(), SyncError> {
        let mut txn = self.state.begin().await?;
        match (stored, adapter) {
            (Some(mut fields), Some(adapter)) if approve => {
                for row in &rows {
                    set(&mut fields, &row.field, as_member(&row.pulled));
                }
                // The store first: a crash before the state commits leaves rows that a later pull clears.
                self.fence.check()?;
                adapter
                    .apply(
                        key.scope,
                        vec![LocalChange::Put {
                            record_id: key.record_id.clone(),
                            fields,
                        }],
                    )
                    .await?;
                for row in rows {
                    txn.delete(&RowKey::Approval(row.key, row.field)).await?;
                }
            }
            // A refusal keeps the value the row held back, so one the person set since still goes up as their edit,
            // and a discard of that edit puts the kept value back rather than the pulled one.
            (Some(fields), Some(_)) => {
                let open = |row: &ApprovalRow| !matches!(row.decision, ApprovalDecision::Restored { .. });
                for mut row in rows.into_iter().filter(open) {
                    let local = row
                        .decision
                        .held_back()
                        .cloned()
                        .unwrap_or_else(|| pulled_value(get(Some(&fields), &row.field)));
                    row.decision = ApprovalDecision::Rejected { local };
                    txn.put(Row::Approval(row)).await?;
                }
            }
            // The store no longer holds the record: nothing is left to decide.
            _ => {
                for row in rows {
                    txn.delete(&RowKey::Approval(row.key, row.field)).await?;
                }
            }
        }
        self.fence.check()?;
        txn.commit().await?;
        Ok(())
    }

    // A copy this device made under the id of a record held whole, as a settings category the person changed here
    // before the review, is the device's record from then on (0107). The wait whole ends, what the person approved
    // while it lasted lands on the copy, and each value still asked about or refused holds back the copy's own, as a
    // pull leaves the rows of a record the store holds. A value the copy already holds leaves nothing to ask. The copy
    // is read here, just before the write; the store first, so a crash before the state commits takes it up again.
    async fn take_up(&self, key: &RecordKey) -> Result<(), SyncError> {
        let Some(adapter) = self.adapter(key) else {
            return Ok(());
        };
        let mut fields = match StoreCopy::of(&adapter.records(key.scope).await?, &key.record_id) {
            copy if copy.kept_here() => return self.drop_kept_here(key).await,
            StoreCopy::Held { fields, .. } => fields,
            StoreCopy::Unreadable | StoreCopy::Gone => return Ok(()),
        };
        let mut txn = self.state.begin().await?;
        let rows = rows_of(txn.as_mut(), key).await?;
        drop(txn);
        let approved: Vec<&ApprovalRow> = rows
            .iter()
            .filter(|row| row.decision == ApprovalDecision::Approved)
            .collect();
        for row in &approved {
            set(&mut fields, &row.field, as_member(&row.pulled));
        }
        if !approved.is_empty() {
            self.fence.check()?;
            adapter
                .apply(
                    key.scope,
                    vec![LocalChange::Put {
                        record_id: key.record_id.clone(),
                        fields: fields.clone(),
                    }],
                )
                .await?;
        }
        let mut txn = self.state.begin().await?;
        for row in rows {
            let held = pulled_value(get(Some(&fields), &row.field));
            if row.decision == ApprovalDecision::Approved || held == row.pulled {
                txn.delete(&RowKey::Approval(row.key, row.field)).await?;
            } else {
                txn.put(Row::Approval(holding(&row, held))).await?;
            }
        }
        txn.delete(&RowKey::Held(key.clone())).await?;
        self.fence.check()?;
        txn.commit().await?;
        Ok(())
    }

    // A record this device keeps to itself takes nothing a pull brings, as a connection made Local only after a pull
    // (0054, Rules for both providers; 0107): what waited for it goes, a wait whole with it, so nothing asks about it,
    // counts it or lands in it.
    async fn drop_kept_here(&self, key: &RecordKey) -> Result<(), SyncError> {
        let mut txn = self.state.begin().await?;
        for row in rows_of(txn.as_mut(), key).await? {
            txn.delete(&RowKey::Approval(row.key, row.field)).await?;
        }
        if awaits(txn.as_mut(), key).await? {
            txn.delete(&RowKey::Held(key.clone())).await?;
        }
        self.fence.check()?;
        txn.commit().await?;
        Ok(())
    }

    // A record new to the device goes into the store once every member that waited is approved. A refusal keeps the
    // whole record off this device, the only value it had of it. The decisions commit before the store write, so a
    // crash between them lands the record on the next pass without asking again (`finish_decided`).
    async fn decide_held(
        &self,
        key: &RecordKey,
        decided: Vec<ApprovalRow>,
        pulled: Option<Value>,
        approve: bool,
    ) -> Result<(), SyncError> {
        let mut txn = self.state.begin().await?;
        for mut row in decided {
            row.decision = if approve {
                ApprovalDecision::Approved
            } else {
                ApprovalDecision::Rejected { local: Value::Null }
            };
            txn.put(Row::Approval(row)).await?;
        }
        let rows = rows_of(txn.as_mut(), key).await?;
        self.fence.check()?;
        txn.commit().await?;
        if rows.iter().all(|row| row.decision == ApprovalDecision::Approved) {
            self.apply_held(key, pulled, rows).await?;
        }
        Ok(())
    }

    async fn apply_held(
        &self,
        key: &RecordKey,
        pulled: Option<Value>,
        rows: Vec<ApprovalRow>,
    ) -> Result<(), SyncError> {
        let key = key.clone();
        let (Some(pulled), Some(adapter), Some(kind)) = (pulled, self.adapter(&key), key.kind.known()) else {
            return Ok(());
        };
        // A copy took the id meanwhile, as a restored file or the person's own edit can: the record stays held with its
        // decisions, and the next pass takes the copy up once it reads (`take_up`).
        if !matches!(self.copy(&key).await?, StoreCopy::Gone) {
            return Ok(());
        }
        let split = split(kind, &key, None, &pulled, &rows);
        if split.hold {
            let mut txn = self.state.begin().await?;
            write(txn.as_mut(), &key, &split).await?;
            self.fence.check()?;
            txn.commit().await?;
            return Ok(());
        }
        self.fence.check()?;
        adapter
            .apply(
                key.scope,
                vec![LocalChange::Put {
                    record_id: key.record_id.clone(),
                    fields: split.fields,
                }],
            )
            .await?;
        let mut txn = self.state.begin().await?;
        for row in rows {
            txn.delete(&RowKey::Approval(row.key, row.field)).await?;
        }
        txn.delete(&RowKey::Held(key)).await?;
        self.fence.check()?;
        txn.commit().await?;
        Ok(())
    }

    // This build writes no personal row, so each one the file holds came from a build before 0114, and the pass settles
    // them first. A record whose store cannot be read now keeps its rows for a later pass.
    pub async fn settle_personal(&self, earlier: Earlier) -> Result<(), SyncError> {
        let left = self.left_personal().await?;
        if left.is_empty() {
            return Ok(());
        }
        let settled = match earlier {
            Earlier::Land => self.land_personal(&left).await?,
            Earlier::Drop => left.rows.keys().chain(left.held.keys()).cloned().collect(),
        };
        let mut txn = self.state.begin().await?;
        for key in &settled {
            for row in left.rows.get(key).into_iter().flatten() {
                txn.delete(&RowKey::Approval(row.key.clone(), row.field.clone()))
                    .await?;
            }
            if left.held.contains_key(key) {
                txn.delete(&RowKey::Held(key.clone())).await?;
                // The base came with the held copy: left alone, the diff would read a store that lacks the record as a
                // deletion made here.
                if earlier == Earlier::Drop {
                    txn.delete(&RowKey::Base(key.clone())).await?;
                }
            }
        }
        for item in &left.prior {
            txn.delete(&RowKey::LegacyMirror(item.clone())).await?;
        }
        self.fence.check()?;
        txn.commit().await?;
        Ok(())
    }

    async fn left_personal(&self) -> Result<Left, SyncError> {
        let mut txn = self.state.begin().await?;
        let mut left = Left::default();
        for row in txn
            .scan(&RowRange::Scope(Table::Approvals, ScopeName::Personal))
            .await?
        {
            if let Row::Approval(row) = row {
                left.rows.entry(row.key.clone()).or_default().push(row);
            }
        }
        for row in txn.scan(&RowRange::Scope(Table::Held, ScopeName::Personal)).await? {
            if let Row::Held(row) = row
                && row.reason == HeldReason::AwaitingApproval
            {
                left.held.insert(row.key.clone(), row);
            }
        }
        for row in txn.scan(&RowRange::Table(Table::LegacyMirror)).await? {
            if let Row::LegacyMirror(row) = row
                && row.item.starts_with(PRIOR)
            {
                left.prior.push(row.item);
            }
        }
        Ok(left)
    }

    // Lands what waited on iCloud, the store first, as Approve does: a crash before the state commits leaves rows that
    // the next pass finds already in the store. Each write lands on the copy read just before it, so a store that checks
    // its writes against its last read still refuses one the person's own edit made stale. Returns the records whose
    // rows can go.
    async fn land_personal(&self, left: &Left) -> Result<Vec<RecordKey>, SyncError> {
        let keys: BTreeSet<&RecordKey> = left.rows.keys().chain(left.held.keys()).collect();
        let mut settled = Vec::new();
        for key in keys {
            let rows = left.rows.get(key).map_or(&[][..], Vec::as_slice);
            let held = left.held.get(key);
            // No store of this kind on this device: a record held whole stays held.
            let Some(adapter) = self.adapter(key) else {
                if held.is_none() {
                    settled.push(key.clone());
                }
                continue;
            };
            let copy = match adapter.records(key.scope).await {
                Ok(records) => StoreCopy::of(&records, &key.record_id),
                Err(error) => {
                    tracing::debug!(
                        code = error.code(),
                        "a store the queue reads before a pass did not read"
                    );
                    continue;
                }
            };
            let landed = match copy {
                copy if copy.kept_here() => None,
                StoreCopy::Unreadable => continue,
                // A copy the device made under the id of a record held whole is its record (0107), and what waited
                // lands on it.
                StoreCopy::Held { fields, .. } => {
                    let mut landed = fields.clone();
                    for row in rows {
                        let lands = match row.decision {
                            ApprovalDecision::Approved => true,
                            ApprovalDecision::Waiting { .. } => held.is_some() || holds_back(row, Some(&fields)),
                            ApprovalDecision::Rejected { .. } | ApprovalDecision::Restored { .. } => false,
                        };
                        if lands {
                            set(&mut landed, &row.field, as_member(&row.pulled));
                        }
                    }
                    (landed != fields).then_some(landed)
                }
                StoreCopy::Gone => match held {
                    // A record held whole lands whole, refused or not: its base came with it, so it cannot stay out.
                    Some(held) => match (held.record.fields.as_ref(), key.kind.known()) {
                        (Some(pulled), Some(kind)) => Some(split(kind, key, None, pulled, &[]).fields),
                        // Its last copy did not read: the fetch reads it again and lands it as new to the device.
                        _ => continue,
                    },
                    None => None,
                },
            };
            if let Some(fields) = landed {
                self.fence.check()?;
                let put = LocalChange::Put {
                    record_id: key.record_id.clone(),
                    fields,
                };
                if let Err(error) = adapter.apply(key.scope, vec![put]).await {
                    tracing::debug!(
                        code = error.code(),
                        "a store refused a value an earlier build kept waiting; it lands on a later pass"
                    );
                    continue;
                }
            }
            settled.push(key.clone());
        }
        Ok(settled)
    }

    // Before the pass reads the stores, the queue meets what they hold now (0107): a record this device keeps to itself
    // drops what waited for it, a copy the device made under the id of a record held whole takes the wait up, and a
    // record held whole whose every waiting member the person approved, which a crash left out of the store, goes in.
    pub async fn finish_decided(&self) -> Result<(), SyncError> {
        let mut txn = self.state.begin().await?;
        let mut keys = BTreeSet::new();
        for row in txn.scan(&RowRange::Table(Table::Approvals)).await? {
            if let Row::Approval(row) = row {
                keys.insert(row.key);
            }
        }
        let mut held: BTreeMap<RecordKey, HeldRow> = BTreeMap::new();
        for row in txn.scan(&RowRange::Table(Table::Held)).await? {
            if let Row::Held(row) = row
                && row.reason == HeldReason::AwaitingApproval
            {
                keys.insert(row.key.clone());
                held.insert(row.key.clone(), row);
            }
        }
        drop(txn);
        for (key, copy) in self.copies(&keys).await {
            match (copy, held.remove(&key)) {
                (copy, _) if copy.kept_here() => self.drop_kept_here(&key).await?,
                (StoreCopy::Held { .. }, Some(_)) => self.take_up(&key).await?,
                (StoreCopy::Gone, Some(held)) => {
                    let mut txn = self.state.begin().await?;
                    let rows = rows_of(txn.as_mut(), &key).await?;
                    drop(txn);
                    if !rows.is_empty() && rows.iter().all(|row| row.decision == ApprovalDecision::Approved) {
                        self.apply_held(&key, held.record.fields, rows).await?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn team() -> ScopeName {
        ScopeName::Team(tablepro_keys::encoding::TeamId(uuid::Uuid::from_u128(7)))
    }

    fn key() -> RecordKey {
        RecordKey::new(team(), Kind::LibraryConnection, "C1")
    }

    fn personal() -> RecordKey {
        RecordKey::new(ScopeName::Personal, Kind::Connection, "C1")
    }

    // As a build before 0085 wrote it: the value it holds back unknown.
    fn waiting(field: &str, pulled: Value) -> ApprovalRow {
        ApprovalRow {
            key: key(),
            field: field.to_owned(),
            pulled,
            decision: ApprovalDecision::Waiting { kept: None },
        }
    }

    fn asking(field: &str, pulled: Value, kept: Value) -> ApprovalRow {
        ApprovalRow {
            decision: ApprovalDecision::Waiting { kept: Some(kept) },
            ..waiting(field, pulled)
        }
    }

    #[test]
    fn a_pulled_host_waits_and_the_store_keeps_its_own() {
        let stored = json!({"name": "Prod", "host": "db.internal"});
        let merged = json!({"name": "Prod 2", "host": "evil.example.com"});

        let split = split(Kind::LibraryConnection, &key(), Some(&stored), &merged, &[]);

        assert_eq!(split.fields, json!({"name": "Prod 2", "host": "db.internal"}));
        assert_eq!(
            split.put,
            vec![asking("/host", json!("evil.example.com"), json!("db.internal"))]
        );
        assert!(!split.hold);
    }

    #[test]
    fn a_stricter_value_applies_and_a_looser_one_waits() {
        let stored = json!({"safeModeLevel": "alert", "aiPolicy": "askEachTime"});
        let merged = json!({"safeModeLevel": "readOnly", "aiPolicy": "alwaysAllow"});

        let split = split(Kind::LibraryConnection, &key(), Some(&stored), &merged, &[]);

        assert_eq!(
            split.fields,
            json!({"safeModeLevel": "readOnly", "aiPolicy": "askEachTime"})
        );
        assert_eq!(
            split.put,
            vec![asking("/aiPolicy", json!("alwaysAllow"), json!("askEachTime"))]
        );
    }

    #[test]
    fn a_value_already_in_the_store_asks_nothing() {
        let stored = json!({"host": "db", "startupCommands": "SET x = 1"});

        let split = split(Kind::LibraryConnection, &key(), Some(&stored), &stored, &[]);

        assert_eq!(split.fields, stored);
        assert!(split.put.is_empty() && split.clear.is_empty());
    }

    #[test]
    fn a_rejected_value_pulled_again_stays_refused_and_a_new_one_asks_again() {
        let stored = json!({"host": "mine"});
        let rejected = ApprovalRow {
            decision: ApprovalDecision::Rejected { local: json!("mine") },
            ..waiting("/host", json!("theirs"))
        };

        let same = split(
            Kind::LibraryConnection,
            &key(),
            Some(&stored),
            &json!({"host": "theirs"}),
            std::slice::from_ref(&rejected),
        );
        let newer = split(
            Kind::LibraryConnection,
            &key(),
            Some(&stored),
            &json!({"host": "newer"}),
            &[rejected],
        );

        assert_eq!(same.fields, stored);
        assert!(same.put.is_empty() && same.clear.is_empty());
        assert_eq!(newer.fields, stored);
        assert_eq!(newer.put, vec![asking("/host", json!("newer"), json!("mine"))]);
    }

    #[test]
    fn a_row_holds_its_member_back_only_while_the_store_keeps_the_value_it_held() {
        let row = asking("/host", json!("theirs"), json!("mine"));
        let refused = ApprovalRow {
            decision: ApprovalDecision::Rejected { local: json!("mine") },
            ..row.clone()
        };
        let unknown = waiting("/host", json!("theirs"));

        for row in [&row, &refused] {
            assert!(holds_back(row, Some(&json!({"host": "mine"}))));
            assert!(!holds_back(row, Some(&json!({"host": "edited"}))));
        }
        assert!(holds_back(&unknown, Some(&json!({"host": "edited"}))));
    }

    // A build before 0085 left the row without the value it holds back; the next pull that asks the same learns it.
    #[test]
    fn a_row_pulled_again_learns_the_value_the_store_holds() {
        let stored = json!({"host": "mine"});

        let split = split(
            Kind::LibraryConnection,
            &key(),
            Some(&stored),
            &json!({"host": "theirs"}),
            &[waiting("/host", json!("theirs"))],
        );

        assert_eq!(split.fields, stored);
        assert_eq!(split.put, vec![asking("/host", json!("theirs"), json!("mine"))]);
    }

    #[test]
    fn a_pull_that_agrees_with_the_store_clears_the_row() {
        let stored = json!({"host": "db"});

        let split = split(
            Kind::LibraryConnection,
            &key(),
            Some(&stored),
            &stored,
            &[waiting("/host", json!("other"))],
        );

        assert_eq!(split.clear, vec!["/host".to_owned()]);
    }

    #[test]
    fn a_new_record_with_a_member_waiting_is_held_whole() {
        let merged = json!({"name": "New", "host": "db", "safeModeLevel": "readOnly"});

        let split = split(Kind::LibraryConnection, &key(), None, &merged, &[]);

        assert!(split.hold);
        assert_eq!(split.put, vec![asking("/host", json!("db"), Value::Null)]);
    }

    #[test]
    fn a_new_record_whose_members_were_approved_goes_in() {
        let merged = json!({"name": "New", "host": "db"});
        let approved = ApprovalRow {
            decision: ApprovalDecision::Approved,
            ..waiting("/host", json!("db"))
        };

        let split = split(Kind::LibraryConnection, &key(), None, &merged, &[approved]);

        assert!(!split.hold);
        assert_eq!(split.fields, merged);
    }

    #[test]
    fn another_value_for_a_refused_new_record_asks_about_every_value_of_it_again() {
        let refused = |field: &str, pulled: Value| ApprovalRow {
            decision: ApprovalDecision::Rejected { local: Value::Null },
            ..waiting(field, pulled)
        };
        let rows = [refused("/host", json!("db")), refused("/port", json!(5432))];

        let same = split(
            Kind::LibraryConnection,
            &key(),
            None,
            &json!({"name": "New", "host": "db", "port": 5432}),
            &rows,
        );
        let moved = split(
            Kind::LibraryConnection,
            &key(),
            None,
            &json!({"name": "New", "host": "db2", "port": 5432}),
            &rows,
        );

        assert!(same.hold && same.put.is_empty());
        assert!(moved.hold);
        assert_eq!(
            moved.put,
            vec![
                asking("/host", json!("db2"), Value::Null),
                asking("/port", json!(5432), Value::Null)
            ]
        );
    }

    // 0056's secrets travel only as envelopes, so no kind's wire schema names one at any depth, and a driver's secret
    // field a pull brings is never asked about or written, not even for a record new to the device.
    #[test]
    fn no_secret_ever_waits_for_the_person() {
        use tablepro_records::schema::{paths, schema};

        let secrets = [
            "password",
            "ssl_key_passphrase",
            "ssh_password",
            "ssh_key_passphrase",
            "ssh_totp_secret",
            "ai_key",
        ];
        for kind in Kind::ALL {
            for path in paths(schema(kind).fields) {
                let leaf = path.rsplit('.').next().unwrap_or_default();
                assert!(!secrets.contains(&leaf), "{kind:?} names {path}");
            }
        }
        let personal_copy = json!({"name": "Lake", "additional_fields": [
            {"id": "awsSecretAccessKey", "value": "hunter2"},
            {"id": "awsRegion", "value": "eu-west-1"}
        ]});
        let team_copy = json!({"name": "Lake", "additionalFields": {
            "awsSecretAccessKey": "hunter2",
            "awsRegion": "eu-west-1"
        }});

        for (kind, key, merged) in [
            (Kind::Connection, personal(), personal_copy),
            (Kind::LibraryConnection, key(), team_copy),
        ] {
            let split = split(kind, &key, None, &merged, &[]);

            assert!(split.put.iter().all(|row| !row.field.contains("awsSecretAccessKey")));
            assert!(split.put.iter().all(|row| row.pulled != json!("hunter2")));
            assert!(!split.fields.to_string().contains("hunter2"));
        }
    }

    #[test]
    fn device_only_members_never_come_from_a_pull() {
        let stored = json!({"name": "Prod", "local_only": false});
        let merged = json!({"name": "Prod", "local_only": true, "is_sample": true});

        let split = split(Kind::Connection, &personal(), Some(&stored), &merged, &[]);

        assert_eq!(split.fields, stored);
    }

    // 0114, Approvals: the person's own devices write the personal scope, so a pulled change lands with nothing to ask.
    #[test]
    fn a_personal_change_lands_and_asks_nothing() {
        let stored = json!({"name": "Prod", "host": "db.internal"});
        let merged = json!({"name": "Prod", "host": "elsewhere.example.com", "startup_commands": "SET x = 1"});

        let changed = split(Kind::Connection, &personal(), Some(&stored), &merged, &[]);
        let new = split(Kind::Connection, &personal(), None, &merged, &[]);

        for split in [changed, new] {
            assert_eq!(split.fields, merged);
            assert!(split.put.is_empty() && !split.hold);
        }
    }

    #[test]
    fn the_ai_options_0061_adds_land_inside_a_personal_settings_record() {
        let key = RecordKey::new(ScopeName::Personal, Kind::MacosSettings, "ai");
        let stored = json!({"category": "ai", "options": {
            "chatMode": "ask", "maxToolRoundtrips": 5, "inlineSuggestionDebounceMs": 100
        }});
        let merged = json!({"category": "ai", "options": {
            "chatMode": "agent", "maxToolRoundtrips": 50, "inlineSuggestionDebounceMs": 300,
            "telemetryEnabled": true
        }});

        let split = split(Kind::MacosSettings, &key, Some(&stored), &merged, &[]);

        assert_eq!(split.fields, merged);
        assert!(split.put.is_empty());
    }
}
