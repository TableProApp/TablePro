//! Where the license ask's record lives. The rules are the core's (`tablepro_account::support`); GSettings keeps the
//! days as text in the format the previous release reads and writes, so a downgrade counts on from the same days.

use chrono::NaiveDate;
use tablepro_account::support::SupportAskState;
use tablepro_linux_platform::{AppSettings, SettingsError};

const DAY_FORMAT: &str = "%Y-%m-%d";

pub(crate) fn read(settings: &AppSettings) -> SupportAskState {
    let mut asked_days: Vec<NaiveDate> = settings
        .license_ask_days()
        .iter()
        .filter_map(|day| parse_day(day))
        .collect();
    // A release before the list kept only license-ask-day, and one run since a downgrade may have asked after the
    // list's last day, so that day counts as an ask too.
    if let Some(latest) = parse_day(&settings.license_ask_day())
        && asked_days.last().is_none_or(|last| latest > *last)
    {
        asked_days.push(latest);
    }
    SupportAskState {
        usage_days: settings.usage_days(),
        last_usage_day: parse_day(&settings.last_usage_day()),
        completed_queries: settings.completed_queries(),
        asked_days,
        usage_days_at_last_ask: settings.license_ask_usage_days(),
    }
}

// Writes only what changed, since a day of use is recorded each time the app comes to the front and a query each
// time one finishes.
pub(crate) fn write(
    settings: &AppSettings,
    before: &SupportAskState,
    after: &SupportAskState,
) -> Result<(), SettingsError> {
    if (after.usage_days, after.last_usage_day) != (before.usage_days, before.last_usage_day) {
        let last = after.last_usage_day.map(day_stamp).unwrap_or_default();
        settings.set_usage_days(after.usage_days, &last)?;
    }
    if after.completed_queries != before.completed_queries {
        settings.set_completed_queries(after.completed_queries)?;
    }
    if (&after.asked_days, after.usage_days_at_last_ask) != (&before.asked_days, before.usage_days_at_last_ask) {
        let days: Vec<String> = after.asked_days.iter().copied().map(day_stamp).collect();
        settings.set_license_asks(&days, after.usage_days_at_last_ask)?;
    }
    Ok(())
}

// Reads the record, applies `change` and writes back what it changed.
pub(crate) fn update(
    settings: &AppSettings,
    change: impl FnOnce(SupportAskState) -> SupportAskState,
) -> Result<SupportAskState, SettingsError> {
    let before = read(settings);
    let after = change(before.clone());
    write(settings, &before, &after)?;
    Ok(after)
}

fn day_stamp(day: NaiveDate) -> String {
    day.format(DAY_FORMAT).to_string()
}

fn parse_day(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, DAY_FORMAT).ok()
}

#[cfg(test)]
mod tests {
    use gio::prelude::SettingsExt as _;
    use tablepro_linux_platform::settings::keys;

    use super::*;
    use crate::test_support::MemorySettings;

    // What a release before the list writes: the day of its last ask only.
    fn older_release_asked(settings: &AppSettings, day: &str) {
        settings.gio().set_string(keys::LICENSE_ASK_DAY, day).expect("written");
    }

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
    fn the_record_round_trips_in_the_previous_releases_formats() {
        let memory = MemorySettings::new();
        let settings = memory.get();

        update(settings, |state| state.recorded_use(day("2026-11-05"))).expect("recorded");
        update(settings, |state| state.recorded_use(day("2026-11-05"))).expect("recorded");
        update(settings, |state| state.recorded_use(day("2026-11-06")).recorded_query()).expect("recorded");
        let stored = update(settings, |state| state.asked(day("2026-11-06"))).expect("recorded");

        assert_eq!(stored.usage_days, 2);
        assert_eq!(stored.completed_queries, 1);
        assert_eq!(stored.asked_days, [day("2026-11-06")]);
        assert_eq!(stored.usage_days_at_last_ask, 2);
        assert_eq!(read(settings), stored);
        assert_eq!(settings.last_usage_day(), "2026-11-06");
        assert_eq!(settings.license_ask_day(), "2026-11-06");
        assert_eq!(settings.license_ask_days(), ["2026-11-06"]);
    }

    #[gtk4::test]
    fn an_ask_an_older_release_recorded_counts() {
        let memory = MemorySettings::new();
        let settings = memory.get();
        older_release_asked(settings, "2026-08-01");

        let read_back = read(settings);

        assert_eq!(read_back.asked_days, [day("2026-08-01")]);
    }

    #[gtk4::test]
    fn an_ask_made_after_a_downgrade_joins_the_list() {
        let memory = MemorySettings::new();
        let settings = memory.get();
        settings
            .set_license_asks(&["2026-05-01".to_owned()], 9)
            .expect("written");
        older_release_asked(settings, "2026-08-01");

        let read_back = read(settings);

        assert_eq!(read_back.asked_days, [day("2026-05-01"), day("2026-08-01")]);
        assert_eq!(read_back.usage_days_at_last_ask, 9);
    }
}
