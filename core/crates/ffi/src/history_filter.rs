use tablepro_storage::query_history::{HistoryFilter, HistoryRange, HistoryScope, RunSource, StatusFilter};

use crate::error::CoreError;
use crate::history::{HistoryFilterArg, HistorySourceTag, HistoryStatusTag, from_millis, millis};
use crate::library::optional_id;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryRangeTag {
    LastHour,
    Today,
    LastSevenDays,
    LastFourWeeks,
    AllTime,
}

impl From<HistoryRangeTag> for HistoryRange {
    fn from(tag: HistoryRangeTag) -> Self {
        match tag {
            HistoryRangeTag::LastHour => Self::LastHour,
            HistoryRangeTag::Today => Self::Today,
            HistoryRangeTag::LastSevenDays => Self::LastSevenDays,
            HistoryRangeTag::LastFourWeeks => Self::LastFourWeeks,
            HistoryRangeTag::AllTime => Self::AllTime,
        }
    }
}

impl From<HistoryRange> for HistoryRangeTag {
    fn from(range: HistoryRange) -> Self {
        match range {
            HistoryRange::LastHour => Self::LastHour,
            HistoryRange::Today => Self::Today,
            HistoryRange::LastSevenDays => Self::LastSevenDays,
            HistoryRange::LastFourWeeks => Self::LastFourWeeks,
            HistoryRange::AllTime => Self::AllTime,
        }
    }
}

// What the History pane is filtered by. No connection is every connection the active project holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryPaneFilter {
    pub text: String,
    pub connection_id: Option<String>,
    pub sources: Vec<HistorySourceTag>,
    pub status: HistoryStatusTag,
    pub range: HistoryRangeTag,
}

impl TryFrom<HistoryPaneFilter> for HistoryFilter {
    type Error = CoreError;

    fn try_from(filter: HistoryPaneFilter) -> Result<Self, CoreError> {
        let scope = optional_id(filter.connection_id.as_deref())?.map_or(HistoryScope::All, HistoryScope::Connection);
        Ok(Self {
            text: filter.text,
            scope,
            sources: filter.sources.into_iter().map(RunSource::from).collect(),
            status: match filter.status {
                HistoryStatusTag::Any => StatusFilter::Any,
                HistoryStatusTag::Succeeded => StatusFilter::Succeeded,
                HistoryStatusTag::Failed => StatusFilter::Unsuccessful,
            },
            range: filter.range.into(),
        })
    }
}

impl From<HistoryFilter> for HistoryPaneFilter {
    fn from(filter: HistoryFilter) -> Self {
        Self {
            text: filter.text,
            connection_id: match filter.scope {
                HistoryScope::Connection(id) => Some(id.hyphenated().to_string()),
                HistoryScope::All => None,
            },
            sources: filter.sources.into_iter().map(HistorySourceTag::from).collect(),
            status: status_tag(filter.status),
            range: filter.range.into(),
        }
    }
}

// The pane offers Failed alone, which takes in every run that did not succeed.
fn status_tag(status: StatusFilter) -> HistoryStatusTag {
    match status {
        StatusFilter::Any => HistoryStatusTag::Any,
        StatusFilter::Succeeded => HistoryStatusTag::Succeeded,
        StatusFilter::Failed | StatusFilter::Cancelled | StatusFilter::Unsuccessful => HistoryStatusTag::Failed,
    }
}

// The pane's filter as it opens, and as Clear Filters leaves it.
#[uniffi::export]
pub fn history_pane_filter_default(connection_id: Option<String>) -> Result<HistoryPaneFilter, CoreError> {
    let scope = optional_id(connection_id.as_deref())?.map_or(HistoryScope::All, HistoryScope::Connection);
    Ok(HistoryFilter::new(scope).into())
}

// Fails with library.invalid_id for a connection id that is not one.
#[uniffi::export]
pub fn history_pane_filter_is_default(filter: HistoryPaneFilter) -> Result<bool, CoreError> {
    Ok(HistoryFilter::try_from(filter)?.is_default())
}

// The search the pane runs. `start_of_today_ms` is the app's local midnight, for Today; `project_id` narrows every
// connection to the active project's.
#[uniffi::export]
pub fn history_pane_search(
    filter: HistoryPaneFilter,
    project_id: Option<String>,
    now_ms: i64,
    start_of_today_ms: i64,
) -> Result<HistoryFilterArg, CoreError> {
    let filter = HistoryFilter::try_from(filter)?;
    let since = filter.range.since(from_millis(now_ms), from_millis(start_of_today_ms));
    let (connection_ids, project_id) = match filter.scope {
        HistoryScope::Connection(id) => (Some(vec![id.hyphenated().to_string()]), None),
        HistoryScope::All => (None, project_id),
    };
    Ok(HistoryFilterArg {
        text: filter.text.trim().to_owned(),
        connection_ids,
        project_id,
        sources: Some(filter.sources.into_iter().map(HistorySourceTag::from).collect()),
        status: status_tag(filter.status),
        executed_after_ms: since.map(millis),
        executed_before_ms: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONNECTION: &str = "9f1f0c3e-2e3d-4b14-9c3a-1d2f4ad1f6f1";
    const HOUR_MS: i64 = 60 * 60 * 1000;

    #[test]
    fn the_default_shows_the_person_s_own_runs_at_any_time() {
        let filter = history_pane_filter_default(Some(CONNECTION.to_owned())).expect("a filter");

        assert_eq!(
            filter,
            HistoryPaneFilter {
                text: String::new(),
                connection_id: Some(CONNECTION.to_owned()),
                sources: vec![HistorySourceTag::Editor, HistorySourceTag::Explain],
                status: HistoryStatusTag::Any,
                range: HistoryRangeTag::AllTime,
            }
        );
        assert_eq!(history_pane_filter_is_default(filter.clone()), Ok(true));
        assert_eq!(
            history_pane_filter_is_default(HistoryPaneFilter {
                range: HistoryRangeTag::Today,
                ..filter
            }),
            Ok(false)
        );
    }

    #[test]
    fn a_connection_s_search_names_it_and_drops_the_project() {
        let filter = HistoryPaneFilter {
            text: "  orders ".to_owned(),
            status: HistoryStatusTag::Failed,
            range: HistoryRangeTag::LastHour,
            ..history_pane_filter_default(Some(CONNECTION.to_owned())).expect("a filter")
        };

        let search = history_pane_search(filter, Some("project".to_owned()), 10 * HOUR_MS, 0).expect("a search");

        assert_eq!(
            search,
            HistoryFilterArg {
                text: "orders".to_owned(),
                connection_ids: Some(vec![CONNECTION.to_owned()]),
                project_id: None,
                sources: Some(vec![HistorySourceTag::Editor, HistorySourceTag::Explain]),
                status: HistoryStatusTag::Failed,
                executed_after_ms: Some(9 * HOUR_MS),
                executed_before_ms: None,
            }
        );
    }

    #[test]
    fn every_connection_keeps_to_the_project_and_today_starts_at_the_app_s_midnight() {
        let filter = HistoryPaneFilter {
            range: HistoryRangeTag::Today,
            ..history_pane_filter_default(None).expect("a filter")
        };

        let search =
            history_pane_search(filter, Some("project".to_owned()), 30 * HOUR_MS, 22 * HOUR_MS).expect("a search");

        assert_eq!(search.connection_ids, None);
        assert_eq!(search.project_id.as_deref(), Some("project"));
        assert_eq!(search.executed_after_ms, Some(22 * HOUR_MS));
    }

    #[test]
    fn a_connection_id_that_is_not_one_is_refused() {
        let failure = history_pane_filter_default(Some("nope".to_owned())).err();

        assert!(failure.is_some());
    }
}
