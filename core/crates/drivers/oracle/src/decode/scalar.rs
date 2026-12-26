use chrono::{NaiveDate, NaiveDateTime};
use oracledb::{Metadata, OracleIntervalDS, OracleIntervalYM, OracleNumber, OracleTimestamp};
use tablepro_core::Value;
use tablepro_core::column::ColumnKind;
use tablepro_core::value::{OffsetTimestamp, SqlDecimal, SqlInterval, Temporal, UndecodableReason};

use super::{other, undecodable};
use crate::column_type::number_kind;

pub(super) fn number(number: &OracleNumber, metadata: &Metadata) -> Value {
    let text = number.to_string();
    let kind = number_kind(
        Some(u32::from(metadata.precision())).filter(|digits| *digits > 0),
        Some(i32::from(metadata.scale())),
    );
    if matches!(kind, ColumnKind::Integer(_))
        && let Ok(integer) = text.parse()
    {
        return Value::Int(integer);
    }
    match text.parse::<SqlDecimal>() {
        Ok(decimal) => Value::Decimal(decimal),
        Err(_) => undecodable(metadata, UndecodableReason::OutOfRange),
    }
}

pub(super) fn timestamp(stamp: &OracleTimestamp, metadata: &Metadata) -> Value {
    match naive(stamp) {
        Some(stamp) => Value::Timestamp(Temporal::Finite(stamp)),
        None => undecodable(metadata, UndecodableReason::OutOfRange),
    }
}

// The crate reads the instant in UTC and drops the offset it was stored with.
pub(super) fn timestamp_utc(stamp: &OracleTimestamp, metadata: &Metadata) -> Value {
    match naive(stamp) {
        Some(stamp) => Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
            stamp.and_utc().fixed_offset(),
        ))),
        None => undecodable(metadata, UndecodableReason::OutOfRange),
    }
}

fn naive(stamp: &OracleTimestamp) -> Option<NaiveDateTime> {
    // Oracle has no year 0, where chrono counts 1 BC as 0.
    let year = i32::from(stamp.year());
    let year = if year < 0 { year + 1 } else { year };
    NaiveDate::from_ymd_opt(year, u32::from(stamp.month()), u32::from(stamp.day()))?.and_hms_nano_opt(
        u32::from(stamp.hour()),
        u32::from(stamp.minute()),
        u32::from(stamp.second()),
        stamp.nanoseconds(),
    )
}

pub(super) fn day_interval(interval: &OracleIntervalDS, metadata: &Metadata) -> Value {
    // An interval keeps microseconds; one with a finer part is shown as the server's own text.
    if interval.nanoseconds() % 1_000 != 0 {
        return other(metadata, day_interval_text(interval));
    }
    let seconds =
        i64::from(interval.hours()) * 3_600 + i64::from(interval.minutes()) * 60 + i64::from(interval.seconds());
    Value::Interval(SqlInterval {
        months: 0,
        days: interval.days(),
        microseconds: seconds * 1_000_000 + i64::from(interval.nanoseconds() / 1_000),
    })
}

fn day_interval_text(interval: &OracleIntervalDS) -> String {
    let negative = interval.days() < 0
        || interval.hours() < 0
        || interval.minutes() < 0
        || interval.seconds() < 0
        || interval.nanoseconds() < 0;
    format!(
        "{}{:02} {:02}:{:02}:{:02}.{:09}",
        if negative { '-' } else { '+' },
        interval.days().unsigned_abs(),
        interval.hours().unsigned_abs(),
        interval.minutes().unsigned_abs(),
        interval.seconds().unsigned_abs(),
        interval.nanoseconds().unsigned_abs(),
    )
}

pub(super) fn year_interval(interval: &OracleIntervalYM, metadata: &Metadata) -> Value {
    let months = interval
        .years()
        .checked_mul(12)
        .and_then(|months| months.checked_add(i32::from(interval.months())));
    match months {
        Some(months) => Value::Interval(SqlInterval {
            months,
            days: 0,
            microseconds: 0,
        }),
        None => undecodable(metadata, UndecodableReason::OutOfRange),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_before_christ_is_read_without_a_year_zero() {
        let ides = OracleTimestamp::new_date(-44, 3, 15).unwrap();
        let leap = OracleTimestamp::new_timestamp(2024, 2, 29, 23, 59, 59, 123_456_789).unwrap();

        assert_eq!(naive(&ides).unwrap().to_string(), "-0043-03-15 00:00:00");
        assert_eq!(naive(&leap).unwrap().to_string(), "2024-02-29 23:59:59.123456789");
    }

    #[test]
    fn an_interval_finer_than_a_microsecond_keeps_every_digit() {
        let interval = OracleIntervalDS::new(-3, -4, -5, -6, -789_000_001);

        assert_eq!(day_interval_text(&interval), "-03 04:05:06.789000001");
    }
}
