//! Open Quickly: the fuzzy matcher, the qualified `schema.name` search
//! and the ranking every app's palette lists its rows by. The macOS
//! quick switcher is the reference (core ADR 0095); an app gathers the
//! rows and words them, the core ranks them.

mod matching;
mod qualified;
mod search_index;

pub use matching::{FuzzyMatch, FuzzyScratch, Graphemes, fuzzy_match, fuzzy_score, matches};
pub use qualified::{QualifiedQuery, location};
pub use search_index::{Cancelled, Group, GroupHeader, Hit, QuickOpenItem, SearchIndex};

/// The most rows a search or one browsed section lists.
pub const MAX_RESULTS: usize = 200;
/// The most rows the Recent group lists.
pub const RECENT_LIMIT: usize = 10;

const SUBTITLE_MATCH_PENALTY: f64 = 0.6;
const KEYWORD_MATCH_WEIGHT: f64 = 1.0;
const FRECENCY_BOOST: f64 = 0.5;
const OPEN_TAB_BOOST: f64 = 1.2;
const CONTAINER_MATCH_WEIGHT: f64 = 0.5;
const OTHER_SCHEMA_WEIGHT: f64 = 0.97;

/// What a row is, which weighs its rank and names its section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickOpenKind {
    Table,
    View,
    SystemTable,
    Database,
    Schema,
    Procedure,
    Function,
    Trigger,
    Type,
    SavedQuery,
    History,
    Connection,
    Command,
}

impl QuickOpenKind {
    /// The order sections are listed in, and the tie-break between two rows that rank the same.
    pub const DISPLAY_ORDER: [Self; 13] = [
        Self::Table,
        Self::View,
        Self::SystemTable,
        Self::Database,
        Self::Schema,
        Self::Procedure,
        Self::Function,
        Self::Trigger,
        Self::Type,
        Self::SavedQuery,
        Self::History,
        Self::Connection,
        Self::Command,
    ];

    pub fn display_index(self) -> usize {
        Self::DISPLAY_ORDER
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(Self::DISPLAY_ORDER.len())
    }

    fn rank_weight(self) -> f64 {
        match self {
            Self::Table => 1.0,
            Self::View => 0.98,
            Self::SystemTable => 0.85,
            Self::Database => 0.95,
            Self::Schema => 0.93,
            Self::Procedure | Self::Function => 0.92,
            Self::Trigger | Self::Type => 0.91,
            Self::SavedQuery | Self::Connection => 0.9,
            Self::Command => 0.88,
            Self::History => 0.7,
        }
    }
}
