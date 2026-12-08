use std::time::Duration;

// How a run ended, for the line under its results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunEndKind {
    Completed,
    Failed,
    Cancelled,
    TimedOut,
}

// A run's counts as its statements finish: what the results area and the history say about it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RunOutcomeSummary {
    // Statements that finished, each with a result set or a command's count.
    pub statements: u64,
    pub result_sets: u64,
    // Rows the result sets returned, whether or not a limit kept them all.
    pub rows: u64,
    // None until a statement reports how many rows it changed.
    pub rows_affected: Option<u64>,
    pub elapsed: Option<Duration>,
    // None while the run goes on.
    pub end: Option<RunEndKind>,
}

impl RunOutcomeSummary {
    pub fn result_set_finished(&mut self, rows: u64) {
        self.statements = self.statements.saturating_add(1);
        self.result_sets = self.result_sets.saturating_add(1);
        self.rows = self.rows.saturating_add(rows);
    }

    pub fn command_completed(&mut self, rows_affected: Option<u64>) {
        self.statements = self.statements.saturating_add(1);
        if let Some(rows) = rows_affected {
            self.rows_affected = Some(self.rows_affected.unwrap_or(0).saturating_add(rows));
        }
    }

    pub fn finished(&mut self, end: RunEndKind, elapsed: Option<Duration>) {
        self.end = Some(end);
        if elapsed.is_some() {
            self.elapsed = elapsed;
        }
    }

    pub fn duration(&self) -> Option<DurationDisplay> {
        self.elapsed.map(DurationDisplay::of)
    }
}

// The one way every app shows how long a run took; the app writes the unit in its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DurationDisplay {
    UnderOneMillisecond,
    Milliseconds(u64),
    // Under a minute, to the hundredth.
    Seconds { hundredths: u64 },
    MinutesAndSeconds { minutes: u64, seconds: u64 },
}

const NANOS_PER_MILLI: u128 = 1_000_000;
const NANOS_PER_HUNDREDTH: u128 = 10_000_000;
const NANOS_PER_SECOND: u128 = 1_000_000_000;

impl DurationDisplay {
    // Rounded to the nearest unit shown, as the macOS app has shown it: 999.6 ms reads 1000 ms, 59.996 s reads 60.00 s.
    pub fn of(duration: Duration) -> Self {
        let nanos = duration.as_nanos();
        if duration < Duration::from_millis(1) {
            Self::UnderOneMillisecond
        } else if duration < Duration::from_secs(1) {
            Self::Milliseconds(rounded(nanos, NANOS_PER_MILLI))
        } else if duration < Duration::from_secs(60) {
            Self::Seconds {
                hundredths: rounded(nanos, NANOS_PER_HUNDREDTH),
            }
        } else {
            let seconds = rounded(nanos, NANOS_PER_SECOND);
            Self::MinutesAndSeconds {
                minutes: seconds / 60,
                seconds: seconds % 60,
            }
        }
    }
}

fn rounded(nanos: u128, unit: u128) -> u64 {
    u64::try_from(nanos.saturating_add(unit / 2) / unit).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_counts_its_sets_rows_and_changes() {
        let mut summary = RunOutcomeSummary::default();
        summary.result_set_finished(3);
        summary.command_completed(Some(2));
        summary.command_completed(None);
        summary.command_completed(Some(5));
        summary.result_set_finished(0);
        summary.finished(RunEndKind::Completed, Some(Duration::from_millis(42)));

        assert_eq!(
            summary,
            RunOutcomeSummary {
                statements: 5,
                result_sets: 2,
                rows: 3,
                rows_affected: Some(7),
                elapsed: Some(Duration::from_millis(42)),
                end: Some(RunEndKind::Completed),
            }
        );
        assert_eq!(summary.duration(), Some(DurationDisplay::Milliseconds(42)));
    }

    #[test]
    fn a_run_that_changed_nothing_reports_no_count() {
        let mut summary = RunOutcomeSummary::default();
        summary.command_completed(None);
        summary.finished(RunEndKind::Failed, None);

        assert_eq!(summary.rows_affected, None);
        assert_eq!(summary.end, Some(RunEndKind::Failed));
        assert_eq!(summary.duration(), None);
    }

    #[test]
    fn durations_round_to_the_unit_shown() {
        let cases = [
            (Duration::from_micros(400), DurationDisplay::UnderOneMillisecond),
            (Duration::from_millis(1), DurationDisplay::Milliseconds(1)),
            (Duration::from_micros(999_400), DurationDisplay::Milliseconds(999)),
            (Duration::from_micros(999_600), DurationDisplay::Milliseconds(1000)),
            (
                Duration::from_millis(1234),
                DurationDisplay::Seconds { hundredths: 123 },
            ),
            (
                Duration::from_millis(59_996),
                DurationDisplay::Seconds { hundredths: 6000 },
            ),
            (
                Duration::from_secs(60),
                DurationDisplay::MinutesAndSeconds { minutes: 1, seconds: 0 },
            ),
            (
                Duration::from_millis(125_400),
                DurationDisplay::MinutesAndSeconds { minutes: 2, seconds: 5 },
            ),
            (
                Duration::from_millis(119_600),
                DurationDisplay::MinutesAndSeconds { minutes: 2, seconds: 0 },
            ),
            (
                Duration::from_secs(7_260),
                DurationDisplay::MinutesAndSeconds {
                    minutes: 121,
                    seconds: 0,
                },
            ),
        ];
        for (duration, shown) in cases {
            assert_eq!(DurationDisplay::of(duration), shown, "{duration:?}");
        }
    }
}
