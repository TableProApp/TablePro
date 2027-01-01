// The publish plan the Swift app had (`TeamLibraryPublishPlan`), over the team as this device holds it: the store's
// copy, which already carries the edits still to go up, the bases for what the team deleted, and what only this device
// knows. An item the team holds as it would be sent is left out, so publishing twice writes nothing the second time.
#![expect(
    clippy::disallowed_types,
    reason = "record fields compare as JSON values, as Postgres jsonb does, so member order carries nothing"
)]

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_records::merge::changes_content;
use tablepro_records::record_id::{library_id, library_ids_match};
use tablepro_records::schema::schema;
use tablepro_records::secret_key::is_secret_key;
use tablepro_storage::{
    TeamLibraryItem, TeamLibraryKind, TeamLibraryLocal, TeamLibraryMove, TeamLibraryRef, TeamLibraryRestored,
};
use uuid::Uuid;

use super::placed::Elsewhere;
use super::secrets::{SecretTarget, TEAM_SECRETS, applies};
use crate::adapters::approval;
use crate::api::state::BaseRow;
use crate::api::team_library::{
    TeamConnection, TeamEdit, TeamFolder, TeamItemRef, TeamLibraryError, TeamQuery, TeamSecrets,
};
use crate::api::transport::DeletedReason;

pub(super) fn kind_of(kind: TeamLibraryKind) -> tablepro_records::Kind {
    match kind {
        TeamLibraryKind::Connection => tablepro_records::Kind::LibraryConnection,
        TeamLibraryKind::Folder => tablepro_records::Kind::LibraryFolder,
        TeamLibraryKind::Query => tablepro_records::Kind::LibraryQuery,
    }
}

// The team as the plan reads it.
pub(super) struct TeamView<'a> {
    pub(super) items: &'a [TeamLibraryItem],
    pub(super) bases: &'a [(TeamLibraryKind, BaseRow)],
    pub(super) local: &'a TeamLibraryLocal,
    // What this device keeps against the team's deletion until the person answers, which the store does not hold.
    pub(super) asked: Vec<TeamLibraryItem>,
    // This device's side of each open conflict over members, whose contested ones the store holds as the team has them.
    pub(super) mine: Vec<TeamLibraryItem>,
    pub(super) contested: Vec<Contested>,
    // Every move not over yet as the publish began, and those begun since.
    pub(super) moving: Vec<TeamLibraryMove>,
    pub(super) elsewhere: Elsewhere,
    // The items the team has and this device holds back, as one that waits for approval.
    pub(super) held_back: Vec<TeamItemRef>,
    // Every value that waits for approval or was refused.
    pub(super) review: approval::Held,
    // What this device published from My Queries as the publish began, which a deletion the first pass brings lets go of.
    pub(super) published: Vec<TeamLibraryRef>,
    collided: HashSet<(TeamLibraryKind, String)>,
}

// What the open conflict on an item asks about; `members` is None when one side deleted the item.
pub(super) struct Contested {
    pub(super) kind: TeamLibraryKind,
    pub(super) id: String,
    pub(super) members: Option<Vec<String>>,
}

// What a publish writes, and what a publish of everything leaves to the moves.
#[derive(Default)]
pub(super) struct Plan {
    pub(super) writes: Vec<Planned>,
    pub(super) left_out: Vec<TeamItemRef>,
    pub(super) restored: Vec<TeamLibraryRestored>,
}

impl From<Vec<Planned>> for Plan {
    fn from(writes: Vec<Planned>) -> Self {
        Self {
            writes,
            ..Self::default()
        }
    }
}

// The ids of the bases the team still has: an item that was deleted collides with nothing.
pub(super) fn live_ids(bases: &[(TeamLibraryKind, BaseRow)]) -> impl Iterator<Item = (TeamLibraryKind, &str)> {
    bases
        .iter()
        .filter(|(_, base)| base.deleted.is_none())
        .map(|(kind, base)| (*kind, base.key.record_id.as_str()))
}

// The ids two records of one kind share once lower-cased, tombstones included. Neither record is planned, removed or
// referred to, since picking one would let an edit or a tombstone land on the other (0052, Team scope).
pub(super) fn collisions<'a>(
    ids: impl IntoIterator<Item = (TeamLibraryKind, &'a str)>,
) -> HashSet<(TeamLibraryKind, String)> {
    let mut spellings: HashMap<(TeamLibraryKind, String), &str> = HashMap::new();
    let mut collided = HashSet::new();
    for (kind, id) in ids {
        let key = (kind, id.to_lowercase());
        match spellings.get(&key) {
            Some(held) if *held != id => {
                collided.insert(key);
            }
            Some(_) => {}
            None => {
                spellings.insert(key, id);
            }
        }
    }
    collided
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Planned {
    // `own` marks an item this device holds, which becomes its to remove once the team takes it; a move of someone
    // else's item is not.
    Put {
        kind: TeamLibraryKind,
        id: String,
        fields: Value,
        own: bool,
    },
    // The team deleted it: Keep Mine brings it back, Keep Theirs leaves it deleted (0051, Conflict rules).
    Ask {
        kind: TeamLibraryKind,
        id: String,
        fields: Value,
        own: bool,
    },
    // An edit that changed a member a teammate changed too: the usual conflict, against the team's copy.
    Contest {
        kind: TeamLibraryKind,
        id: String,
        base: Value,
        fields: Value,
        theirs: Value,
    },
    Delete {
        kind: TeamLibraryKind,
        id: String,
    },
}

impl Planned {
    pub(super) fn item(&self) -> TeamItemRef {
        let (Self::Put { kind, id, .. }
        | Self::Ask { kind, id, .. }
        | Self::Contest { kind, id, .. }
        | Self::Delete { kind, id }) = self;
        TeamItemRef {
            kind: *kind,
            id: id.clone(),
        }
    }
}

// An item whose own id, or a folder or connection it names, collides.
pub(super) fn tangled(
    collided: &HashSet<(TeamLibraryKind, String)>,
    kind: TeamLibraryKind,
    id: &str,
    fields: Option<&Value>,
) -> bool {
    let collides = |kind: TeamLibraryKind, id: &str| collided.contains(&(kind, id.to_lowercase()));
    collides(kind, id)
        || [
            ("parent_client_id", TeamLibraryKind::Folder),
            ("folder_client_id", TeamLibraryKind::Folder),
            ("connection_client_id", TeamLibraryKind::Connection),
        ]
        .into_iter()
        .any(|(member, of)| {
            fields
                .and_then(|fields| text(fields, member))
                .is_some_and(|named| collides(of, named))
        })
}

// Whether this device published the item, or claimed it and waits for the team to take it.
pub(super) fn published_by(local: &TeamLibraryLocal, kind: TeamLibraryKind, id: &str) -> bool {
    local.published.iter().any(|held| held.names(kind, id))
        || (local.claims.iter()).any(|claim| claim.kind == kind && library_ids_match(&claim.id, id))
}

impl<'a> TeamView<'a> {
    pub(super) fn new(
        items: &'a [TeamLibraryItem],
        bases: &'a [(TeamLibraryKind, BaseRow)],
        local: &'a TeamLibraryLocal,
    ) -> Self {
        let collided = collisions(
            items
                .iter()
                .map(|item| (item.kind, item.id.as_str()))
                .chain(live_ids(bases)),
        );
        Self {
            items,
            bases,
            local,
            asked: Vec::new(),
            mine: Vec::new(),
            contested: Vec::new(),
            moving: Vec::new(),
            elsewhere: Elsewhere::default(),
            held_back: Vec::new(),
            review: approval::Held::default(),
            published: Vec::new(),
            collided,
        }
    }

    fn collides(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.collided.contains(&(kind, id.to_lowercase()))
    }

    pub(super) fn tangled(&self, kind: TeamLibraryKind, id: &str, fields: &Value) -> bool {
        tangled(&self.collided, kind, id, Some(fields))
    }

    pub(super) fn held(&self, kind: TeamLibraryKind, id: &str) -> Option<&TeamLibraryItem> {
        self.items
            .iter()
            .find(|item| item.kind == kind && library_ids_match(&item.id, id))
    }

    pub(super) fn asked(&self, kind: TeamLibraryKind, id: &str) -> Option<&TeamLibraryItem> {
        self.asked
            .iter()
            .find(|item| item.kind == kind && library_ids_match(&item.id, id))
    }

    pub(super) fn base(&self, kind: TeamLibraryKind, id: &str) -> Option<&BaseRow> {
        self.bases
            .iter()
            .find(|(held, base)| *held == kind && library_ids_match(&base.key.record_id, id))
            .map(|(_, base)| base)
    }

    pub(super) fn deleted(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.base(kind, id)
            .is_some_and(|base| base.deleted == Some(DeletedReason::User))
    }

    // The id the team stores for this entity, live or deleted, else its UUID in lower case (0052, Team scope).
    fn stored_id(&self, kind: TeamLibraryKind, entity: Uuid) -> String {
        let items = self
            .items
            .iter()
            .filter(|item| item.kind == kind)
            .map(|item| item.id.as_str());
        let bases = self
            .bases
            .iter()
            .filter(|(held, _)| *held == kind)
            .map(|(_, base)| base.key.record_id.as_str());
        library_id(entity, items.chain(bases))
    }

    // `stored_id` for an id that is not a UUID too, as the web app once wrote.
    pub(super) fn id_of(&self, kind: TeamLibraryKind, id: &str) -> String {
        match Uuid::parse_str(id) {
            Ok(entity) => self.stored_id(kind, entity),
            Err(_) => self
                .held(kind, id)
                .map_or_else(|| id.to_owned(), |held| held.id.clone()),
        }
    }

    // On its way anywhere, or put here by a move: My Queries does not say what becomes of it.
    fn moving(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.moving.iter().any(|row| row.names(kind, id)) || self.local.moved_in.iter().any(|held| held.names(kind, id))
    }

    fn declines(&self, kind: TeamLibraryKind, id: &str, fields: &Value) -> bool {
        self.local
            .declined
            .iter()
            .any(|copy| copy.kind == kind && library_ids_match(&copy.id, id) && same_item(kind, &copy.fields, fields))
    }

    // Keep Theirs turns this device's copy down for a later publish of it. An edit of the team's copy is the person's
    // own, so it goes up whatever the copy turned down holds (0101).
    fn turns_down(&self, connection: &TeamConnection, id: &str, fields: &Value) -> bool {
        !matches!(connection.secrets, TeamSecrets::Edit { .. })
            && self.declines(TeamLibraryKind::Connection, id, fields)
    }

    pub(super) fn publishes(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.published.iter().any(|held| held.names(kind, id)) || published_by(self.local, kind, id)
    }

    // An edit of an item the team no longer has: the person is asked when the team deleted it and nothing else has the id
    // (0051, Conflict rules). One that moved, or whose deletion is this device's own and not sent yet, stays gone.
    fn takes_edit(&self, kind: TeamLibraryKind, id: &str, opened: &Value, edited: &Value) -> bool {
        if self
            .held_back
            .iter()
            .any(|item| item.kind == kind && library_ids_match(&item.id, id))
        {
            return true;
        }
        self.deleted(kind, id)
            && !self.elsewhere.took(self.publishes(kind, id), kind, id)
            && changes_content(&schema(kind_of(kind)), opened, edited)
    }

    fn upsert(&self, kind: TeamLibraryKind, id: String, fields: Value, own: bool) -> Planned {
        let held = self.held(kind, &id);
        match held {
            None if self.deleted(kind, &id) => Planned::Ask { kind, id, fields, own },
            _ => Planned::Put {
                kind,
                fields: with_unknown_members(kind, held.map(|held| &held.fields), fields),
                id,
                own,
            },
        }
    }
}

// The members of the team's copy this build has no place for stay, as the facade keeps every key it does not carry.
pub(in crate::service) fn with_unknown_members(kind: TeamLibraryKind, held: Option<&Value>, fields: Value) -> Value {
    let (Some(Value::Object(held)), Value::Object(mut fields)) = (held, fields.clone()) else {
        return fields;
    };
    let known = schema(kind_of(kind));
    for (name, value) in held {
        if known.field(name).is_none() && !fields.contains_key(name) {
            fields.insert(name.clone(), value.clone());
        }
    }
    Value::Object(fields)
}

// The server refuses a whole push when a key at any depth names a secret (0051, What syncs).
pub(super) fn without_secret_keys(value: Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .into_iter()
                .filter(|(name, _)| !is_secret_key(name))
                .map(|(name, member)| (name, without_secret_keys(member)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_secret_keys).collect()),
        other => other,
    }
}

fn text<'a>(fields: &'a Value, name: &str) -> Option<&'a str> {
    fields.get(name).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn number(fields: &Value, name: &str) -> i64 {
    fields.get(name).and_then(Value::as_i64).unwrap_or(0)
}

fn same_reference(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => library_ids_match(left, right),
        _ => false,
    }
}

// `TeamLibraryFolderData.matches` and `TeamLibraryQueryData.matches`: names and text as written, references without
// case, and an empty keyword or reference as none.
pub(super) fn same_item(kind: TeamLibraryKind, held: &Value, sent: &Value) -> bool {
    let name = |fields: &Value| fields.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
    let same_text = |member: &str| text(held, member) == text(sent, member);
    let same_ref = |member: &str| same_reference(text(held, member), text(sent, member));
    match kind {
        TeamLibraryKind::Folder => {
            name(held) == name(sent)
                && number(held, "sort_order") == number(sent, "sort_order")
                && same_ref("parent_client_id")
        }
        TeamLibraryKind::Query => {
            name(held) == name(sent)
                && held.get("query").and_then(Value::as_str).unwrap_or("")
                    == sent.get("query").and_then(Value::as_str).unwrap_or("")
                && number(held, "sort_order") == number(sent, "sort_order")
                && same_text("keyword")
                && same_ref("folder_client_id")
                && same_ref("connection_client_id")
        }
        TeamLibraryKind::Connection => with_unknown_members(kind, Some(held), sent.clone()) == *held,
    }
}

fn lower(id: Uuid) -> String {
    id.hyphenated().to_string()
}

pub(super) fn connections(view: &TeamView<'_>, connections: &[TeamConnection]) -> Vec<Planned> {
    let mut planned = Vec::new();
    for connection in connections {
        let kind = TeamLibraryKind::Connection;
        let id = view.stored_id(kind, connection.id);
        let fields = without_secret_keys(connection.settings.clone());
        if view.collides(kind, &id) {
            continue;
        }
        if view
            .held(kind, &id)
            .is_some_and(|held| same_item(kind, &held.fields, &fields))
        {
            continue;
        }
        if view.turns_down(connection, &id, &fields) {
            continue;
        }
        planned.push(view.upsert(kind, id, fields, true));
    }
    planned
}

// The connections whose secrets a publish names, under the id the team stores each, left out where `connections` leaves
// the connection itself out: an id in other case, or a copy Keep Theirs turned down. A publish that names no secret and
// leaves the copy going where the team's goes, using the same secrets, changes no envelope. Every kind a publish has no
// value for keeps the team's envelope, as an edit's kinds it does not name do (0101). `shown` is what the person saw as
// the publish began: a connection the team deleted since still has its secrets sealed for that copy, or for an earlier
// save still asked about.
pub(super) fn secret_targets(
    view: &TeamView<'_>,
    shown: &[TeamLibraryItem],
    connections: &[TeamConnection],
) -> Vec<SecretTarget> {
    connections
        .iter()
        .filter_map(|connection| {
            let kind = TeamLibraryKind::Connection;
            let id = view.stored_id(kind, connection.id);
            let fields = without_secret_keys(connection.settings.clone());
            if view.collides(kind, &id) || view.turns_down(connection, &id, &fields) {
                return None;
            }
            let (secrets, cleared) = match &connection.secrets {
                TeamSecrets::Keep => return None,
                TeamSecrets::Set(secrets) => (secrets.clone(), Vec::new()),
                TeamSecrets::Edit { set, cleared } => (set.clone(), cleared.clone()),
            };
            let here = view.held(kind, &id);
            let against_deletion = here.is_none() && view.deleted(kind, &id);
            let held = here
                .or_else(|| view.asked(kind, &id))
                .or_else(|| {
                    shown
                        .iter()
                        .find(|item| item.kind == kind && library_ids_match(&item.id, &id))
                        .filter(|_| against_deletion)
                })
                .map(|held| held.fields.clone());
            let moved = held.as_ref().is_some_and(|held| changes_secrets(held, &fields));
            if secrets.is_empty() && cleared.is_empty() && !moved {
                return None;
            }
            Some(SecretTarget {
                id,
                fields,
                secrets,
                cleared,
                held,
                against_deletion,
            })
        })
        .collect()
}

// A password's destination names every member any team secret is sealed for. A secret the copy starts or stops using
// also changes its envelopes.
pub(super) fn changes_secrets(held: &Value, edited: &Value) -> bool {
    let to = |fields: &Value| destination(tablepro_records::Kind::LibraryConnection, &SecretKind::Password, fields);
    to(held) != to(edited)
        || TEAM_SECRETS
            .iter()
            .any(|kind| applies(kind, held) != applies(kind, edited))
}

fn object(members: Vec<(&str, Value)>) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect::<Map<String, Value>>(),
    )
}

fn folder_fields(view: &TeamView<'_>, folder: &TeamFolder, held: &HashSet<Uuid>) -> Value {
    let mut members = vec![
        ("name", Value::from(folder.name.clone())),
        ("sort_order", Value::from(folder.sort_order)),
    ];
    if let Some(parent) = folder.parent.filter(|parent| held.contains(parent)) {
        members.push((
            "parent_client_id",
            Value::from(view.stored_id(TeamLibraryKind::Folder, parent)),
        ));
    }
    object(members)
}

fn query_fields(view: &TeamView<'_>, query: &TeamQuery, folders: &HashSet<Uuid>) -> Value {
    let mut members = vec![
        ("name", Value::from(query.name.clone())),
        ("query", Value::from(query.query.clone())),
        ("sort_order", Value::from(query.sort_order)),
    ];
    if let Some(keyword) = query.keyword.as_ref().filter(|keyword| !keyword.is_empty()) {
        members.push(("keyword", Value::from(keyword.clone())));
    }
    if let Some(folder) = query.folder.filter(|folder| folders.contains(folder)) {
        members.push((
            "folder_client_id",
            Value::from(view.stored_id(TeamLibraryKind::Folder, folder)),
        ));
    }
    if let Some(connection) = query.connection {
        members.push(("connection_client_id", Value::from(lower(connection))));
    }
    object(members)
}

// A folder goes after its parent, so the team never holds one under a folder it has not seen yet.
fn parents_first(folders: &[TeamFolder]) -> Vec<&TeamFolder> {
    let mut sorted: Vec<&TeamFolder> = folders.iter().collect();
    sorted.sort_by_key(|folder| folder.sort_order);
    let mut ordered: Vec<&TeamFolder> = Vec::new();
    let mut placed: HashSet<Uuid> = HashSet::new();
    for folder in sorted.iter().copied() {
        place(folder, &sorted, 0, &mut placed, &mut ordered);
    }
    ordered
}

fn place<'a>(
    folder: &'a TeamFolder,
    all: &[&'a TeamFolder],
    depth: usize,
    placed: &mut HashSet<Uuid>,
    ordered: &mut Vec<&'a TeamFolder>,
) {
    if placed.contains(&folder.id) || depth >= all.len() {
        return;
    }
    if let Some(parent) = folder
        .parent
        .and_then(|parent| all.iter().copied().find(|held| held.id == parent))
    {
        place(parent, all, depth + 1, placed, ordered);
    }
    if placed.insert(folder.id) {
        ordered.push(folder);
    }
}

// Every saved query and folder this device holds goes up; the ones it published and no longer holds are removed, and
// what other people keep in a removed folder moves up to its parent first, since a folder delete moves nothing itself.
pub(super) fn saved_queries(view: &TeamView<'_>, folders: &[TeamFolder], queries: &[TeamQuery]) -> Vec<Planned> {
    let folder_ids: HashSet<Uuid> = folders.iter().map(|folder| folder.id).collect();
    let mut touched: HashSet<(TeamLibraryKind, String)> = HashSet::new();
    let mut planned = Vec::new();
    let mut push = |kind: TeamLibraryKind, id: String, fields: Value, planned: &mut Vec<Planned>| {
        if view.moving(kind, &id) {
            return;
        }
        touched.insert((kind, id.to_lowercase()));
        if view.tangled(kind, &id, &fields) {
            return;
        }
        let unchanged = view
            .held(kind, &id)
            .is_some_and(|held| same_item(kind, &held.fields, &fields));
        if !unchanged && !view.declines(kind, &id, &fields) {
            planned.push(view.upsert(kind, id, fields, true));
        }
    };
    for folder in parents_first(folders) {
        let id = view.stored_id(TeamLibraryKind::Folder, folder.id);
        push(
            TeamLibraryKind::Folder,
            id,
            folder_fields(view, folder, &folder_ids),
            &mut planned,
        );
    }
    for query in queries {
        let id = view.stored_id(TeamLibraryKind::Query, query.id);
        push(
            TeamLibraryKind::Query,
            id,
            query_fields(view, query, &folder_ids),
            &mut planned,
        );
    }
    let local: HashSet<(TeamLibraryKind, String)> = folders
        .iter()
        .map(|folder| (TeamLibraryKind::Folder, lower(folder.id)))
        .chain(queries.iter().map(|query| (TeamLibraryKind::Query, lower(query.id))))
        .collect();
    let removed = removed(view, &local);
    planned.extend(moves(view, &touched, &removed));
    planned.extend(deletions(removed));
    planned
}

// What `saved_queries` skips: the moves say what becomes of these.
pub(super) fn left_to_moves(view: &TeamView<'_>, folders: &[TeamFolder], queries: &[TeamQuery]) -> Vec<TeamItemRef> {
    let folders = folders.iter().map(|folder| (TeamLibraryKind::Folder, folder.id));
    let queries = queries.iter().map(|query| (TeamLibraryKind::Query, query.id));
    folders
        .chain(queries)
        .map(|(kind, entity)| TeamItemRef {
            kind,
            id: view.stored_id(kind, entity),
        })
        .filter(|item| view.moving(item.kind, &item.id))
        .collect()
}

// An edit of the team's own copies: what the person changed since each was opened, over the copy the team has now.
pub(super) fn edits(
    view: &TeamView<'_>,
    folders: &[TeamEdit<TeamFolder>],
    queries: &[TeamEdit<TeamQuery>],
) -> Result<Vec<Planned>, TeamLibraryError> {
    let known: HashSet<Uuid> = view
        .items
        .iter()
        .filter(|item| item.kind == TeamLibraryKind::Folder)
        .filter_map(|item| Uuid::parse_str(&item.id).ok())
        .chain(folders.iter().map(|folder| folder.edited.id))
        .collect();
    let edited: Vec<TeamFolder> = folders.iter().map(|folder| folder.edited.clone()).collect();
    let mut planned = Vec::new();
    for folder in parents_first(&edited) {
        let opened = folders
            .iter()
            .find(|held| held.edited.id == folder.id)
            .and_then(|held| held.opened.as_ref());
        planned.extend(edit(
            view,
            TeamLibraryKind::Folder,
            folder.id,
            opened.map(|folder| folder_fields(view, folder, &folder.parent.into_iter().collect())),
            folder_fields(view, folder, &known),
        )?);
    }
    for query in queries {
        let opened = query.opened.as_ref();
        planned.extend(edit(
            view,
            TeamLibraryKind::Query,
            query.edited.id,
            opened.map(|query| query_fields(view, query, &query.folder.into_iter().collect())),
            query_fields(view, &query.edited, &known),
        )?);
    }
    Ok(planned)
}

fn same_member(name: &str, left: &Value, right: &Value) -> bool {
    match name {
        "sort_order" => number(left, name) == number(right, name),
        "parent_client_id" | "folder_client_id" | "connection_client_id" => {
            same_reference(text(left, name), text(right, name))
        }
        _ => text(left, name) == text(right, name),
    }
}

// An open conflict's row has the only copy of what this person wrote before, so a member it asks about waits for the
// choice.
fn edit(
    view: &TeamView<'_>,
    kind: TeamLibraryKind,
    entity: Uuid,
    opened: Option<Value>,
    edited: Value,
) -> Result<Option<Planned>, TeamLibraryError> {
    let id = view.stored_id(kind, entity);
    if view.tangled(kind, &id, &edited) {
        return Ok(None);
    }
    let members = || schema(kind_of(kind)).fields.iter().map(|field| field.key);
    let same = |copy: &Value| members().all(|name| same_member(name, copy, &edited));
    if opened.as_ref().is_some_and(&same) {
        return Ok(None);
    }
    let named = |item: &&TeamLibraryItem| item.kind == kind && library_ids_match(&item.id, &id);
    let conflict = view
        .contested
        .iter()
        .find(|held| held.kind == kind && library_ids_match(&held.id, &id));
    let mine = view.mine.iter().chain(&view.asked).find(named).map(|item| &item.fields);
    let held = view.held(kind, &id).map(|held| held.fields.clone());
    let held = match (held, conflict) {
        (Some(held), None | Some(Contested { members: Some(_), .. })) => held,
        (None, None) => {
            if (opened.as_ref()).is_some_and(|opened| !view.takes_edit(kind, &id, opened, &edited)) {
                return Err(TeamLibraryError::ItemGone);
            }
            let own = opened.is_some()
                && view.deleted(kind, &id)
                && view.elsewhere.shares(view.publishes(kind, &id), kind, &id);
            return Ok(Some(view.upsert(kind, id, edited, own)));
        }
        _ if mine.is_some_and(same) => return Ok(None),
        _ => return Err(TeamLibraryError::InConflict),
    };
    let asked = |name: &str| {
        conflict
            .and_then(|conflict| conflict.members.as_ref())
            .is_some_and(|members| members.iter().any(|member| member == name))
    };
    let mut fields = mine.unwrap_or(&held).clone();
    let mut base = held.clone();
    let mut changed = false;
    let mut contested = false;
    for name in members() {
        let left_alone = opened.as_ref().is_some_and(|opened| same_member(name, opened, &edited));
        if left_alone || same_member(name, &edited, &fields) {
            continue;
        }
        // A reference that is not a UUID has no name in the app, so an editor cannot show it or mean to clear it.
        let unnamed = name.ends_with("_client_id") && text(&held, name).is_some_and(|id| Uuid::parse_str(id).is_err());
        if unnamed && edited.get(name).is_none() {
            continue;
        }
        if asked(name) {
            return Err(TeamLibraryError::InConflict);
        }
        changed = true;
        put(&mut fields, name, edited.get(name));
        let as_opened = opened
            .as_ref()
            .is_some_and(|opened| same_member(name, opened, &held) || (unnamed && opened.get(name).is_none()));
        if !as_opened {
            contested = true;
            put(&mut base, name, opened.as_ref().and_then(|opened| opened.get(name)));
        }
    }
    if !changed {
        return Ok(None);
    }
    if contested {
        return Ok(Some(Planned::Contest {
            kind,
            id,
            base,
            fields,
            theirs: held,
        }));
    }
    Ok(Some(Planned::Put {
        kind,
        id,
        fields,
        own: false,
    }))
}

fn put(fields: &mut Value, name: &str, value: Option<&Value>) {
    let Value::Object(members) = fields else { return };
    match value {
        Some(value) => {
            members.insert(name.to_owned(), value.clone());
        }
        None => {
            members.remove(name);
        }
    }
}

// What this device published that the team still holds and this device no longer has.
fn removed(view: &TeamView<'_>, local: &HashSet<(TeamLibraryKind, String)>) -> Vec<TeamItemRef> {
    let mut removed: Vec<TeamItemRef> = Vec::new();
    let held = view
        .local
        .published
        .iter()
        .filter(|published| published.kind != TeamLibraryKind::Connection)
        .filter(|published| !view.collides(published.kind, &published.id))
        .filter(|published| !view.moving(published.kind, &published.id))
        .filter_map(|published| view.held(published.kind, &published.id))
        .filter(|held| !view.tangled(held.kind, &held.id, &held.fields))
        .filter(|held| !local.contains(&(held.kind, held.id.to_lowercase())));
    for item in held {
        let item = TeamItemRef {
            kind: item.kind,
            id: item.id.clone(),
        };
        if !removed.contains(&item) {
            removed.push(item);
        }
    }
    removed
}

fn container(item: &TeamLibraryItem) -> Option<(&'static str, String)> {
    let member = match item.kind {
        TeamLibraryKind::Folder => "parent_client_id",
        TeamLibraryKind::Query => "folder_client_id",
        TeamLibraryKind::Connection => return None,
    };
    text(&item.fields, member).map(|id| (member, id.to_lowercase()))
}

fn moves(view: &TeamView<'_>, touched: &HashSet<(TeamLibraryKind, String)>, removed: &[TeamItemRef]) -> Vec<Planned> {
    let gone: BTreeSet<String> = removed
        .iter()
        .filter(|item| item.kind == TeamLibraryKind::Folder)
        .map(|item| item.id.to_lowercase())
        .collect();
    let mut items: Vec<&TeamLibraryItem> = view.items.iter().collect();
    items.sort_by(|left, right| left.id.cmp(&right.id));
    let mut planned = Vec::new();
    for item in items {
        let key = (item.kind, item.id.to_lowercase());
        let is_removed = removed
            .iter()
            .any(|gone| gone.kind == item.kind && library_ids_match(&gone.id, &item.id));
        let Some((member, folder)) = container(item) else {
            continue;
        };
        if touched.contains(&key)
            || is_removed
            || !gone.contains(&folder)
            || view.tangled(item.kind, &item.id, &item.fields)
        {
            continue;
        }
        let Some(parent) = surviving_parent(view, &folder, &gone) else {
            continue;
        };
        let mut fields = item.fields.clone();
        if let Value::Object(members) = &mut fields {
            match parent {
                Some(parent) => {
                    members.insert(member.to_owned(), Value::from(parent));
                }
                None => {
                    members.remove(member);
                }
            }
        }
        planned.push(view.upsert(item.kind, item.id.clone(), fields, false));
    }
    planned
}

// The first folder up the chain that stays, or Some(None) for the top. None when a folder on the way collides, so the
// item stays where it is.
fn surviving_parent(view: &TeamView<'_>, folder: &str, gone: &BTreeSet<String>) -> Option<Option<String>> {
    let mut current = Some(folder.to_owned());
    let mut seen = HashSet::new();
    while let Some(id) = current.clone() {
        if view.collides(TeamLibraryKind::Folder, &id) {
            return None;
        }
        if !gone.contains(&id) || !seen.insert(id.clone()) {
            break;
        }
        current = view
            .held(TeamLibraryKind::Folder, &id)
            .and_then(|held| text(&held.fields, "parent_client_id"))
            .map(str::to_lowercase);
    }
    let Some(id) = current.filter(|id| !gone.contains(id)) else {
        return Some(None);
    };
    Some(Some(
        view.held(TeamLibraryKind::Folder, &id)
            .map_or(id, |held| held.id.clone()),
    ))
}

// Queries before folders, as the Swift plan sorted them.
fn deletions(mut removed: Vec<TeamItemRef>) -> Vec<Planned> {
    let name = |kind: TeamLibraryKind| match kind {
        TeamLibraryKind::Connection => "connection",
        TeamLibraryKind::Folder => "folder",
        TeamLibraryKind::Query => "query",
    };
    removed.sort_by_key(|item| std::cmp::Reverse((name(item.kind), item.id.to_lowercase())));
    removed
        .into_iter()
        .map(|item| Planned::Delete {
            kind: item.kind,
            id: item.id,
        })
        .collect()
}

// The named items the team holds, in the spelling it stores, and those still asked about, which answers the question.
pub(super) fn removals(view: &TeamView<'_>, items: &[TeamItemRef]) -> Vec<Planned> {
    let mut planned: Vec<Planned> = Vec::new();
    for item in items {
        if view.collides(item.kind, &item.id) {
            continue;
        }
        let Some(held) = view
            .held(item.kind, &item.id)
            .or_else(|| view.asked(item.kind, &item.id))
            .filter(|held| !view.tangled(held.kind, &held.id, &held.fields))
        else {
            continue;
        };
        let delete = Planned::Delete {
            kind: held.kind,
            id: held.id.clone(),
        };
        if !planned.contains(&delete) {
            planned.push(delete);
        }
    }
    planned
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
