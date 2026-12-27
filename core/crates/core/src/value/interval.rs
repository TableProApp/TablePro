use std::fmt;
use std::str::FromStr;

use thiserror::Error;

const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_MINUTE: i64 = 60 * MICROS_PER_SECOND;
const MICROS_PER_HOUR: i64 = 60 * MICROS_PER_MINUTE;
const HOURS_PER_DAY: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SqlInterval {
    pub months: i32,
    pub days: i32,
    pub microseconds: i64,
}

// How an engine writes an interval. Each reads back as the same value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntervalText {
    // P1DT2H3M4S
    Iso,
    // 2-03
    YearToMonth,
    // 1 02:03:04
    DayToSecond,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IntervalParseError {
    #[error("the interval is neither an ISO 8601 duration nor in the form of an SQL literal")]
    InvalidSyntax,
    #[error("the interval is out of range")]
    OutOfRange,
}

impl SqlInterval {
    pub const ZERO: Self = Self {
        months: 0,
        days: 0,
        microseconds: 0,
    };

    // An interval the form has no place for, as months beside days, comes in ISO 8601.
    pub fn text(&self, form: IntervalText) -> String {
        match form {
            IntervalText::YearToMonth if self.days == 0 && self.microseconds == 0 => {
                let sign = if self.months < 0 { "-" } else { "" };
                let months = self.months.unsigned_abs();
                format!("{sign}{}-{:02}", months / 12, months % 12)
            }
            IntervalText::DayToSecond if self.months == 0 => self.day_to_second(),
            _ => self.to_string(),
        }
    }

    fn day_to_second(&self) -> String {
        let total = i128::from(self.days) * i128::from(HOURS_PER_DAY * MICROS_PER_HOUR) + i128::from(self.microseconds);
        let sign = if total < 0 { "-" } else { "" };
        let micros = total.unsigned_abs();
        let seconds = micros / 1_000_000;
        let clock = format!(
            "{sign}{} {:02}:{:02}:{:02}",
            seconds / 86_400,
            seconds / 3_600 % 24,
            seconds / 60 % 60,
            seconds % 60
        );
        match micros % 1_000_000 {
            0 => clock,
            fraction => format!("{clock}.{}", format!("{fraction:06}").trim_end_matches('0')),
        }
    }
}

impl fmt::Display for SqlInterval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.months == 0 && self.days == 0 && self.microseconds == 0 {
            return f.write_str("PT0S");
        }
        f.write_str("P")?;
        let (years, months) = (self.months / 12, self.months % 12);
        for (amount, unit) in [(years, 'Y'), (months, 'M'), (self.days, 'D')] {
            if amount != 0 {
                write!(f, "{amount}{unit}")?;
            }
        }
        if self.microseconds == 0 {
            return Ok(());
        }
        f.write_str("T")?;
        let hours = self.microseconds / MICROS_PER_HOUR;
        let minutes = self.microseconds % MICROS_PER_HOUR / MICROS_PER_MINUTE;
        let micros = self.microseconds % MICROS_PER_MINUTE;
        for (amount, unit) in [(hours, 'H'), (minutes, 'M')] {
            if amount != 0 {
                write!(f, "{amount}{unit}")?;
            }
        }
        if micros != 0 {
            let sign = if micros < 0 { "-" } else { "" };
            let magnitude = micros.unsigned_abs();
            let fraction = format!("{:06}", magnitude % 1_000_000);
            let fraction = fraction.trim_end_matches('0');
            write!(f, "{sign}{}", magnitude / 1_000_000)?;
            if !fraction.is_empty() {
                write!(f, ".{fraction}")?;
            }
            f.write_str("S")?;
        }
        Ok(())
    }
}

impl FromStr for SqlInterval {
    type Err = IntervalParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let Some(body) = text.strip_prefix('P') else {
            return literal(text);
        };
        if body.is_empty() {
            return Err(IntervalParseError::InvalidSyntax);
        }
        let (date_part, time_part) = match body.split_once('T') {
            Some((_, "")) => return Err(IntervalParseError::InvalidSyntax),
            Some((date, time)) => (date, time),
            None => (body, ""),
        };
        let mut interval = SqlInterval {
            months: 0,
            days: 0,
            microseconds: 0,
        };
        for (amount, unit) in components(date_part)? {
            let whole = whole_number(amount)?;
            match unit {
                'Y' => interval.months = add_i32(interval.months, whole.checked_mul(12))?,
                'M' => interval.months = add_i32(interval.months, Some(whole))?,
                'W' => interval.days = add_i32(interval.days, whole.checked_mul(7))?,
                'D' => interval.days = add_i32(interval.days, Some(whole))?,
                _ => return Err(IntervalParseError::InvalidSyntax),
            }
        }
        for (amount, unit) in components(time_part)? {
            let micros = match unit {
                'H' => i64::from(whole_number(amount)?).checked_mul(MICROS_PER_HOUR),
                'M' => i64::from(whole_number(amount)?).checked_mul(MICROS_PER_MINUTE),
                'S' => Some(seconds_as_micros(amount)?),
                _ => return Err(IntervalParseError::InvalidSyntax),
            };
            interval.microseconds = micros
                .and_then(|micros| interval.microseconds.checked_add(micros))
                .ok_or(IntervalParseError::OutOfRange)?;
        }
        Ok(interval)
    }
}

// `2-03` or `1 02:03:04.5`, each with one sign for the whole of it.
fn literal(text: &str) -> Result<SqlInterval, IntervalParseError> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let part = |text: &str, end: i64| match i64::from(whole_number(text)?) {
        number if text.starts_with('-') || number >= end => Err(IntervalParseError::InvalidSyntax),
        number => Ok(number),
    };
    let signed = |amount: i64| if negative { -amount } else { amount };
    let narrow = |amount: i64| i32::try_from(signed(amount)).map_err(|_| IntervalParseError::OutOfRange);
    if let Some((days, clock)) = unsigned.split_once(' ') {
        let mut parts = clock.trim_start().splitn(3, ':');
        let mut next = || parts.next().ok_or(IntervalParseError::InvalidSyntax);
        let (hours, minutes, seconds) = (part(next()?, HOURS_PER_DAY)?, part(next()?, 60)?, next()?);
        let seconds = match seconds_as_micros(seconds)? {
            micros if seconds.starts_with('-') || micros >= MICROS_PER_MINUTE => {
                return Err(IntervalParseError::InvalidSyntax);
            }
            micros => micros,
        };
        return Ok(SqlInterval {
            days: narrow(part(days, i64::MAX)?)?,
            microseconds: signed(hours * MICROS_PER_HOUR + minutes * MICROS_PER_MINUTE + seconds),
            ..SqlInterval::ZERO
        });
    }
    let (years, months) = unsigned.split_once('-').ok_or(IntervalParseError::InvalidSyntax)?;
    Ok(SqlInterval {
        months: narrow(part(years, i64::MAX)? * 12 + part(months, 12)?)?,
        ..SqlInterval::ZERO
    })
}

fn components(text: &str) -> Result<Vec<(&str, char)>, IntervalParseError> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if ch.is_ascii_alphabetic() {
            if index == start {
                return Err(IntervalParseError::InvalidSyntax);
            }
            parts.push((&text[start..index], ch));
            start = index + ch.len_utf8();
        }
    }
    if start != text.len() {
        return Err(IntervalParseError::InvalidSyntax);
    }
    Ok(parts)
}

fn whole_number(text: &str) -> Result<i32, IntervalParseError> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(IntervalParseError::InvalidSyntax);
    }
    text.parse().map_err(|_| IntervalParseError::OutOfRange)
}

fn seconds_as_micros(text: &str) -> Result<i64, IntervalParseError> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let valid = !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction.len() <= 9
        && fraction.bytes().all(|b| b.is_ascii_digit())
        && !(unsigned.contains('.') && fraction.is_empty());
    if !valid {
        return Err(IntervalParseError::InvalidSyntax);
    }
    let seconds: i64 = whole.parse().map_err(|_| IntervalParseError::OutOfRange)?;
    let fraction_micros: i64 = format!("{:0<6}", &fraction[..fraction.len().min(6)])
        .parse()
        .map_err(|_| IntervalParseError::InvalidSyntax)?;
    let magnitude = seconds
        .checked_mul(MICROS_PER_SECOND)
        .and_then(|micros| micros.checked_add(fraction_micros))
        .ok_or(IntervalParseError::OutOfRange)?;
    Ok(if negative { -magnitude } else { magnitude })
}

fn add_i32(current: i32, amount: Option<i32>) -> Result<i32, IntervalParseError> {
    amount
        .and_then(|amount| current.checked_add(amount))
        .ok_or(IntervalParseError::OutOfRange)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_form_of_an_interval_reads_back_as_the_same_one() {
        let interval = |months, days, microseconds| SqlInterval {
            months,
            days,
            microseconds,
        };
        for (value, form, text) in [
            (interval(0, 1, 7_384_000_000), IntervalText::DayToSecond, "1 02:03:04"),
            (
                interval(0, -1, -7_384_500_000),
                IntervalText::DayToSecond,
                "-1 02:03:04.5",
            ),
            (interval(0, 0, -1), IntervalText::DayToSecond, "-0 00:00:00.000001"),
            (SqlInterval::ZERO, IntervalText::DayToSecond, "0 00:00:00"),
            (interval(27, 0, 0), IntervalText::YearToMonth, "2-03"),
            (interval(-3, 0, 0), IntervalText::YearToMonth, "-0-03"),
            (interval(0, 1, 7_384_000_000), IntervalText::Iso, "P1DT2H3M4S"),
            (interval(1, 1, 0), IntervalText::DayToSecond, "P1M1D"),
        ] {
            assert_eq!(value.text(form), text);
            assert_eq!(text.parse(), Ok(value), "{text}");
        }
        assert_eq!("+1 2:3:4".parse(), Ok(interval(0, 1, 7_384_000_000)));
        for refused in [
            "1 24:00:00",
            "1 02:60:00",
            "1 02:03",
            "1 -2:03:04",
            "1 02:03:60",
            "2-12",
            "2--3",
            "1",
            "1 ",
        ] {
            assert!(refused.parse::<SqlInterval>().is_err(), "{refused}");
        }
    }

    #[test]
    fn sql_interval_iso_negative_parts() {
        let interval: SqlInterval = "P-1Y2M-3DT-4H5M-6.5S".parse().unwrap();
        assert_eq!(
            interval,
            SqlInterval {
                months: -10,
                days: -3,
                microseconds: -4 * MICROS_PER_HOUR + 5 * MICROS_PER_MINUTE - 6_500_000,
            }
        );
        assert_eq!(interval.to_string().parse::<SqlInterval>(), Ok(interval));

        let zero: SqlInterval = "PT0S".parse().unwrap();
        assert_eq!(zero.to_string(), "PT0S");
        assert_eq!("P2W".parse::<SqlInterval>().unwrap().days, 14);
        assert_eq!(
            "P1Y2M3DT4H5M6.25S".parse::<SqlInterval>().unwrap().to_string(),
            "P1Y2M3DT4H5M6.25S"
        );
        for invalid in ["", "P", "PT", "1Y", "PXY", "P1.5Y", "PT1.S"] {
            assert!(invalid.parse::<SqlInterval>().is_err(), "{invalid:?}");
        }
    }
}
