use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::matching::{FuzzyScratch, Graphemes, fuzzy_match, fuzzy_score};
use super::qualified::QualifiedQuery;
use super::{
    CONTAINER_MATCH_WEIGHT, FRECENCY_BOOST, KEYWORD_MATCH_WEIGHT, MAX_RESULTS, OPEN_TAB_BOOST, OTHER_SCHEMA_WEIGHT,
    QuickOpenKind, RECENT_LIMIT, SUBTITLE_MATCH_PENALTY,
};

const CANCEL_STRIDE: usize = 1_024;
// A past query may be a megabyte of script; indexing it whole for 200 rows would take gigabytes.
const BODY_GRAPHEMES: usize = 4_096;

/// One row an app offers. `key` names it across openings, for the
/// person's recent picks; `location` is where it lives, outermost first,
/// for a `schema.name` search. A `foreign` row belongs to a connection
/// other than the one the palette opened over, so it never borrows that
/// connection's recent picks.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickOpenItem {
    pub key: String,
    pub name: String,
    pub kind: QuickOpenKind,
    /// Matched at a lower weight than the name.
    pub subtitle: String,
    /// Matched at the name's weight, as a saved query's keyword is.
    pub keyword: Option<String>,
    // A past query's statement, so a word past its first line still finds it: its head is matched at the subtitle's
    // weight and never shown.
    pub body: Option<String>,
    pub location: Vec<String>,
    pub open_in_tab: bool,
    /// A table in a schema other than the one browsed, listed after the browsed schema's.
    pub outside_browsed_schema: bool,
    pub foreign: bool,
}

impl QuickOpenItem {
    pub fn new(key: impl Into<String>, name: impl Into<String>, kind: QuickOpenKind) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            kind,
            subtitle: String::new(),
            keyword: None,
            body: None,
            location: Vec::new(),
            open_in_tab: false,
            outside_browsed_schema: false,
            foreign: false,
        }
    }
}

/// A row a search kept: its position among the items the index was
/// built from, and the grapheme positions of its name the search
/// matched, empty when the match was elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub index: usize,
    pub matched: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupHeader {
    Recent,
    Section(QuickOpenKind),
}

/// Rows listed under one header when nothing is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub header: GroupHeader,
    pub items: Vec<usize>,
}

/// The caller stopped waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

struct Entry {
    item: QuickOpenItem,
    name: Graphemes,
    subtitle: Graphemes,
    keyword: Option<Graphemes>,
    body: Option<Graphemes>,
    location: Vec<Graphemes>,
    listed: usize,
}

/// The rows one palette opening offers, split and folded once so each
/// keystroke only ranks them.
#[derive(Default)]
pub struct SearchIndex {
    entries: Vec<Entry>,
    listing: Vec<usize>,
}

struct Prepared {
    plain: Graphemes,
    containers: Vec<Graphemes>,
    name: Option<Graphemes>,
}

struct Ranked {
    rank: f64,
    kind: usize,
    length: usize,
    listed: usize,
    index: usize,
}

impl SearchIndex {
    pub fn new(items: Vec<QuickOpenItem>) -> Self {
        let mut entries: Vec<Entry> = items
            .into_iter()
            .map(|mut item| Entry {
                name: Graphemes::new(&item.name),
                subtitle: Graphemes::new(&item.subtitle),
                keyword: item
                    .keyword
                    .as_deref()
                    .filter(|text| !text.is_empty())
                    .map(Graphemes::new),
                // Only its head is kept, as the index matches it.
                body: item
                    .body
                    .take()
                    .filter(|text| !text.is_empty())
                    .map(|text| Graphemes::head(&text, BODY_GRAPHEMES)),
                location: item.location.iter().map(|part| Graphemes::new(part)).collect(),
                listed: 0,
                item,
            })
            .collect();
        let mut listing: Vec<usize> = (0..entries.len()).collect();
        listing.sort_by(|&a, &b| listing_order(&entries[a], &entries[b]).then(a.cmp(&b)));
        for (position, &index) in listing.iter().enumerate() {
            entries[index].listed = position;
        }
        Self { entries, listing }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn item(&self, index: usize) -> Option<&QuickOpenItem> {
        self.entries.get(index).map(|entry| &entry.item)
    }

    /// The rows `typed` matches among `kinds` (every kind for `None`),
    /// best first, at most [`MAX_RESULTS`]. A row's rank is its match
    /// times its kind's weight, the person's `frecency` for its key, an
    /// open tab and a schema other than the browsed one. Empty text lists
    /// every row by name.
    pub fn search(
        &self,
        typed: &str,
        kinds: Option<&[QuickOpenKind]>,
        frecency: &HashMap<String, f64>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Hit>, Cancelled> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Ok(self
                .listing
                .iter()
                .copied()
                .filter(|&index| in_kinds(&self.entries[index], kinds))
                .take(MAX_RESULTS)
                .map(|index| Hit {
                    index,
                    matched: Vec::new(),
                })
                .collect());
        }
        let qualified = QualifiedQuery::parse(typed);
        let prefers_shorter = qualified.as_ref().is_none_or(|query| !query.name.is_empty());
        let prepared = Prepared {
            plain: Graphemes::new(typed),
            containers: qualified
                .as_ref()
                .map(|query| {
                    query
                        .containers
                        .iter()
                        .map(|container| Graphemes::new(container))
                        .collect()
                })
                .unwrap_or_default(),
            name: qualified.as_ref().map(|query| Graphemes::new(&query.name)),
        };
        let mut scratch = FuzzyScratch::default();
        let mut ranked = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if index % CANCEL_STRIDE == 0 && cancelled() {
                return Err(Cancelled);
            }
            if !in_kinds(entry, kinds) {
                continue;
            }
            let Some((score, _)) = best(entry, &prepared, &mut scratch, false) else {
                continue;
            };
            let recalled = if entry.item.foreign {
                0.0
            } else {
                frecency.get(&entry.item.key).copied().unwrap_or(0.0)
            };
            ranked.push(Ranked {
                rank: score * entry.item.kind.rank_weight() * (1.0 + recalled * FRECENCY_BOOST) * boosts(&entry.item),
                kind: entry.item.kind.display_index(),
                length: if prefers_shorter { entry.name.len() } else { 0 },
                listed: entry.listed,
                index,
            });
        }
        if cancelled() {
            return Err(Cancelled);
        }
        ranked.sort_by(|a, b| {
            b.rank
                .partial_cmp(&a.rank)
                .unwrap_or(Ordering::Equal)
                .then(a.kind.cmp(&b.kind))
                .then(a.length.cmp(&b.length))
                .then(a.listed.cmp(&b.listed))
        });
        ranked.truncate(MAX_RESULTS);
        // Only the rows shown carry matched positions, so only they pay for the traceback.
        Ok(ranked
            .into_iter()
            .map(|row| Hit {
                index: row.index,
                matched: best(&self.entries[row.index], &prepared, &mut scratch, true)
                    .map(|(_, matched)| matched)
                    .unwrap_or_default(),
            })
            .collect())
    }

    /// The rows listed when nothing is typed: the `recent` keys first,
    /// newest first, then for a scope narrower than every kind a section
    /// per kind, by name.
    pub fn browse(
        &self,
        kinds: Option<&[QuickOpenKind]>,
        recent: &[String],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Group>, Cancelled> {
        let recent_rows = self.recent(kinds, recent, cancelled)?;
        let mut groups = Vec::new();
        let recent_keys: HashSet<&str> = recent_rows
            .iter()
            .map(|&index| self.entries[index].item.key.as_str())
            .collect();
        if !recent_rows.is_empty() {
            groups.push(Group {
                header: GroupHeader::Recent,
                items: recent_rows,
            });
        }
        if kinds.is_none() {
            return Ok(groups);
        }
        let mut sections: HashMap<QuickOpenKind, Vec<usize>> = HashMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if index % CANCEL_STRIDE == 0 && cancelled() {
                return Err(Cancelled);
            }
            if !in_kinds(entry, kinds) || (!entry.item.foreign && recent_keys.contains(entry.item.key.as_str())) {
                continue;
            }
            sections.entry(entry.item.kind).or_default().push(index);
        }
        for kind in QuickOpenKind::DISPLAY_ORDER {
            let Some(mut rows) = sections.remove(&kind) else {
                continue;
            };
            rows.sort_by_key(|&index| {
                let entry = &self.entries[index];
                (entry.item.outside_browsed_schema, entry.listed)
            });
            rows.truncate(MAX_RESULTS);
            groups.push(Group {
                header: GroupHeader::Section(kind),
                items: rows,
            });
        }
        Ok(groups)
    }

    fn recent(
        &self,
        kinds: Option<&[QuickOpenKind]>,
        recent: &[String],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<usize>, Cancelled> {
        let mut position: HashMap<&str, usize> = HashMap::new();
        for (at, key) in recent.iter().enumerate() {
            position.entry(key.as_str()).or_insert(at);
        }
        let mut placed: Vec<(usize, usize)> = Vec::new();
        let mut taken: HashSet<usize> = HashSet::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if index % CANCEL_STRIDE == 0 && cancelled() {
                return Err(Cancelled);
            }
            if entry.item.foreign || !in_kinds(entry, kinds) {
                continue;
            }
            if let Some(&at) = position.get(entry.item.key.as_str())
                && taken.insert(at)
            {
                placed.push((at, index));
            }
        }
        placed.sort_unstable();
        Ok(placed.into_iter().take(RECENT_LIMIT).map(|(_, index)| index).collect())
    }
}

fn in_kinds(entry: &Entry, kinds: Option<&[QuickOpenKind]>) -> bool {
    kinds.is_none_or(|kinds| kinds.contains(&entry.item.kind))
}

fn boosts(item: &QuickOpenItem) -> f64 {
    let open = if item.open_in_tab { OPEN_TAB_BOOST } else { 1.0 };
    let place = if item.outside_browsed_schema {
        OTHER_SCHEMA_WEIGHT
    } else {
        1.0
    };
    open * place
}

fn listing_order(a: &Entry, b: &Entry) -> Ordering {
    a.name
        .folded_text()
        .cmp(b.name.folded_text())
        .then_with(|| a.item.name.cmp(&b.item.name))
        .then_with(|| a.item.kind.display_index().cmp(&b.item.kind.display_index()))
        .then_with(|| a.item.location.cmp(&b.item.location))
}

fn text_score(
    query: &Graphemes,
    text: &Graphemes,
    scratch: &mut FuzzyScratch,
    positions: bool,
) -> Option<(i32, Vec<usize>)> {
    if positions {
        fuzzy_match(query, text).map(|found| (found.score, found.matched))
    } else {
        fuzzy_score(query, text, scratch).map(|score| (score, Vec::new()))
    }
}

// A dotted query read both ways: the better of the path reading and the plain one.
fn best(entry: &Entry, query: &Prepared, scratch: &mut FuzzyScratch, positions: bool) -> Option<(f64, Vec<usize>)> {
    let plain = plain(entry, &query.plain, scratch, positions);
    let Some(name) = &query.name else {
        return plain;
    };
    let Some(path) = path(entry, &query.containers, name, scratch, positions) else {
        return plain;
    };
    match plain {
        Some(plain) if plain.0 >= path.0 => Some(plain),
        _ => Some(path),
    }
}

fn plain(entry: &Entry, query: &Graphemes, scratch: &mut FuzzyScratch, positions: bool) -> Option<(f64, Vec<usize>)> {
    let name = text_score(query, &entry.name, scratch, positions);
    let keyword = entry
        .keyword
        .as_ref()
        .and_then(|keyword| text_score(query, keyword, scratch, false))
        .map(|(score, _)| f64::from(score) * KEYWORD_MATCH_WEIGHT);
    let subtitle = (!entry.subtitle.is_empty())
        .then(|| text_score(query, &entry.subtitle, scratch, false))
        .flatten()
        .map(|(score, _)| f64::from(score) * SUBTITLE_MATCH_PENALTY);
    let body = entry
        .body
        .as_ref()
        .and_then(|body| text_score(query, body, scratch, false))
        .map(|(score, _)| f64::from(score) * SUBTITLE_MATCH_PENALTY);
    let secondary = [keyword, subtitle, body].into_iter().flatten().reduce(f64::max);
    match (name, secondary) {
        (Some((score, _)), Some(secondary)) if secondary > f64::from(score) => Some((secondary, Vec::new())),
        (Some((score, matched)), _) => Some((f64::from(score), matched)),
        (None, Some(secondary)) => Some((secondary, Vec::new())),
        (None, None) => None,
    }
}

fn path(
    entry: &Entry,
    containers: &[Graphemes],
    name: &Graphemes,
    scratch: &mut FuzzyScratch,
    positions: bool,
) -> Option<(f64, Vec<usize>)> {
    let offset = entry.location.len().checked_sub(containers.len())?;
    let mut container_score = 0.0;
    for (container, place) in containers.iter().zip(&entry.location[offset..]) {
        container_score += f64::from(text_score(container, place, scratch, false)?.0);
    }
    let weighted = container_score * CONTAINER_MATCH_WEIGHT;
    if name.is_empty() {
        return Some((weighted, Vec::new()));
    }
    let (score, matched) = text_score(name, &entry.name, scratch, positions)?;
    Some((f64::from(score) + weighted, matched))
}

#[cfg(test)]
#[path = "search_index_tests.rs"]
mod tests;
