use chrono::{Datelike, NaiveDateTime, Timelike};
use oracledb::{
    DB_TYPE_BINARY_DOUBLE, DB_TYPE_BINARY_FLOAT, DB_TYPE_BOOLEAN, DB_TYPE_NUMBER, DB_TYPE_RAW, DB_TYPE_TIMESTAMP,
    DB_TYPE_TIMESTAMP_TZ, DB_TYPE_VARCHAR, OracleIntervalDS, OracleIntervalYM, OracleNumber, OracleTimestamp,
    ToDbValue,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{SqlInterval, Temporal, Value};
use tablepro_core::{DriverError, UnsupportedFeature};

const MAX_NUMBER_DIGITS: u32 = 38;

const MICROS_PER_SECOND: i64 = 1_000_000;

pub(crate) type Bind = Box<dyn ToDbValue>;

pub(crate) fn encode_params(params: &[BoundParam]) -> Result<Vec<Bind>, DriverError> {
    params.iter().map(encode).collect()
}

pub(crate) fn as_binds(params: &[Bind]) -> Vec<&dyn ToDbValue> {
    params.iter().map(AsRef::as_ref).collect()
}

pub(crate) fn text(text: &str) -> Bind {
    Box::new(text.to_owned())
}

fn encode(param: &BoundParam) -> Result<Bind, DriverError> {
    let kind = param.param_type();
    Ok(match param.value() {
        Value::Null => return null(kind),
        Value::Bool(flag) => Box::new(*flag),
        Value::Int32(integer) => Box::new(OracleNumber::from(*integer)),
        Value::Int(integer) => Box::new(OracleNumber::from(*integer)),
        Value::UInt(integer) => Box::new(OracleNumber::from(*integer)),
        Value::WideInt(integer) => Box::new(number(&integer.to_string())?),
        Value::Decimal(decimal) => Box::new(number(&decimal.to_string())?),
        Value::Float32(real) => Box::new(*real),
        Value::Float64(real) => Box::new(*real),
        Value::Text(value) => Box::new(value.clone()),
        Value::Json(json) => Box::new(json.as_str().to_owned()),
        Value::Other(other) => Box::new(other.text.clone()),
        Value::Bytes(bytes) => Box::new(bytes.clone()),
        Value::Date(Temporal::Finite(date)) => Box::new(timestamp(date.and_time(chrono::NaiveTime::MIN), false)?),
        Value::Timestamp(Temporal::Finite(stamp)) => Box::new(timestamp(*stamp, false)?),
        Value::TimestampTz(Temporal::Finite(stamp)) => Box::new(timestamp(stamp.utc(), true)?),
        Value::Interval(interval) => return self::interval(interval),
        other => {
            return Err(DriverError::Protocol(format!(
                "a {} parameter cannot carry a {} value",
                kind.name(),
                other.variant_name()
            )));
        }
    })
}

fn null(kind: &ParamType) -> Result<Bind, DriverError> {
    Ok(Box::new(match kind {
        ParamType::Bool => DB_TYPE_BOOLEAN,
        ParamType::Int16 | ParamType::Int32 | ParamType::Int64 | ParamType::UInt64 | ParamType::Decimal => {
            DB_TYPE_NUMBER
        }
        ParamType::Float32 => DB_TYPE_BINARY_FLOAT,
        ParamType::Float64 => DB_TYPE_BINARY_DOUBLE,
        ParamType::Bytes => DB_TYPE_RAW,
        ParamType::Date | ParamType::Timestamp => DB_TYPE_TIMESTAMP,
        ParamType::TimestampTz => DB_TYPE_TIMESTAMP_TZ,
        // A NULL in text converts to every other type.
        ParamType::Text
        | ParamType::FixedText
        | ParamType::ServerText(_)
        | ParamType::Json
        | ParamType::JsonBinary
        | ParamType::Interval
        | ParamType::Uuid
        | ParamType::Bits
        | ParamType::Time
        | ParamType::TimeTz => DB_TYPE_VARCHAR,
    }))
}

fn number(text: &str) -> Result<OracleNumber, DriverError> {
    text.parse().map_err(|_| DriverError::Unsupported {
        feature: UnsupportedFeature::NumberWiderThan {
            digits: MAX_NUMBER_DIGITS,
        },
    })
}

// Oracle has no year 0, where chrono counts 1 BC as 0.
pub(crate) fn oracle_year(day: &impl Datelike) -> i32 {
    match day.year() {
        year if year <= 0 => year - 1,
        year => year,
    }
}

fn timestamp(stamp: NaiveDateTime, utc: bool) -> Result<OracleTimestamp, DriverError> {
    let refused = || DriverError::Unsupported {
        feature: UnsupportedFeature::DateOutsideYears {
            first: -4712,
            last: 9999,
        },
    };
    let year = i16::try_from(oracle_year(&stamp))
        .ok()
        .filter(|year| (-4712..=9999).contains(year))
        .ok_or_else(refused)?;
    let part = |part: u32| u8::try_from(part).map_err(|_| refused());
    let make = if utc {
        OracleTimestamp::new_utc_timestamp
    } else {
        OracleTimestamp::new_timestamp
    };
    make(
        year,
        part(stamp.month())?,
        part(stamp.day())?,
        part(stamp.hour())?,
        part(stamp.minute())?,
        part(stamp.second())?,
        stamp.nanosecond().min(999_999_999),
    )
    .map_err(|_| refused())
}

fn interval(interval: &SqlInterval) -> Result<Bind, DriverError> {
    let out_of_range = || DriverError::Unsupported {
        feature: UnsupportedFeature::Interval,
    };
    if interval.months != 0 {
        // Oracle keeps months apart from days: no column holds both.
        if interval.days != 0 || interval.microseconds != 0 {
            return Err(out_of_range());
        }
        let months = i8::try_from(interval.months % 12).map_err(|_| out_of_range())?;
        return Ok(Box::new(OracleIntervalYM::new(interval.months / 12, months)));
    }
    let seconds = i64::from(interval.days) * 86_400 + interval.microseconds / MICROS_PER_SECOND;
    let micros = interval.microseconds % MICROS_PER_SECOND;
    // Every part of an interval carries its sign, so one of mixed signs is brought to a single one first.
    let total = i128::from(seconds) * i128::from(MICROS_PER_SECOND) + i128::from(micros);
    let (seconds, micros) = (
        i64::try_from(total / i128::from(MICROS_PER_SECOND)).map_err(|_| out_of_range())?,
        i32::try_from(total % i128::from(MICROS_PER_SECOND)).map_err(|_| out_of_range())?,
    );
    let days = i32::try_from(seconds / 86_400).map_err(|_| out_of_range())?;
    let part = |part: i64| i8::try_from(part).map_err(|_| out_of_range());
    Ok(Box::new(OracleIntervalDS::new(
        days,
        part(seconds / 3_600 % 24)?,
        part(seconds / 60 % 60)?,
        part(seconds % 60)?,
        micros * 1_000,
    )))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn a_date_before_christ_is_sent_without_a_year_zero() {
        let ides = NaiveDate::from_ymd_opt(-43, 3, 15)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();

        assert_eq!(timestamp(ides, false).unwrap().year(), -44);
        assert!(timestamp(ides.with_year(10_000).unwrap(), false).is_err());
    }

    #[test]
    fn a_number_wider_than_oracle_keeps_is_refused() {
        assert_eq!(number("-12.50").unwrap().to_string(), "-12.5");
        assert!(number(&"9".repeat(200)).is_err());
    }

    #[test]
    fn an_interval_of_months_and_days_has_no_column() {
        let mixed = SqlInterval {
            months: 1,
            days: 2,
            microseconds: 0,
        };

        assert!(interval(&mixed).is_err());
    }
}
