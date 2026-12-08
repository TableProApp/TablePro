use std::time::{Duration, SystemTime};

use uuid::Uuid;

use super::{HistoryQuery, RunSource, StatusFilter};

// The History pane's time menu, newest first. Today starts at the app's local midnight, which only its calendar knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryRange {
    LastHour,
    Today,
    LastSevenDays,
    LastFourWeeks,
    AllTime,
}

impl HistoryRange {
    pub const ALL: [Self; 5] = [
        Self::LastHour,
        Self::Today,
        Self::LastSevenDays,
        Self::LastFourWeeks,
        Self::AllTime,
    ];

    pub fn since(self, now: SystemTime, start_of_today: SystemTime) -> Option<SystemTime> {
        let back = |hours: u64| now.checked_sub(Duration::from_secs(hours * 60 * 60));
        match self {
            Self::LastHour => back(1),
            Self::Today => Some(start_of_today),
            Self::LastSevenDays => back(7 * 24),
            Self::LastFourWeeks => back(28 * 24),
            Self::AllTime => None,
        }
    }
}

// The pane's connection, or every connection the active project holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryScope {
    Connection(Uuid),
    All,
}

// What the History pane is filtered by. The scope is where the pane looks, not a narrowing, so the default ignores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryFilter {
    pub text: String,
    pub scope: HistoryScope,
    pub sources: Vec<RunSource>,
    pub status: StatusFilter,
    pub range: HistoryRange,
}

impl HistoryFilter {
    // The person's own runs: what the editor and Explain ran, not what browsing, saving or a client did for them.
    pub const DEFAULT_SOURCES: [RunSource; 2] = [RunSource::Editor, RunSource::Explain];

    pub fn new(scope: HistoryScope) -> Self {
        Self {
            text: String::new(),
            scope,
            sources: Self::DEFAULT_SOURCES.to_vec(),
            status: StatusFilter::Any,
            range: HistoryRange::AllTime,
        }
    }

    pub fn is_default(&self) -> bool {
        let defaults = Self::new(self.scope);
        self.text.trim().is_empty()
            && self.status == defaults.status
            && self.range == defaults.range
            && same_sources(&self.sources, &defaults.sources)
    }

    // A narrowing is cleared and the scope kept, as the pane's Clear Filters does.
    pub fn cleared(&self) -> Self {
        Self::new(self.scope)
    }

    // `project` is the active project's connections in All, None outside a project.
    pub fn query(&self, now: SystemTime, start_of_today: SystemTime, project: Option<Vec<Uuid>>) -> HistoryQuery {
        let mut query = HistoryQuery::from_input(self.text.trim());
        match self.scope {
            HistoryScope::Connection(id) => query.connection = Some(id),
            HistoryScope::All => query.connections = project,
        }
        query.sources = Some(self.sources.clone());
        query.status = self.status;
        query.executed_after = self.range.since(now, start_of_today);
        query
    }
}

fn same_sources(left: &[RunSource], right: &[RunSource]) -> bool {
    left.iter().all(|source| right.contains(source)) && right.iter().all(|source| left.contains(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn connection() -> Uuid {
        Uuid::from_u128(7)
    }

    #[test]
    fn a_new_filter_is_the_default_in_either_scope() {
        assert!(HistoryFilter::new(HistoryScope::Connection(connection())).is_default());
        assert!(HistoryFilter::new(HistoryScope::All).is_default());
    }

    #[test]
    fn any_narrowing_leaves_the_default() {
        let base = HistoryFilter::new(HistoryScope::All);
        let narrowed = [
            HistoryFilter {
                text: "orders".to_owned(),
                ..base.clone()
            },
            HistoryFilter {
                status: StatusFilter::Unsuccessful,
                ..base.clone()
            },
            HistoryFilter {
                range: HistoryRange::Today,
                ..base.clone()
            },
            HistoryFilter {
                sources: RunSource::ALL.to_vec(),
                ..base.clone()
            },
            HistoryFilter {
                sources: Vec::new(),
                ..base.clone()
            },
        ];
        for filter in narrowed {
            assert!(!filter.is_default(), "{filter:?}");
            assert!(filter.cleared().is_default());
        }
    }

    #[test]
    fn blank_text_and_reordered_sources_are_still_the_default() {
        let filter = HistoryFilter {
            text: "  \t".to_owned(),
            sources: vec![RunSource::Explain, RunSource::Editor],
            ..HistoryFilter::new(HistoryScope::All)
        };
        assert!(filter.is_default());
    }

    #[test]
    fn ranges_reach_back_from_now_and_today_from_the_app_s_midnight() {
        let now = at(100 * 24 * 3600 + 15 * 3600);
        let midnight = at(100 * 24 * 3600 - 2 * 3600);
        let since = |range: HistoryRange| range.since(now, midnight);

        assert_eq!(since(HistoryRange::LastHour), Some(at(100 * 24 * 3600 + 14 * 3600)));
        assert_eq!(since(HistoryRange::Today), Some(midnight));
        assert_eq!(since(HistoryRange::LastSevenDays), Some(at(93 * 24 * 3600 + 15 * 3600)));
        assert_eq!(since(HistoryRange::LastFourWeeks), Some(at(72 * 24 * 3600 + 15 * 3600)));
        assert_eq!(since(HistoryRange::AllTime), None);
    }

    #[test]
    fn the_query_carries_the_scope_sources_status_and_range() {
        let filter = HistoryFilter {
            text: " select  users ".to_owned(),
            status: StatusFilter::Succeeded,
            range: HistoryRange::LastHour,
            ..HistoryFilter::new(HistoryScope::Connection(connection()))
        };

        let query = filter.query(at(7200), at(0), Some(vec![Uuid::from_u128(9)]));

        assert_eq!(query.terms(), ["select", "users"]);
        assert_eq!(query.connection, Some(connection()));
        assert_eq!(query.connections, None);
        assert_eq!(query.sources, Some(vec![RunSource::Editor, RunSource::Explain]));
        assert_eq!(query.status, StatusFilter::Succeeded);
        assert_eq!(query.executed_after, Some(at(3600)));
        assert_eq!(query.executed_before, None);
    }

    #[test]
    fn every_connection_keeps_to_the_project() {
        let project = vec![Uuid::from_u128(1), Uuid::from_u128(2)];
        let query = HistoryFilter::new(HistoryScope::All).query(at(0), at(0), Some(project.clone()));

        assert_eq!(query.connection, None);
        assert_eq!(query.connections, Some(project));
        assert_eq!(query.executed_after, None);
    }
}
