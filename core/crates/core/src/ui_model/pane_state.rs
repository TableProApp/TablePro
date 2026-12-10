// What a pane that reads something shows. Rows on hand always show: a reload or a failure never covers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneState<E> {
    Loading,
    Empty,
    // Nothing matches the filter, though the unfiltered read has rows; the app offers to clear the filter.
    FilteredEmpty,
    Failed(E),
    Unavailable(Unavailable),
    // A read failed after an earlier one landed: its rows stay, with the failure beside them.
    Loaded { stale_failure: Option<E> },
}

// Why a pane has nothing to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unavailable {
    NotConnected,
    // The engine has no such feature, or a setting turned it off.
    Unsupported,
    NothingSelected,
}

// What the app knows of the pane's read at a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRead<E> {
    pub unavailable: Option<Unavailable>,
    pub has_loaded: bool,
    // No rows on hand, from this read or an earlier one.
    pub is_empty: bool,
    pub filtered: bool,
    pub failure: Option<E>,
}

impl<E> PaneRead<E> {
    pub fn new() -> Self {
        Self {
            unavailable: None,
            has_loaded: false,
            is_empty: true,
            filtered: false,
            failure: None,
        }
    }
}

impl<E> Default for PaneRead<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E> PaneState<E> {
    pub fn resolve(read: PaneRead<E>) -> Self {
        if let Some(reason) = read.unavailable {
            return Self::Unavailable(reason);
        }
        if let Some(failure) = read.failure {
            return if read.is_empty {
                Self::Failed(failure)
            } else {
                Self::Loaded {
                    stale_failure: Some(failure),
                }
            };
        }
        match (read.is_empty, read.has_loaded, read.filtered) {
            (false, _, _) => Self::Loaded { stale_failure: None },
            (true, false, _) => Self::Loading,
            (true, true, true) => Self::FilteredEmpty,
            (true, true, false) => Self::Empty,
        }
    }

    pub fn offers_retry(&self) -> bool {
        match self {
            Self::Failed(_) => true,
            Self::Loaded { stale_failure } => stale_failure.is_some(),
            Self::Loading | Self::Empty | Self::FilteredEmpty | Self::Unavailable(_) => false,
        }
    }

    pub fn map_failure<F>(self, map: impl FnOnce(E) -> F) -> PaneState<F> {
        match self {
            Self::Loading => PaneState::Loading,
            Self::Empty => PaneState::Empty,
            Self::FilteredEmpty => PaneState::FilteredEmpty,
            Self::Failed(failure) => PaneState::Failed(map(failure)),
            Self::Unavailable(reason) => PaneState::Unavailable(reason),
            Self::Loaded { stale_failure } => PaneState::Loaded {
                stale_failure: stale_failure.map(map),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(has_loaded: bool, is_empty: bool) -> PaneRead<&'static str> {
        PaneRead {
            has_loaded,
            is_empty,
            ..PaneRead::new()
        }
    }

    #[test]
    fn nothing_read_yet_is_loading() {
        assert_eq!(PaneState::resolve(read(false, true)), PaneState::Loading);
    }

    #[test]
    fn a_reload_keeps_the_rows_on_screen() {
        for has_loaded in [true, false] {
            assert_eq!(
                PaneState::resolve(read(has_loaded, false)),
                PaneState::Loaded { stale_failure: None }
            );
        }
    }

    #[test]
    fn an_empty_read_tells_a_filter_apart() {
        assert_eq!(PaneState::resolve(read(true, true)), PaneState::Empty);
        assert_eq!(
            PaneState::resolve(PaneRead {
                filtered: true,
                ..read(true, true)
            }),
            PaneState::FilteredEmpty
        );
    }

    #[test]
    fn a_failure_never_covers_rows_on_hand() {
        let stale = PaneState::resolve(PaneRead {
            failure: Some("driver.timeout"),
            ..read(true, false)
        });

        assert_eq!(
            stale,
            PaneState::Loaded {
                stale_failure: Some("driver.timeout")
            }
        );
        assert!(stale.offers_retry());
    }

    #[test]
    fn a_failure_with_nothing_to_show_fills_the_pane() {
        for (has_loaded, is_empty) in [(false, true), (true, true)] {
            let state = PaneState::resolve(PaneRead {
                failure: Some("driver.auth"),
                ..read(has_loaded, is_empty)
            });
            assert_eq!(state, PaneState::Failed("driver.auth"));
            assert!(state.offers_retry());
        }
    }

    #[test]
    fn an_unavailable_pane_reads_nothing_whatever_it_held() {
        let state = PaneState::resolve(PaneRead {
            unavailable: Some(Unavailable::NotConnected),
            failure: Some("driver.connection_lost"),
            ..read(true, false)
        });

        assert_eq!(state, PaneState::Unavailable(Unavailable::NotConnected));
        assert!(!state.offers_retry());
    }

    #[test]
    fn the_failure_maps_without_moving_the_state() {
        let state = PaneState::Loaded {
            stale_failure: Some("driver.busy"),
        }
        .map_failure(str::len);

        assert_eq!(
            state,
            PaneState::Loaded {
                stale_failure: Some(11)
            }
        );
    }
}
