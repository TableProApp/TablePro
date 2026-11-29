//! Where the license ask's days live. The rules are the core's (`tablepro_account::support`); GSettings keeps the
//! days as text in the format the previous release reads and writes, so a downgrade counts on from the same days.

use chrono::NaiveDate;
use tablepro_account::support::UsageDays;
use tablepro_linux_platform::{AppSettings, SettingsError};

const DAY_FORMAT: &str = "%Y-%m-%d";

pub(crate) fn usage_days(settings: &AppSettings) -> UsageDays {
    UsageDays {
        count: settings.usage_days(),
        last_day: parse_day(&settings.last_usage_day()),
    }
}

// Writes only when the day is new, since the app comes to the front many times a day.
pub(crate) fn record_usage_day(settings: &AppSettings, today: NaiveDate) -> Result<UsageDays, SettingsError> {
    let before = usage_days(settings);
    let after = before.recorded(today);
    if after != before {
        settings.set_usage_days(after.count, &day_stamp(today))?;
    }
    Ok(after)
}

pub(crate) fn last_asked(settings: &AppSettings) -> Option<NaiveDate> {
    parse_day(&settings.license_ask_day())
}

pub(crate) fn record_asked(settings: &AppSettings, today: NaiveDate) -> Result<(), SettingsError> {
    settings.set_license_asked(&day_stamp(today))
}

fn day_stamp(day: NaiveDate) -> String {
    day.format(DAY_FORMAT).to_string()
}

fn parse_day(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, DAY_FORMAT).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemorySettings;

    fn day(text: &str) -> NaiveDate {
        parse_day(text).expect("a day")
    }

    #[test]
    fn days_round_trip_as_the_schema_stores_them() {
        assert_eq!(day_stamp(day("2026-01-09")), "2026-01-09");
        assert_eq!(parse_day(""), None);
        assert_eq!(parse_day("09/01/2026"), None);
    }

    #[gtk4::test]
    fn a_day_of_use_is_stored_once_in_the_previous_releases_format() {
        let memory = MemorySettings::new();
        let settings = memory.get();

        record_usage_day(settings, day("2026-11-05")).expect("recorded");
        record_usage_day(settings, day("2026-11-05")).expect("recorded");
        let counted = record_usage_day(settings, day("2026-11-06")).expect("recorded");

        assert_eq!(counted.count, 2);
        assert_eq!(settings.usage_days(), 2);
        assert_eq!(settings.last_usage_day(), "2026-11-06");
        assert_eq!(usage_days(settings), counted);
    }

    #[gtk4::test]
    fn the_day_of_the_ask_is_read_back() {
        let memory = MemorySettings::new();
        let settings = memory.get();
        let never = last_asked(settings);

        record_asked(settings, day("2026-11-29")).expect("recorded");

        assert_eq!(never, None);
        assert_eq!(settings.license_ask_day(), "2026-11-29");
        assert_eq!(last_asked(settings), Some(day("2026-11-29")));
    }
}
