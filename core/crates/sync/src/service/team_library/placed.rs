// A saved query or folder read the same from My Queries and from a team (0157), so a move compares and writes either.

#![expect(
    clippy::disallowed_types,
    reason = "record fields compare as JSON values, as Postgres jsonb does, so member order carries nothing"
)]

use std::collections::HashSet;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind};
use uuid::Uuid;

use super::plan::{Planned, TeamView, with_unknown_members};
use crate::api::adapter::LocalRecord;
use crate::api::state::{BaseRow, Standing};
use crate::api::team_library::{TeamItemRef, TeamLibraryError};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Placed {
    pub(super) kind: TeamLibraryKind,
    // As its place spells it.
    pub(super) id: String,
    pub(super) name: String,
    query: String,
    keyword: Option<String>,
    connection: Option<String>,
    pub(super) parent: Option<String>,
    sort_order: i64,
    pub(super) standing: Standing,
    // The team's copy, whose members this build has no place for go with it.
    team_fields: Option<Value>,
}

fn text(fields: &Value, name: &str) -> Option<String> {
    fields
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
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
        let parent = match item.kind {
            TeamLibraryKind::Folder => "parent_client_id",
            TeamLibraryKind::Query => "folder_client_id",
            TeamLibraryKind::Connection => return None,
        };
        Some(Self {
            team_fields: Some(item.fields.clone()),
            ..Self::read(item.kind, &item.id, &item.fields, parent, "connection_client_id")
        })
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
                Self::of_personal(self.kind, &record).digest() == self.digest()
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

    // What the person wrote. Where it sits and in which order is no reason to keep two copies.
    pub(super) fn digest(&self) -> String {
        let content = match self.kind {
            TeamLibraryKind::Query => json!([
                self.name,
                self.query,
                self.keyword,
                self.connection.as_ref().map(|id| id.to_lowercase())
            ]),
            _ => json!([self.name]),
        };
        hex::encode(Sha256::digest(content.to_string().as_bytes()))
    }

    fn team_fields(&self, parent: Option<&str>) -> Value {
        let mut fields = json!({"name": self.name, "sort_order": self.sort_order});
        let parent_member = match self.kind {
            TeamLibraryKind::Folder => "parent_client_id",
            _ => "folder_client_id",
        };
        if let Some(parent) = parent {
            fields[parent_member] = Value::from(parent);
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

// What a move writes, by the id the target keeps each item under, and what it leaves where it was.
#[derive(Debug, Default)]
pub(super) struct Landing<W> {
    pub(super) writes: Vec<W>,
    // The source copy with its id in the target.
    pub(super) arriving: Vec<(Placed, String)>,
    pub(super) refused: Vec<(TeamItemRef, TeamLibraryError)>,
}

// The target of a move decides alone: an id it already holds is taken as arrived when it says the same, and is never
// written over when it does not.
pub(super) fn into_team(view: &TeamView<'_>, moved: &[Placed], folder: Option<&str>) -> Landing<Planned> {
    let mut landing = Landing {
        writes: Vec::new(),
        arriving: Vec::new(),
        refused: Vec::new(),
    };
    for item in moved {
        let id = view.id_of(item.kind, &item.id);
        let parent = match item.parent.as_deref() {
            Some(parent) if find(moved, TeamLibraryKind::Folder, parent).is_some() => {
                Some(view.id_of(TeamLibraryKind::Folder, parent))
            }
            _ => folder.map(str::to_owned),
        };
        let fields = item.team_fields(parent.as_deref());
        if view.tangled(item.kind, &id, &fields) {
            landing.refused.push((item.item(), TeamLibraryError::IdCaseCollision));
            continue;
        }
        if view.asked(item.kind, &id).is_some() {
            landing.refused.push((item.item(), TeamLibraryError::InConflict));
            continue;
        }
        match view.held(item.kind, &id).and_then(Placed::of_team) {
            Some(held) if held.digest() != item.digest() => {
                landing.refused.push((item.item(), TeamLibraryError::ItemDiffers));
                continue;
            }
            Some(_) => {}
            None => landing.writes.push(Planned::Put {
                kind: item.kind,
                id: id.clone(),
                fields,
                own: false,
            }),
        }
        landing.arriving.push((item.clone(), id));
    }
    landing
}

pub(super) fn into_personal(
    held: &[Placed],
    moved: &[Placed],
    folder: Option<Uuid>,
) -> Landing<(TeamLibraryKind, Uuid, Value)> {
    let mut landing = Landing {
        writes: Vec::new(),
        arriving: Vec::new(),
        refused: Vec::new(),
    };
    for item in moved {
        let Some(id) = item.uuid() else {
            landing
                .refused
                .push((item.item(), TeamLibraryError::Malformed { what: "item id" }));
            continue;
        };
        let parent = match item.parent.as_deref() {
            Some(parent) if find(moved, TeamLibraryKind::Folder, parent).is_some() => Uuid::parse_str(parent).ok(),
            _ => folder,
        };
        match find(held, item.kind, &item.id) {
            Some(held) if held.digest() != item.digest() => {
                landing.refused.push((item.item(), TeamLibraryError::ItemDiffers));
                continue;
            }
            Some(_) => {}
            None => landing.writes.push((item.kind, id, item.personal_fields(parent))),
        }
        landing.arriving.push((item.clone(), uuid_id(id)));
    }
    landing
}

#[cfg(test)]
#[path = "placed_tests.rs"]
mod tests;
