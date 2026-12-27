use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{FixedOffset, NaiveDateTime, Offset};
use jiff::Timestamp;
use jiff::tz::{AmbiguousOffset, TimeZone};
use oracledb::{OracleTimeZone, OracleTimestamp};
use tablepro_core::value::{OffsetTimestamp, Temporal};
use tablepro_core::{DriverError, Value};

use super::scalar::naive;
use crate::dialect::day;
use crate::errors::ends_connection;
use crate::session::Session;

// The number a value holds for its region is in no view, so each name's own value says it.
const REGIONS_SQL: &str = "SELECT tzname, TIMESTAMP '2000-01-01 00:00:00 UTC' AT TIME ZONE tzname \
    FROM (SELECT DISTINCT tzname FROM sys.v_$timezone_names) ORDER BY tzname";

const SESSION_ZONES_SQL: &str = "SELECT DBTIMEZONE, SESSIONTIMEZONE FROM sys.dual";

// What a database calls its regions, for all of its connections.
#[derive(Debug, Default)]
pub(crate) struct RegionNames(OnceLock<HashMap<u16, String>>);

#[derive(Debug, Clone)]
struct SessionZones {
    database: TimeZone,
    session: TimeZone,
}

// The names and zones one read needs, asked for when its first value needs them. The session's own zone can change
// between two reads.
pub(crate) struct Zones<'s> {
    session: &'s Session<'s>,
    names: &'s RegionNames,
    of_session: OnceCell<Option<SessionZones>>,
    failure: RefCell<Option<DriverError>>,
}

impl<'s> Zones<'s> {
    pub(crate) fn new(session: &'s Session<'s>, names: &'s RegionNames) -> Self {
        Self {
            session,
            names,
            of_session: OnceCell::new(),
            failure: RefCell::default(),
        }
    }

    // A stop or a lost connection that a question of this met, which is the read's to report.
    pub(crate) fn take_failure(&self) -> Option<DriverError> {
        self.failure.take()
    }

    // The moment as it was stored: with its offset, or in its region.
    pub(super) fn stored(&self, stamp: &OracleTimestamp) -> Option<Value> {
        let utc = naive(stamp)?;
        match stamp.time_zone() {
            Some(OracleTimeZone::Offset(minutes)) => offset_value(utc, FixedOffset::east_opt(i32::from(minutes) * 60)?),
            Some(OracleTimeZone::Region(id)) => {
                let region = self.region(id);
                region
                    .and_then(|name| in_region(utc, name))
                    .or_else(|| offset_value(utc, chrono::Utc.fix()))
            }
            None => offset_value(utc, chrono::Utc.fix()),
        }
    }

    // The moment as the session reads it.
    pub(super) fn local(&self, stamp: &OracleTimestamp) -> Option<Value> {
        let moment = naive(stamp)?;
        let zones = self.of_session.get_or_init(|| self.ask(session_zones).flatten());
        let Some(zones) = zones else {
            return offset_value(moment, chrono::Utc.fix());
        };
        let utc = match stamp.is_utc() {
            true => moment,
            false => zones.database.to_timestamp(civil(moment)?).ok().and_then(utc_of)?,
        };
        let offset = zones.session.to_offset(instant(utc)?);
        offset_value(utc, whole_minutes(offset)?)
    }

    fn region(&self, id: u16) -> Option<&str> {
        if self.names.0.get().is_none()
            && let Some(names) = self.ask(region_names)
        {
            let _ = self.names.0.set(names);
        }
        self.names.0.get()?.get(&id).map(String::as_str)
    }

    fn ask<T>(&self, read: impl FnOnce(&Session<'_>) -> Result<T, DriverError>) -> Option<T> {
        match read(self.session) {
            Ok(answer) => Some(answer),
            Err(error) => {
                if ends_connection(&error) || error == DriverError::Cancelled {
                    self.failure.replace(Some(error));
                }
                None
            }
        }
    }
}

fn region_names(session: &Session<'_>) -> Result<HashMap<u16, String>, DriverError> {
    let mut names = HashMap::new();
    session.each_row(REGIONS_SQL, |row| {
        let name = row.take::<Option<String>>(0)?;
        let sample = row.take::<Option<OracleTimestamp>>(1)?;
        if let (Some(name), Some(OracleTimeZone::Region(id))) = (name, sample.and_then(|sample| sample.time_zone())) {
            names.entry(id).or_insert(name);
        }
        Ok(())
    })?;
    Ok(names)
}

fn session_zones(session: &Session<'_>) -> Result<Option<SessionZones>, DriverError> {
    let mut zones = None;
    session.each_row(SESSION_ZONES_SQL, |row| {
        let mut zone = |index| -> Result<Option<TimeZone>, oracledb::Error> {
            Ok(row.take::<Option<String>>(index)?.as_deref().and_then(zone_named))
        };
        zones = zone(0)?
            .zip(zone(1)?)
            .map(|(database, session)| SessionZones { database, session });
        Ok(())
    })?;
    Ok(zones)
}

// `+07:00` or `Europe/Paris`.
fn zone_named(text: &str) -> Option<TimeZone> {
    let text = text.trim();
    if !text.starts_with(['+', '-']) {
        return TimeZone::get(text).ok();
    }
    let (sign, digits) = text.split_at(1);
    let (hours, minutes) = digits.split_once(':')?;
    let seconds = (hours.parse::<i32>().ok()? * 60 + minutes.parse::<i32>().ok()?) * 60;
    let seconds = if sign == "-" { -seconds } else { seconds };
    jiff::tz::Offset::from_seconds(seconds).ok().map(TimeZone::fixed)
}

// Oracle has no offset of seconds.
fn whole_minutes(offset: jiff::tz::Offset) -> Option<FixedOffset> {
    FixedOffset::east_opt(offset.seconds() / 60 * 60)
}

fn offset_value(utc: NaiveDateTime, offset: FixedOffset) -> Option<Value> {
    // A moment near the last year has no date in every offset.
    utc.checked_add_offset(offset)?;
    let stamp = chrono::DateTime::from_naive_utc_and_offset(utc, offset);
    Some(Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
        stamp,
    ))))
}

// `2024-01-02 03:04:05.5 Europe/Paris`, and the name of the time in use where a clock put back shows the hour twice.
// Where that name doesn't tell the two apart, as `MSK` in 2014 or `+1030`, only the offset does.
fn in_region(utc: NaiveDateTime, name: &str) -> Option<Value> {
    let zone = TimeZone::get(name).ok()?;
    let instant = instant(utc)?;
    let info = zone.to_offset_info(instant);
    let local = utc.checked_add_offset(FixedOffset::east_opt(info.offset().seconds())?)?;
    let abbreviation = match zone.to_ambiguous_timestamp(civil(local)?).offset() {
        AmbiguousOffset::Fold { before, after } => {
            let name_at = |offset: jiff::tz::Offset| {
                let instant = offset.to_timestamp(civil(local)?).ok()?;
                Some(zone.to_offset_info(instant).abbreviation().to_owned())
            };
            let name = info.abbreviation();
            if name_at(before)? == name_at(after)? || !name.chars().all(|c| c.is_ascii_alphabetic()) {
                return offset_value(utc, whole_minutes(info.offset())?);
            }
            format!(" {name}")
        }
        _ => String::new(),
    };
    Some(Value::Text(format!(
        "{} {} {name}{abbreviation}",
        day(local),
        local.format("%H:%M:%S%.f")
    )))
}

fn civil(moment: NaiveDateTime) -> Option<jiff::civil::DateTime> {
    use chrono::{Datelike, Timelike};
    let part = |part: u32| i8::try_from(part).ok();
    jiff::civil::DateTime::new(
        i16::try_from(moment.year()).ok()?,
        part(moment.month())?,
        part(moment.day())?,
        part(moment.hour())?,
        part(moment.minute())?,
        part(moment.second())?,
        i32::try_from(moment.nanosecond()).ok()?,
    )
    .ok()
}

fn instant(utc: NaiveDateTime) -> Option<Timestamp> {
    let utc = utc.and_utc();
    Timestamp::new(utc.timestamp(), i32::try_from(utc.timestamp_subsec_nanos()).ok()?).ok()
}

fn utc_of(instant: Timestamp) -> Option<NaiveDateTime> {
    let nanoseconds = instant.as_nanosecond();
    let seconds = i64::try_from(nanoseconds.div_euclid(1_000_000_000)).ok()?;
    let rest = u32::try_from(nanoseconds.rem_euclid(1_000_000_000)).ok()?;
    chrono::DateTime::from_timestamp(seconds, rest).map(|moment| moment.naive_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(text: &str) -> NaiveDateTime {
        text.parse().unwrap()
    }

    fn shown(utc: &str, region: &str) -> Option<String> {
        match in_region(moment(utc), region)? {
            Value::Text(text) => Some(text),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_region_is_shown_with_its_own_clock() {
        assert_eq!(
            shown("2024-01-02T02:04:05.5", "Europe/Paris").as_deref(),
            Some("2024-01-02 03:04:05.500 Europe/Paris")
        );
        assert_eq!(
            shown("2024-07-02T02:04:05", "Europe/Paris").as_deref(),
            Some("2024-07-02 04:04:05 Europe/Paris")
        );
        assert_eq!(shown("2024-01-02T00:00:00", "No/Where"), None);
    }

    #[test]
    fn an_hour_that_comes_twice_says_which_one_it_is() {
        assert_eq!(
            shown("2024-10-27T00:30:00", "Europe/Paris").as_deref(),
            Some("2024-10-27 02:30:00 Europe/Paris CEST")
        );
        assert_eq!(
            shown("2024-10-27T01:30:00", "Europe/Paris").as_deref(),
            Some("2024-10-27 02:30:00 Europe/Paris CET")
        );
    }

    #[test]
    fn an_hour_that_comes_twice_under_one_name_keeps_its_offset() {
        let read = |utc: &str, region: &str| match in_region(moment(utc), region) {
            Some(Value::TimestampTz(Temporal::Finite(stamp))) => stamp.to_string(),
            other => panic!("{other:?}"),
        };

        for (utc, region, expected) in [
            (
                "2024-04-06T14:45:00",
                "Australia/Lord_Howe",
                "2024-04-07T01:45:00+11:00",
            ),
            (
                "2024-04-06T15:15:00",
                "Australia/Lord_Howe",
                "2024-04-07T01:45:00+10:30",
            ),
            ("2014-10-25T21:30:00", "Europe/Moscow", "2014-10-26T01:30:00+04:00"),
            ("2014-10-25T22:30:00", "Europe/Moscow", "2014-10-26T01:30:00+03:00"),
        ] {
            assert_eq!(read(utc, region), expected);
        }
        assert_eq!(
            shown("2024-04-06T16:00:00", "Australia/Lord_Howe").as_deref(),
            Some("2024-04-07 02:30:00 Australia/Lord_Howe")
        );
    }

    #[test]
    fn a_zone_is_an_offset_or_a_region() {
        let offset = |text: &str| zone_named(text).map(|zone| zone.to_offset(Timestamp::UNIX_EPOCH).seconds());

        assert_eq!(offset("+07:00"), Some(25_200));
        assert_eq!(offset("-03:30"), Some(-12_600));
        assert_eq!(offset("Asia/Tokyo"), Some(32_400));
        assert_eq!(offset("Nowhere"), None);
    }

    #[test]
    fn a_moment_goes_to_an_instant_and_back() {
        for text in ["1969-12-31T23:59:59.250", "2024-02-29T12:00:00.000000001"] {
            assert_eq!(instant(moment(text)).and_then(utc_of), Some(moment(text)), "{text}");
        }
    }
}
