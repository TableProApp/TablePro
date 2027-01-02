// Team conflicts (0044, Conflict rules; 0051, Conflict rules): a team record whose member both sides changed to
// different values, or a content edit against a deletion, waits for Keep Mine, Keep Theirs or Decide Later. Until then
// the store holds the agreed members with the server's value in each contested one, the device's own values wait in
// the `conflicts` row, and the diff leaves the record out. A contested member a pull applies only with approval keeps
// the device's value in the store instead, and the choice, not the review, decides it. A later pull of the record is
// merged against the row, so Decide Later loses neither side.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Map, Value};
use tablepro_records::Kind;
use tablepro_records::schema::schema;

use super::approval::{self, Contest, Split, split_under};
use crate::api::adapter::{LocalChange, LocalRecord, RecordAdapter};
use crate::api::control::{ConflictChoice, TeamConflict, conflict_digest};
use crate::api::error::SyncError;
use crate::api::ids::{RecordKey, ScopeName};
use crate::api::state::{
    ApprovalRow, BaseRow, ConflictRow, HeldReason, HeldRow, Row, RowKey, RowRange, Standing, StateStore, Table,
};
use crate::api::transport::PulledRecord;
use crate::engine::{Adapters, Fence};

fn member<'a>(copy: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    copy.and_then(|copy| copy.get(name))
}

fn names(copies: [Option<&Value>; 3]) -> BTreeSet<String> {
    copies
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .flat_map(|members| members.keys().cloned())
        .collect()
}

// A conflict over members, rather than an edit against a deletion.
fn over_members(row: &ConflictRow) -> bool {
    row.mine.is_some() && row.theirs.is_some()
}

// Whether a team's conflict has no copy both sides agreed on: a question over a removal stands against an empty base,
// and a save over an open question drops the base it had.
pub fn lacks_base(row: &ConflictRow) -> bool {
    matches!(row.key.scope, ScopeName::Team(_))
        && row.base.as_ref().and_then(Value::as_object).is_none_or(Map::is_empty)
}

// Whether this device writes the member at all. One a newer build wrote, or one a team drops, stays as the team has it.
fn is_written_here(row: &ConflictRow, name: &str) -> bool {
    row.key
        .kind
        .known()
        .and_then(|kind| schema(kind).field(name))
        .is_some_and(|field| field.class.is_pushed())
}

// The members the person decides: changed on both sides to different values, or, against a deletion, changed on the
// side that kept the record. With no base, a member only one side has is asked about too: nothing says which side
// changed it, and a tunnel from one side beside the other's password opens for nobody.
pub fn contested(row: &ConflictRow) -> Vec<String> {
    let base = row.base.as_ref();
    let (mine, theirs) = (row.mine.as_ref(), row.theirs.as_ref());
    let lacks_base = lacks_base(row);
    names([base, mine, theirs])
        .into_iter()
        .filter(|name| {
            let held = member(base, name);
            let (left, right) = (member(mine, name), member(theirs, name));
            if over_members(row) {
                left != right && ((left != held && right != held) || (lacks_base && is_written_here(row, name)))
            } else {
                left.or(right) != held
            }
        })
        .collect()
}

// The record the team holds once this device sends what a choice leaves: the chosen side in the contested members, this
// device's own changes in the others, and the team's copy for the rest. A deletion against an edit leaves the chosen
// side whole, None when the record goes.
pub fn settled(row: &ConflictRow, keep: ConflictChoice) -> Option<Value> {
    let (Some(mine), Some(theirs)) = (row.mine.as_ref(), row.theirs.as_ref()) else {
        return match keep {
            ConflictChoice::KeepMine => row.mine.clone(),
            ConflictChoice::KeepTheirs => row.theirs.clone(),
        };
    };
    let base = row.base.as_ref();
    let contested = contested(row);
    let mine_wins: Vec<String> = names([base, Some(mine), Some(theirs)])
        .into_iter()
        .filter(|name| {
            if contested.contains(name) {
                keep == ConflictChoice::KeepMine
            } else {
                member(Some(mine), name) != member(base, name)
            }
        })
        .collect();
    Some(overlay(theirs, Some(mine), &mine_wins))
}

// How a conflict a pull leaves open stands on each member's pointer. One against a deletion leaves the store's copy as
// it is, so only a conflict over members holds any back.
pub fn left_open(row: Option<&ConflictRow>) -> impl Fn(&str) -> Contest + use<> {
    let names = row.filter(|row| over_members(row)).map(contested).unwrap_or_default();
    move |field| {
        if contests(&names, field) {
            Contest::Open
        } else {
            Contest::None
        }
    }
}

// Whether the JSON Pointer `field` is one of the members `names` or inside one.
pub fn contests(names: &[String], field: &str) -> bool {
    names.iter().any(|name| {
        let pointer = format!("/{}", name.replace('~', "~0").replace('/', "~1"));
        field == pointer || field.starts_with(&format!("{pointer}/"))
    })
}

pub fn overlay(onto: &Value, from: Option<&Value>, names: &[String]) -> Value {
    let mut out = onto.clone();
    let Some(members) = out.as_object_mut() else {
        return out;
    };
    for name in names {
        match member(from, name) {
            Some(value) => {
                members.insert(name.clone(), value.clone());
            }
            None => {
                members.remove(name);
            }
        }
    }
    out
}

// What a pull of a record with an open conflict merges: the base it had before the conflict in the contested members,
// and the device's own values in them, beside the store's copy and the base for the rest. Against a deletion, and while
// the store has no copy of a team's item, the row alone has the device's side: the store may still show the team's last
// copy, or nothing. A row with no base stands against one with no members, or a deletion would end the conflict unasked
// and a later pull would take a member only one side has as agreed.
pub fn sides(
    row: &ConflictRow,
    base: Option<&BaseRow>,
    stored: Option<&LocalRecord>,
) -> (Option<BaseRow>, Option<LocalRecord>) {
    if !over_members(row) || (stored.is_none() && matches!(row.key.scope, ScopeName::Team(_))) {
        let base = base.map(|base| BaseRow {
            deleted: None,
            fields: Some(row.base.clone().unwrap_or_else(|| Value::Object(Default::default()))),
            ..base.clone()
        });
        let mine = row.mine.as_ref().map(|mine| LocalRecord {
            record_id: row.key.record_id.clone(),
            fields: mine.clone(),
            standing: stored.map_or(Standing::Syncs, |stored| stored.standing),
        });
        return (base, mine);
    }
    let names = contested(row);
    let base = base.map(|base| BaseRow {
        fields: base.fields.as_ref().map(|fields| {
            if lacks_base(row) {
                Value::Object(Default::default())
            } else {
                overlay(fields, row.base.as_ref(), &names)
            }
        }),
        ..base.clone()
    });
    let stored = stored.map(|stored| LocalRecord {
        fields: overlay(&stored.fields, row.mine.as_ref(), &names),
        ..stored.clone()
    });
    (base, stored)
}

pub struct Conflicts<'a> {
    pub state: &'a Arc<dyn StateStore>,
    pub adapters: &'a Adapters,
    // Checked before each store write and the commit, as the approval queue does.
    pub fence: &'a dyn Fence,
    // Kept until each write lands: the policy read a Team Library Keep Mine writes under (0055).
    pub held: Option<Arc<dyn Send + Sync>>,
}

impl Conflicts<'_> {
    pub async fn open(&self) -> Result<Vec<TeamConflict>, SyncError> {
        let mut txn = self.state.begin().await?;
        let rows = txn.scan(&RowRange::Table(Table::Conflicts)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) => Some(TeamConflict {
                    fields: contested(&row),
                    digest: conflict_digest(row.base.as_ref(), row.mine.as_ref(), row.theirs.as_ref()),
                    key: row.key,
                    mine: row.mine,
                    theirs: row.theirs,
                }),
                _ => None,
            })
            .collect())
    }

    fn adapter(&self, key: &RecordKey) -> Option<Arc<dyn RecordAdapter>> {
        let kind = key.kind.known()?;
        self.adapters
            .in_scope(key.scope)
            .into_iter()
            .find(|adapter| adapter.kind() == kind)
    }

    // The store takes the side the person kept; the diff then sends Keep Mine on the stored tag, and Keep Theirs
    // leaves nothing to send. Of what the server holds, only the members the sheet showed skip the approval queue.
    // `seen` names the conflict the person was shown. A pull that replaced it since resolves nothing, and the person
    // sees it as it is now.
    pub async fn resolve(&self, key: &RecordKey, seen: [u8; 32], keep: ConflictChoice) -> Result<(), SyncError> {
        self.settle(key, seen, keep, true).await
    }

    // A discard gives the record back to the team's copy without the person seeing it, so everything the server holds
    // goes through the approval queue.
    pub async fn discard(&self, key: &RecordKey, seen: [u8; 32]) -> Result<(), SyncError> {
        self.settle(key, seen, ConflictChoice::KeepTheirs, false).await
    }

    async fn settle(
        &self,
        key: &RecordKey,
        seen: [u8; 32],
        keep: ConflictChoice,
        shown: bool,
    ) -> Result<(), SyncError> {
        let mut txn = self.state.begin().await?;
        let Some(Row::Conflict(row)) = txn.get(&RowKey::Conflict(key.clone())).await? else {
            return Err(SyncError::Unknown { what: "conflict" });
        };
        if conflict_digest(row.base.as_ref(), row.mine.as_ref(), row.theirs.as_ref()) != seen {
            return Err(SyncError::Changed { what: "conflict" });
        }
        let rows = approval::rows_of(txn.as_mut(), key).await?;
        drop(txn);
        let (Some(adapter), Some(kind)) = (self.adapter(key), key.kind.known()) else {
            return Err(SyncError::Unknown { what: "conflict" });
        };
        let stored = adapter
            .records(key.scope)
            .await?
            .records
            .into_iter()
            .find(|record| record.record_id == key.record_id)
            .map(|record| record.fields);
        let outcome = outcome(&row, &rows, kind, key, stored.as_ref(), (keep, shown));
        match &outcome {
            Outcome::Delete if stored.is_some() => {
                self.fence.check()?;
                adapter.deleted_elsewhere(std::slice::from_ref(&key.record_id));
                adapter
                    .apply_holding(
                        key.scope,
                        vec![LocalChange::Delete {
                            record_id: key.record_id.clone(),
                        }],
                        Box::new(self.held.clone()),
                    )
                    .await?;
            }
            Outcome::Put(fields, _) if stored.as_ref() != Some(fields) => {
                self.fence.check()?;
                adapter
                    .apply_holding(
                        key.scope,
                        vec![LocalChange::Put {
                            record_id: key.record_id.clone(),
                            fields: fields.clone(),
                        }],
                        Box::new(self.held.clone()),
                    )
                    .await?;
            }
            _ => {}
        }
        let mut txn = self.state.begin().await?;
        if let Outcome::Put(_, Some(split)) = &outcome {
            approval::write(txn.as_mut(), key, split).await?;
        }
        if let Outcome::Hold(split, fields) = outcome {
            approval::write(txn.as_mut(), key, &split).await?;
            let tag = base_tag(txn.as_mut(), key).await?;
            txn.put(Row::Held(HeldRow {
                key: key.clone(),
                reason: HeldReason::AwaitingApproval,
                record: PulledRecord {
                    kind: key.kind.clone(),
                    record_id: key.record_id.clone(),
                    tag,
                    fields: Some(fields),
                    fields_json: None,
                    deleted: None,
                    service: None,
                },
            }))
            .await?;
        }
        txn.delete(&RowKey::Conflict(key.clone())).await?;
        self.fence.check()?;
        txn.commit_holding(Box::new(self.held.clone())).await?;
        Ok(())
    }
}

// What the store takes for the side the person kept.
fn outcome(
    row: &ConflictRow,
    rows: &[ApprovalRow],
    kind: Kind,
    key: &RecordKey,
    stored: Option<&Value>,
    (keep, shown): (ConflictChoice, bool),
) -> Outcome {
    let kept = match keep {
        ConflictChoice::KeepMine => row.mine.as_ref(),
        ConflictChoice::KeepTheirs => row.theirs.as_ref(),
    };
    let names = contested(row);
    let wanted = match (over_members(row), stored, kept) {
        (true, Some(stored), Some(_)) => Some(overlay(stored, kept, &names)),
        (_, _, kept) => kept.cloned(),
    };
    let decided = |field: &str| !over_members(row) || contests(&names, field);
    match (wanted, keep) {
        (None, _) => Outcome::Delete,
        // The person chose the device's values, so what waited for approval in the contested members, or in a
        // record kept against a deletion, goes; their own values go up.
        (Some(fields), ConflictChoice::KeepMine) => {
            let cleared = Split {
                clear: rows
                    .iter()
                    .filter(|row| decided(&row.field))
                    .map(|row| row.field.clone())
                    .collect(),
                ..Split::default()
            };
            Outcome::Put(fields, Some(cleared))
        }
        // The sheet showed the team's values, so the choice answers for them as the review would. The members it did not
        // show keep waiting, never sent back as the store's old value.
        (Some(mut fields), ConflictChoice::KeepTheirs) => {
            approval::as_pulled(&mut fields, rows, stored, decided);
            let contest = |field: &str| {
                if shown && decided(field) {
                    Contest::KeptTheirs
                } else {
                    Contest::None
                }
            };
            let mut split = split_under(kind, key, stored, &fields, rows, &contest);
            if split.hold {
                // Taking the team's side takes back a refusal of it, or the record would stay out with nothing asking.
                if shown {
                    approval::ask_again(&mut split, rows);
                }
                Outcome::Hold(split, fields)
            } else {
                Outcome::Put(split.fields.clone(), Some(split))
            }
        }
    }
}

enum Outcome {
    Delete,
    // With the approval rows the server's side leaves.
    Put(Value, Option<Split>),
    // What the server holds of a record the store lacks waits whole.
    Hold(Split, Value),
}

async fn base_tag(
    txn: &mut dyn crate::api::state::StateTxn,
    key: &RecordKey,
) -> Result<crate::api::ids::ChangeTag, SyncError> {
    Ok(match txn.get(&RowKey::Base(key.clone())).await? {
        Some(Row::Base(base)) => base.tag,
        _ => crate::api::ids::ChangeTag::Service(String::new()),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tablepro_records::Kind;

    use super::*;
    use crate::api::ids::ChangeTag;

    fn key() -> RecordKey {
        RecordKey::new(
            ScopeName::Team(tablepro_keys::encoding::TeamId(uuid::Uuid::from_u128(3))),
            Kind::LibraryQuery,
            "q1",
        )
    }

    fn row(base: Value, mine: Option<Value>, theirs: Option<Value>) -> ConflictRow {
        ConflictRow {
            key: key(),
            base: Some(base),
            mine,
            theirs,
        }
    }

    #[test]
    fn only_members_both_sides_changed_differently_are_contested() {
        let conflict = row(
            json!({"name": "a", "query": "q", "sort_order": 1}),
            Some(json!({"name": "mine", "query": "same", "sort_order": 1})),
            Some(json!({"name": "theirs", "query": "same", "sort_order": 2})),
        );

        assert_eq!(contested(&conflict), ["name"]);
    }

    #[test]
    fn against_a_deletion_the_edited_members_are_listed() {
        let conflict = row(
            json!({"name": "a", "query": "q"}),
            Some(json!({"name": "a", "query": "q2"})),
            None,
        );

        assert_eq!(contested(&conflict), ["query"]);
    }

    #[test]
    fn a_later_pull_merges_against_the_open_conflict() {
        let conflict = row(
            json!({"name": "a", "query": "q"}),
            Some(json!({"name": "mine", "query": "q"})),
            Some(json!({"name": "theirs", "query": "q"})),
        );
        let base = BaseRow {
            key: key(),
            tag: ChangeTag::Service("t1".to_owned()),
            version: Some(2),
            revision: Some(2),
            epoch: None,
            deleted: None,
            fields: Some(json!({"name": "theirs", "query": "q"})),
            created_ms: None,
        };
        let stored = LocalRecord {
            record_id: "q1".to_owned(),
            fields: json!({"name": "theirs", "query": "q", "keyword": "k"}),
            standing: crate::api::state::Standing::Syncs,
        };

        let (base, stored) = sides(&conflict, Some(&base), Some(&stored));

        assert_eq!(base.unwrap().fields, Some(json!({"name": "a", "query": "q"})));
        assert_eq!(
            stored.unwrap().fields,
            json!({"name": "mine", "query": "q", "keyword": "k"})
        );
    }

    // A teammate added the item back, so its copy waits whole for the review, or is held for a colliding id. Read as the
    // device's deletion, Keep Mine would delete it for the team. In a personal record nothing waits: the person deleted it.
    #[test]
    fn a_team_s_item_the_store_lacks_has_the_device_s_side_in_the_open_conflict() {
        let mine = json!({"name": "mine", "query": "q"});
        for (scope, side) in [(key().scope, Some(&mine)), (ScopeName::Personal, None)] {
            let mut conflict = row(
                json!({"name": "a", "query": "q"}),
                Some(mine.clone()),
                Some(json!({"name": "theirs", "query": "q"})),
            );
            conflict.key.scope = scope;

            let (_, held) = sides(&conflict, None, None);

            assert_eq!(held.map(|held| held.fields).as_ref(), side, "{scope}");
        }
    }

    fn waiting(field: &str, pulled: Value, kept: Value) -> ApprovalRow {
        ApprovalRow {
            key: connection(),
            field: field.to_owned(),
            pulled,
            decision: crate::api::state::ApprovalDecision::Waiting { kept: Some(kept) },
        }
    }

    fn connection() -> RecordKey {
        RecordKey::new(key().scope, Kind::LibraryConnection, "c1")
    }

    // E2E F37: the port both sides moved is the choice's alone, and the host only the team moved keeps waiting at the
    // value it waits for instead of going back up as the store's old one.
    #[test]
    fn keep_theirs_takes_the_shown_member_and_leaves_the_rest_waiting() {
        let conflict = ConflictRow {
            key: connection(),
            base: Some(json!({"host": "db", "port": 5432})),
            mine: Some(json!({"host": "db", "port": 6000})),
            theirs: Some(json!({"host": "db2", "port": 56432})),
        };
        let stored = json!({"host": "db", "port": 6000});
        let rows = [waiting("/host", json!("db2"), json!("db"))];

        let Outcome::Put(fields, Some(split)) = outcome(
            &conflict,
            &rows,
            Kind::LibraryConnection,
            &connection(),
            Some(&stored),
            (ConflictChoice::KeepTheirs, true),
        ) else {
            panic!("Keep Theirs put no copy");
        };

        assert_eq!(fields, json!({"host": "db", "port": 56432}));
        assert!(split.put.is_empty());
        assert!(split.clear.is_empty());
    }

    // The person set the host after the team's waited, then met a conflict over the name. Keep Theirs answers for the
    // name alone: the host stays the person's own, which goes up, and its row asks until the team takes it.
    #[test]
    fn keep_theirs_leaves_a_member_the_person_set_over_a_waiting_one_as_theirs() {
        let conflict = ConflictRow {
            key: connection(),
            base: Some(json!({"name": "a", "host": "db2"})),
            mine: Some(json!({"name": "mine", "host": "db3"})),
            theirs: Some(json!({"name": "theirs", "host": "db2"})),
        };
        let stored = json!({"name": "theirs", "host": "db3"});
        let rows = [waiting("/host", json!("db2"), json!("db"))];

        let Outcome::Put(fields, Some(split)) = outcome(
            &conflict,
            &rows,
            Kind::LibraryConnection,
            &connection(),
            Some(&stored),
            (ConflictChoice::KeepTheirs, true),
        ) else {
            panic!("Keep Theirs put no copy");
        };

        assert_eq!(fields, json!({"name": "theirs", "host": "db3"}));
        assert!(split.put.is_empty(), "{:?}", split.put);
        assert!(split.clear.is_empty(), "{:?}", split.clear);
    }

    #[test]
    fn a_member_an_open_conflict_contests_keeps_the_device_s_value_and_asks_nothing() {
        let conflict = ConflictRow {
            key: connection(),
            base: Some(json!({"host": "db", "port": 5432})),
            mine: Some(json!({"host": "db", "port": 6000})),
            theirs: Some(json!({"host": "db2", "port": 56432})),
        };
        let stored = json!({"host": "db", "port": 6000});
        let merged = json!({"host": "db2", "port": 56432});
        let rows = [waiting("/port", json!(7000), json!(6000))];

        let split = approval::split_under(
            Kind::LibraryConnection,
            &connection(),
            Some(&stored),
            &merged,
            &rows,
            &left_open(Some(&conflict)),
        );

        assert_eq!(split.fields, json!({"host": "db", "port": 6000}));
        assert_eq!(
            split.put.iter().map(|row| row.field.as_str()).collect::<Vec<_>>(),
            ["/host"]
        );
        assert_eq!(split.clear, ["/port"]);
    }

    // Keep Theirs on a record the store lacks: the chosen member is kept as approved for when the rest is decided, and
    // the record waits whole only while another member does.
    #[test]
    fn keep_theirs_on_a_record_held_whole_remembers_the_chosen_member() {
        let merged = json!({"host": "db2", "port": 56432});
        let port_only = |field: &str| {
            if field == "/port" {
                approval::Contest::KeptTheirs
            } else {
                approval::Contest::None
            }
        };
        let both = |_: &str| approval::Contest::KeptTheirs;

        let held = approval::split_under(Kind::LibraryConnection, &connection(), None, &merged, &[], &port_only);
        let taken = approval::split_under(Kind::LibraryConnection, &connection(), None, &merged, &[], &both);

        let decisions: Vec<(&str, &crate::api::state::ApprovalDecision)> =
            held.put.iter().map(|row| (row.field.as_str(), &row.decision)).collect();
        assert!(held.hold);
        assert_eq!(
            decisions,
            [
                (
                    "/host",
                    &crate::api::state::ApprovalDecision::Waiting {
                        kept: Some(Value::Null)
                    }
                ),
                ("/port", &crate::api::state::ApprovalDecision::Approved)
            ]
        );
        assert!(!taken.hold);
        assert!(taken.put.is_empty());
        assert_eq!(taken.fields, merged);
    }

    fn over_connection(base: Option<Value>, mine: &Value, theirs: &Value) -> ConflictRow {
        ConflictRow {
            key: connection(),
            base,
            mine: Some(mine.clone()),
            theirs: Some(theirs.clone()),
        }
    }

    #[test]
    fn with_no_base_a_member_only_one_side_has_goes_with_the_choice() {
        let plain = json!({"name": "Shop", "host": "db.internal"});
        let tunneled =
            json!({"name": "Again", "host": "db.internal", "sshConfig": {"enabled": true, "host": "bastion"}});
        for base in [None, Some(json!({}))] {
            for (mine, theirs) in [(&tunneled, &plain), (&plain, &tunneled)] {
                let conflict = over_connection(base.clone(), mine, theirs);

                assert_eq!(contested(&conflict), ["name", "sshConfig"], "{base:?}");
                assert_eq!(settled(&conflict, ConflictChoice::KeepMine).as_ref(), Some(mine));
                assert_eq!(settled(&conflict, ConflictChoice::KeepTheirs).as_ref(), Some(theirs));
            }
        }
        let agreed = over_connection(
            Some(plain.clone()),
            &tunneled,
            &json!({"name": "Theirs", "host": "db.internal"}),
        );
        assert_eq!(contested(&agreed), ["name"]);
    }

    // The question would offer a choice this device cannot carry out.
    #[test]
    fn with_no_base_a_member_this_device_never_writes_is_not_asked_about() {
        let mine = json!({"name": "Mine"});
        let theirs = json!({"name": "Theirs", "startupCommands": "SET x = 1", "newer": {"a": 1}});
        let conflict = over_connection(None, &mine, &theirs);

        assert_eq!(contested(&conflict), ["name"]);
        assert_eq!(
            settled(&conflict, ConflictChoice::KeepMine),
            Some(json!({"name": "Mine", "startupCommands": "SET x = 1", "newer": {"a": 1}}))
        );
    }

    #[test]
    fn a_later_pull_finds_a_conflict_with_no_base_as_it_was() {
        let mine = json!({"name": "Mine", "host": "db.internal", "color": "Red"});
        let theirs = json!({"name": "Theirs", "host": "db.internal"});
        let base = BaseRow {
            key: connection(),
            tag: ChangeTag::Service("t1".to_owned()),
            version: Some(2),
            revision: Some(2),
            epoch: None,
            deleted: None,
            fields: Some(theirs.clone()),
            created_ms: None,
        };
        let stored = LocalRecord {
            record_id: connection().record_id,
            fields: json!({"name": "Theirs", "host": "db.internal"}),
            standing: Standing::Syncs,
        };

        let (base, stored) = sides(&over_connection(None, &mine, &theirs), Some(&base), Some(&stored));

        assert_eq!(base.unwrap().fields, Some(json!({})));
        assert_eq!(stored.unwrap().fields, mine);
    }
}
