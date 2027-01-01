// A saved query or folder read the same from My Queries and from a team (0157), so a move compares and writes either.

#![expect(
    clippy::disallowed_types,
    reason = "record fields compare as JSON values, as Postgres jsonb does, so member order carries nothing"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_records::schema::schema;
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind, TeamLibraryMove, TeamLibraryRef};
use uuid::Uuid;

use super::plan::{Planned, TeamView, kind_of, with_unknown_members};
use crate::api::adapter::LocalRecord;
use crate::api::state::{BaseRow, Standing};
use crate::api::team_library::{QueryCopy, TeamItemRef, TeamLibraryError};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Placed {
    pub(super) kind: TeamLibraryKind,
    // As its place spells it.
    pub(super) id: String,
    pub(super) name: String,
    query: String,
    pub(super) keyword: Option<String>,
    connection: Option<String>,
    pub(super) parent: Option<String>,
    sort_order: i64,
    pub(super) standing: Standing,
    // The team's copy, whose members this build has no place for go with it.
    team_fields: Option<Value>,
}

// The members of a team's copy that this build has no place for.
fn newer(kind: TeamLibraryKind, fields: &Value) -> BTreeMap<String, Value> {
    let known = schema(kind_of(kind));
    let Value::Object(members) = fields else {
        return BTreeMap::new();
    };
    members
        .iter()
        .filter(|(name, _)| known.field(name).is_none())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

pub(super) fn digest_of(value: &Value) -> String {
    hex::encode(Sha256::digest(value.to_string().as_bytes()))
}

fn text(fields: &Value, name: &str) -> Option<String> {
    fields
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn parent_member(kind: TeamLibraryKind) -> &'static str {
    match kind {
        TeamLibraryKind::Folder => "parent_client_id",
        _ => "folder_client_id",
    }
}

pub(super) fn personal_kind(kind: TeamLibraryKind) -> Option<Kind> {
    match kind {
        TeamLibraryKind::Folder => Some(Kind::SavedQueryFolder),
        TeamLibraryKind::Query => Some(Kind::SavedQuery),
        TeamLibraryKind::Connection => None,
    }
}

impl Placed {
    fn read(kind: TeamLibraryKind, id: &str, fields: &Value, parent: &str, connection: &str) -> Self {
        Self {
            kind,
            id: id.to_owned(),
            name: text(fields, "name").unwrap_or_default(),
            query: text(fields, "query").unwrap_or_default(),
            keyword: text(fields, "keyword"),
            connection: text(fields, connection),
            parent: text(fields, parent),
            sort_order: fields.get("sort_order").and_then(Value::as_i64).unwrap_or(0),
            standing: Standing::Syncs,
            team_fields: None,
        }
    }

    pub(super) fn of_personal(kind: TeamLibraryKind, record: &LocalRecord) -> Self {
        let parent = match kind {
            TeamLibraryKind::Folder => "parent_id",
            _ => "folder_id",
        };
        Self {
            standing: record.standing,
            ..Self::read(kind, &record.record_id, &record.fields, parent, "connection_id")
        }
    }

    pub(super) fn of_team(item: &TeamLibraryItem) -> Option<Self> {
        if item.kind == TeamLibraryKind::Connection {
            return None;
        }
        let parent = parent_member(item.kind);
        Some(Self {
            team_fields: Some(item.fields.clone()),
            ..Self::read(item.kind, &item.id, &item.fields, parent, "connection_client_id")
        })
    }

    // A copy as `to_keep` wrote it down.
    pub(super) fn kept(kind: TeamLibraryKind, id: &str, fields: &Value, is_team: bool) -> Option<Self> {
        if is_team {
            return Self::of_team(&TeamLibraryItem {
                kind,
                id: id.to_owned(),
                fields: fields.clone(),
            });
        }
        Some(Self::of_personal(
            kind,
            &LocalRecord {
                record_id: id.to_owned(),
                fields: fields.clone(),
                standing: Standing::Unknown,
            },
        ))
    }

    // Everything of this copy, as its place writes it.
    pub(super) fn to_keep(&self) -> Value {
        self.team_fields
            .clone()
            .unwrap_or_else(|| self.personal_fields(self.parent.as_deref().and_then(|id| Uuid::parse_str(id).ok())))
    }

    // As the team had it, at the top level when its folder is gone.
    pub(super) fn to_team(&self, kept: &Value, has_folder: impl Fn(&str) -> bool) -> Value {
        let mut fields = kept.clone();
        if let (Some(parent), Value::Object(members)) = (&self.parent, &mut fields)
            && !has_folder(parent)
        {
            members.remove(parent_member(self.kind));
        }
        fields
    }

    // Whether the personal server has this copy under its id, and not one from before it left.
    pub(super) fn agreed(&self, base: &BaseRow) -> bool {
        base.deleted.is_none()
            && base.fields.as_ref().is_some_and(|fields| {
                let record = LocalRecord {
                    record_id: base.key.record_id.clone(),
                    fields: fields.clone(),
                    standing: Standing::Syncs,
                };
                Self::of_personal(self.kind, &record).content() == self.content()
            })
    }

    pub(super) fn item(&self) -> TeamItemRef {
        TeamItemRef {
            kind: self.kind,
            id: self.id.clone(),
        }
    }

    pub(super) fn is(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.kind == kind && library_ids_match(&self.id, id)
    }

    pub(super) fn uuid(&self) -> Option<Uuid> {
        Uuid::parse_str(&self.id).ok()
    }

    pub(super) fn newer(&self) -> BTreeMap<String, Value> {
        self.team_fields
            .as_ref()
            .map(|fields| newer(self.kind, fields))
            .unwrap_or_default()
    }

    // What someone wrote, the same in either place. Where it sits and in which order is no reason to ask about it.
    pub(super) fn content(&self) -> String {
        let written = match self.kind {
            TeamLibraryKind::Query => json!([
                self.name,
                self.query,
                self.keyword,
                self.connection.as_ref().map(|id| id.to_lowercase()),
                self.newer(),
            ]),
            _ => json!([self.name, self.newer()]),
        };
        digest_of(&written)
    }

    // Where it sits too, so an undo leaves a copy someone filed elsewhere.
    pub(super) fn whole(&self) -> String {
        digest_of(&json!([
            self.content(),
            self.parent.as_ref().map(|id| id.to_lowercase()),
            self.sort_order
        ]))
    }

    // Whether a move's target says what the source said, or what the person made of it.
    pub(super) fn is_expected(&self, row: &TeamLibraryMove) -> bool {
        let says = self.content();
        says == row.source || row.accepted.as_ref() == Some(&says)
    }

    pub(super) fn is_written_by(&self, row: &TeamLibraryMove) -> bool {
        row.wrote.as_ref() == Some(&self.whole())
    }

    pub(super) fn without_connection(mut self, gone: impl Fn(Uuid) -> bool) -> Self {
        self.connection = self.connection.filter(|id| !Uuid::parse_str(id).is_ok_and(&gone));
        self
    }

    pub(super) fn copy(&self) -> QueryCopy {
        QueryCopy {
            digest: self.content(),
            name: self.name.clone(),
            query: self.query.clone(),
            keyword: self.keyword.clone(),
            connection: self.connection.clone(),
        }
    }

    // The members `content` reads that the copies disagree on, by their names in a team's record.
    pub(super) fn differing(&self, other: &Self) -> Vec<String> {
        let connection = |item: &Self| item.connection.as_ref().map(|id| id.to_lowercase());
        let known = [
            ("name", self.name != other.name),
            ("query", self.query != other.query),
            ("keyword", self.keyword != other.keyword),
            ("connection_client_id", connection(self) != connection(other)),
        ];
        let (mine, theirs) = (self.newer(), other.newer());
        let newer: BTreeSet<&String> = mine
            .keys()
            .chain(theirs.keys())
            .filter(|name| mine.get(*name) != theirs.get(*name))
            .collect();
        known
            .into_iter()
            .filter(|(_, differs)| *differs)
            .map(|(name, _)| name.to_owned())
            .chain(newer.into_iter().cloned())
            .collect()
    }

    fn team_fields(&self, parent: Option<&str>) -> Value {
        let mut fields = json!({"name": self.name, "sort_order": self.sort_order});
        if let Some(parent) = parent {
            fields[parent_member(self.kind)] = Value::from(parent);
        }
        if self.kind == TeamLibraryKind::Query {
            fields["query"] = Value::from(self.query.clone());
            if let Some(keyword) = &self.keyword {
                fields["keyword"] = Value::from(keyword.clone());
            }
            if let Some(connection) = &self.connection {
                fields["connection_client_id"] = Value::from(connection.to_lowercase());
            }
        }
        with_unknown_members(self.kind, self.team_fields.as_ref(), fields)
    }

    // With no times, which the store sets as the copy arrives.
    pub(super) fn personal_fields(&self, parent: Option<Uuid>) -> Value {
        let mut fields = json!({"name": self.name, "sort_order": self.sort_order});
        let parent_member = match self.kind {
            TeamLibraryKind::Folder => "parent_id",
            _ => "folder_id",
        };
        if let Some(parent) = parent {
            fields[parent_member] = Value::from(uuid_id(parent));
        }
        if self.kind == TeamLibraryKind::Query {
            fields["query"] = Value::from(self.query.clone());
            if let Some(keyword) = &self.keyword {
                fields["keyword"] = Value::from(keyword.clone());
            }
            if let Some(connection) = self.connection.as_deref().and_then(|id| Uuid::parse_str(id).ok()) {
                fields["connection_id"] = Value::from(uuid_id(connection));
            }
        }
        fields
    }
}

pub(super) fn find<'a>(items: &'a [Placed], kind: TeamLibraryKind, id: &str) -> Option<&'a Placed> {
    items.iter().find(|item| item.is(kind, id))
}

// What My Queries has beside one team, and what the other teams this device reads have.
#[derive(Default)]
pub(super) struct Elsewhere {
    pub(super) mine: Vec<Placed>,
    pub(super) teams: Vec<Placed>,
}

impl Elsewhere {
    // One id in My Queries and the team is how a publish keeps an item, and says nothing of a move. That ends once My
    // Queries lets go of it, or another team has it.
    pub(super) fn shares(&self, published: bool, kind: TeamLibraryKind, id: &str) -> bool {
        published && find(&self.mine, kind, id).is_some() && find(&self.teams, kind, id).is_none()
    }

    pub(super) fn took(&self, published: bool, kind: TeamLibraryKind, id: &str) -> bool {
        let has = find(&self.mine, kind, id).or_else(|| find(&self.teams, kind, id));
        has.is_some() && !self.shares(published, kind, id)
    }
}

pub(super) fn inside<'a>(items: &'a [Placed], folder: &'a str) -> impl Iterator<Item = &'a Placed> {
    items.iter().filter(move |item| {
        item.parent
            .as_deref()
            .is_some_and(|parent| library_ids_match(parent, folder))
    })
}

// The named items and everything in the named folders, each folder before what it holds.
pub(super) fn with_contents(items: &[Placed], named: &[TeamItemRef]) -> Vec<Placed> {
    let mut seen: HashSet<(TeamLibraryKind, String)> = HashSet::new();
    let mut out: Vec<Placed> = Vec::new();
    let mut waiting: Vec<&Placed> = named
        .iter()
        .filter_map(|item| find(items, item.kind, &item.id))
        .collect();
    while !waiting.is_empty() {
        let mut next = Vec::new();
        for item in waiting {
            if !seen.insert((item.kind, item.id.to_lowercase())) {
                continue;
            }
            if item.kind == TeamLibraryKind::Folder {
                next.extend(inside(items, &item.id));
            }
            out.push(item.clone());
        }
        waiting = next;
    }
    // A folder named beside one that holds it was reached first.
    let depth = |item: &Placed| {
        let mut depth = 0;
        let mut parent = item.parent.clone();
        while let Some(held) = parent
            .as_deref()
            .and_then(|parent| find(&out, TeamLibraryKind::Folder, parent))
            .filter(|_| depth <= out.len())
        {
            depth += 1;
            parent.clone_from(&held.parent);
        }
        depth
    };
    let mut keyed: Vec<(bool, usize, Placed)> = out
        .iter()
        .map(|item| (item.kind == TeamLibraryKind::Query, depth(item), item.clone()))
        .collect();
    keyed.sort_by_key(|(query, depth, _)| (*query, *depth));
    keyed.into_iter().map(|(_, _, item)| item).collect()
}

// The folders of one request, by their ids in lower case: an item keeps its folder when that comes along.
pub(super) fn folders_of(items: &[Placed]) -> HashSet<String> {
    items
        .iter()
        .filter(|item| item.kind == TeamLibraryKind::Folder)
        .map(|item| item.id.to_lowercase())
        .collect()
}

pub(super) struct Arriving {
    pub(super) source: Placed,
    pub(super) id: String,
    // The whole copy the move writes there; None when the target has the item already.
    pub(super) wrote: Option<String>,
}

// What a move writes, by the id the target keeps each item under, and what it leaves where it was.
pub(super) struct Landing<W> {
    pub(super) writes: Vec<W>,
    pub(super) arriving: Vec<Arriving>,
    pub(super) refused: Vec<(TeamItemRef, TeamLibraryError)>,
}

impl<W> Default for Landing<W> {
    fn default() -> Self {
        Self {
            writes: Vec::new(),
            arriving: Vec::new(),
            refused: Vec::new(),
        }
    }
}

impl<W> Landing<W> {
    fn lands(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.arriving
            .iter()
            .any(|arriving| arriving.source.kind == kind && library_ids_match(&arriving.id, id))
    }

    pub(super) fn rows(&self, from: Option<&str>, to: Option<&str>) -> Vec<TeamLibraryMove> {
        let sources: Vec<Placed> = self.arriving.iter().map(|arriving| arriving.source.clone()).collect();
        self.arriving
            .iter()
            .map(|arriving| TeamLibraryMove {
                kind: arriving.source.kind,
                id: arriving.id.clone(),
                from: from.map(str::to_owned),
                to: to.map(str::to_owned),
                source: arriving.source.content(),
                wrote: arriving.wrote.clone(),
                accepted: None,
                brought: contents_of(&sources, &arriving.source),
                ended: None,
                undone: false,
            })
            .collect()
    }
}

// Everything in a folder, at any depth. Nothing for a query.
pub(super) fn contents_of(items: &[Placed], folder: &Placed) -> Vec<TeamLibraryRef> {
    if folder.kind != TeamLibraryKind::Folder {
        return Vec::new();
    }
    with_contents(items, &[folder.item()])
        .into_iter()
        .filter(|item| !item.is(folder.kind, &folder.id))
        .map(|item| TeamLibraryRef {
            kind: item.kind,
            id: item.id,
        })
        .collect()
}

// The target of a move decides alone: an id it already holds is taken as arrived when it says the same, and is never
// written over when it does not. `together` names the folders of the whole request, also those taken back in it.
pub(super) fn into_team(
    view: &TeamView<'_>,
    moved: &[Placed],
    together: &HashSet<String>,
    asked: &HashSet<(TeamLibraryKind, String)>,
    folder: Option<&str>,
) -> Landing<Planned> {
    let mut landing = Landing::default();
    for item in moved {
        let id = view.id_of(item.kind, &item.id);
        let parent = item
            .parent
            .as_deref()
            .filter(|parent| together.contains(&parent.to_lowercase()))
            .map(|parent| view.id_of(TeamLibraryKind::Folder, parent))
            .filter(|parent| {
                view.held(TeamLibraryKind::Folder, parent).is_some() || landing.lands(TeamLibraryKind::Folder, parent)
            })
            .or_else(|| folder.map(str::to_owned));
        let fields = item.team_fields(parent.as_deref());
        if view.tangled(item.kind, &id, &fields) {
            landing.refused.push((item.item(), TeamLibraryError::IdCaseCollision));
            continue;
        }
        if asked.contains(&(item.kind, id.to_lowercase())) {
            landing.refused.push((item.item(), TeamLibraryError::InConflict));
            continue;
        }
        let wrote = match view.held(item.kind, &id).and_then(Placed::of_team) {
            Some(held) if held.content() != item.content() => {
                landing.refused.push((item.item(), TeamLibraryError::ItemDiffers));
                continue;
            }
            Some(_) => None,
            None => {
                let written = TeamLibraryItem {
                    kind: item.kind,
                    id: id.clone(),
                    fields: fields.clone(),
                };
                landing.writes.push(Planned::Put {
                    kind: item.kind,
                    id: id.clone(),
                    fields,
                    own: false,
                });
                Placed::of_team(&written).map(|written| written.whole())
            }
        };
        landing.arriving.push(Arriving {
            source: item.clone(),
            id,
            wrote,
        });
    }
    landing
}

pub(super) fn into_personal(
    held: &[Placed],
    moved: &[Placed],
    together: &HashSet<String>,
    folder: Option<Uuid>,
) -> Landing<(TeamLibraryKind, Uuid, Value)> {
    let mut landing = Landing::default();
    for item in moved {
        let Some(id) = item.uuid() else {
            landing
                .refused
                .push((item.item(), TeamLibraryError::Malformed { what: "item id" }));
            continue;
        };
        let parent = item
            .parent
            .as_deref()
            .filter(|parent| together.contains(&parent.to_lowercase()))
            .filter(|parent| {
                find(held, TeamLibraryKind::Folder, parent).is_some() || landing.lands(TeamLibraryKind::Folder, parent)
            })
            .and_then(|parent| Uuid::parse_str(parent).ok())
            .or(folder);
        let wrote = match find(held, item.kind, &item.id) {
            Some(held) if held.content() != item.content() => {
                landing.refused.push((item.item(), TeamLibraryError::ItemDiffers));
                continue;
            }
            Some(_) => None,
            None => {
                let fields = item.personal_fields(parent);
                let written = Placed::of_personal(
                    item.kind,
                    &LocalRecord {
                        record_id: uuid_id(id),
                        fields: fields.clone(),
                        standing: Standing::Unknown,
                    },
                );
                landing.writes.push((item.kind, id, fields));
                Some(written.whole())
            }
        };
        landing.arriving.push(Arriving {
            source: item.clone(),
            id: uuid_id(id),
            wrote,
        });
    }
    landing
}

#[cfg(test)]
#[path = "placed_tests.rs"]
mod tests;
