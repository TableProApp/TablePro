// Spilling a result set to a file so its rows leave the heap (#4556, core ADR 0063). A spilled store writes its held
// cells here one column at a time per row, maps the file read-only, and frees the heap buffers; the next read rebuilds
// the chunks from the map, so a returning tab shows identical rows with no query. A value no typed lane keeps (bits, an
// array, an opaque or undecodable value, a leap second) is written as `false` so the store stays resident instead.

use std::io::{self, Write};
use std::str::FromStr;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta};
use tablepro_core::value::{
    JsonText, OffsetTimestamp, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset, ValueRef, WideInteger,
};
use tablepro_core::{ResultBatch, Value};

const MAGIC: &[u8; 4] = b"TPS1";

const NULL: u8 = 0;
const BOOL: u8 = 1;
const INT32: u8 = 2;
const INT: u8 = 3;
const UINT: u8 = 4;
const F32: u8 = 5;
const F64: u8 = 6;
const UUID: u8 = 7;
const TEXT: u8 = 8;
const JSON: u8 = 9;
const BYTES: u8 = 10;
const DECIMAL: u8 = 11;
const WIDEINT: u8 = 12;
const DATE: u8 = 13;
const DATE_INF: u8 = 14;
const DATE_NEGINF: u8 = 15;
const TIME: u8 = 16;
const TIMETZ: u8 = 17;
const TS: u8 = 18;
const TS_INF: u8 = 19;
const TS_NEGINF: u8 = 20;
const TSTZ: u8 = 21;
const TSTZ_INF: u8 = 22;
const TSTZ_NEGINF: u8 = 23;
const INTERVAL: u8 = 24;

fn epoch() -> NaiveDate {
    DateTime::UNIX_EPOCH.date_naive()
}

pub(super) fn write_header<W: Write>(w: &mut W, width: u32, rows: u64) -> io::Result<()> {
    w.write_all(MAGIC)?;
    w.write_all(&width.to_le_bytes())?;
    w.write_all(&rows.to_le_bytes())
}

fn write_str<W: Write>(w: &mut W, tag: u8, text: &str) -> io::Result<()> {
    write_bytes(w, tag, text.as_bytes())
}

fn write_bytes<W: Write>(w: &mut W, tag: u8, bytes: &[u8]) -> io::Result<()> {
    w.write_all(&[tag])?;
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    w.write_all(&len.to_le_bytes())?;
    w.write_all(&bytes[..len as usize])
}

// `false` when the cell is a value no typed lane keeps, so the caller leaves the set resident; the spillable check
// catches these first, so a `false` here is a belt-and-braces guard.
pub(super) fn write_cell<W: Write>(w: &mut W, cell: ValueRef<'_>) -> io::Result<bool> {
    match cell {
        ValueRef::Null => w.write_all(&[NULL])?,
        ValueRef::Bool(flag) => w.write_all(&[BOOL, u8::from(flag)])?,
        ValueRef::Int32(number) => {
            w.write_all(&[INT32])?;
            w.write_all(&number.to_le_bytes())?;
        }
        ValueRef::Int(number) => {
            w.write_all(&[INT])?;
            w.write_all(&number.to_le_bytes())?;
        }
        ValueRef::UInt(number) => {
            w.write_all(&[UINT])?;
            w.write_all(&number.to_le_bytes())?;
        }
        ValueRef::Float32(number) => {
            w.write_all(&[F32])?;
            w.write_all(&number.to_le_bytes())?;
        }
        ValueRef::Float64(number) => {
            w.write_all(&[F64])?;
            w.write_all(&number.to_le_bytes())?;
        }
        ValueRef::Uuid(uuid) => {
            w.write_all(&[UUID])?;
            w.write_all(uuid.as_bytes())?;
        }
        ValueRef::Text(text) => write_str(w, TEXT, text)?,
        ValueRef::Json(text) => write_str(w, JSON, text)?,
        ValueRef::Bytes(bytes) => write_bytes(w, BYTES, bytes)?,
        ValueRef::Decimal(text) => write_str(w, DECIMAL, text)?,
        ValueRef::WideInt(text) => write_str(w, WIDEINT, text)?,
        ValueRef::Date(date) => match date {
            Temporal::Finite(date) => {
                w.write_all(&[DATE])?;
                w.write_all(&date.signed_duration_since(epoch()).num_days().to_le_bytes())?;
            }
            Temporal::Infinity => w.write_all(&[DATE_INF])?,
            Temporal::NegInfinity => w.write_all(&[DATE_NEGINF])?,
        },
        ValueRef::Time(time) => {
            w.write_all(&[TIME])?;
            w.write_all(&time.total_nanos().to_le_bytes())?;
        }
        ValueRef::TimeTz(time) => {
            w.write_all(&[TIMETZ])?;
            w.write_all(&time.time.total_nanos().to_le_bytes())?;
            w.write_all(&time.offset.local_minus_utc().to_le_bytes())?;
        }
        ValueRef::Timestamp(stamp) => match stamp {
            Temporal::Finite(stamp) => {
                w.write_all(&[TS])?;
                let utc = stamp.and_utc();
                w.write_all(&utc.timestamp().to_le_bytes())?;
                w.write_all(&utc.timestamp_subsec_nanos().to_le_bytes())?;
            }
            Temporal::Infinity => w.write_all(&[TS_INF])?,
            Temporal::NegInfinity => w.write_all(&[TS_NEGINF])?,
        },
        ValueRef::TimestampTz(stamp) => match stamp {
            Temporal::Finite(stamp) => {
                w.write_all(&[TSTZ])?;
                let utc = stamp.utc().and_utc();
                w.write_all(&utc.timestamp().to_le_bytes())?;
                w.write_all(&utc.timestamp_subsec_nanos().to_le_bytes())?;
                w.write_all(&stamp.offset().local_minus_utc().to_le_bytes())?;
            }
            Temporal::Infinity => w.write_all(&[TSTZ_INF])?,
            Temporal::NegInfinity => w.write_all(&[TSTZ_NEGINF])?,
        },
        ValueRef::Interval(interval) => {
            w.write_all(&[INTERVAL])?;
            w.write_all(&interval.months.to_le_bytes())?;
            w.write_all(&interval.days.to_le_bytes())?;
            w.write_all(&interval.microseconds.to_le_bytes())?;
        }
        ValueRef::Value(_) => return Ok(false),
    }
    Ok(true)
}

// The chunks a spilled store rebuilds: batches of up to the live store's chunk bounds, so a rebuilt chunk reads like one
// the driver sent. `None` when the map is not a spill file this version wrote.
pub(super) fn read_batches(map: &[u8], width: usize) -> io::Result<Vec<ResultBatch>> {
    let mut reader = Reader { bytes: map };
    if reader.take(MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(malformed());
    }
    let stored_width = reader.u32().ok_or_else(malformed)? as usize;
    let rows = reader.u64().ok_or_else(malformed)?;
    if stored_width != width {
        return Err(malformed());
    }
    let mut batches = Vec::new();
    let mut batch = ResultBatch::new(width);
    for _ in 0..rows {
        for column in 0..width {
            batch.push_value(column, read_cell(&mut reader).ok_or_else(malformed)?);
        }
        batch.end_row();
        if batch.len() >= ResultBatch::MAX_ROWS || batch.bytes() >= ResultBatch::MAX_BYTES {
            batches.push(std::mem::replace(&mut batch, ResultBatch::new(width)));
        }
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    Ok(batches)
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let head = self.bytes.get(..len)?;
        self.bytes = &self.bytes[len..];
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.array().map(i64::from_le_bytes)
    }

    fn i128(&mut self) -> Option<i128> {
        self.array().map(i128::from_le_bytes)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()? as usize;
        self.take(len)
    }

    fn str(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.bytes()?).ok()
    }
}

fn read_cell(reader: &mut Reader<'_>) -> Option<Value> {
    Some(match reader.u8()? {
        NULL => Value::Null,
        BOOL => Value::Bool(reader.u8()? != 0),
        INT32 => Value::Int32(reader.i32()?),
        INT => Value::Int(reader.i64()?),
        UINT => Value::UInt(reader.u64()?),
        F32 => Value::Float32(f32::from_le_bytes(reader.array()?)),
        F64 => Value::Float64(f64::from_le_bytes(reader.array()?)),
        UUID => Value::Uuid(uuid::Uuid::from_bytes(reader.array()?)),
        TEXT => Value::Text(reader.str()?.to_owned()),
        JSON => Value::Json(JsonText::parse(reader.str()?.to_owned()).ok()?),
        BYTES => Value::Bytes(reader.bytes()?.to_vec()),
        DECIMAL => Value::Decimal(SqlDecimal::from_str(reader.str()?).ok()?),
        WIDEINT => Value::WideInt(WideInteger::from_str(reader.str()?).ok()?),
        DATE => Value::Date(Temporal::Finite(
            epoch().checked_add_signed(TimeDelta::try_days(reader.i64()?)?)?,
        )),
        DATE_INF => Value::Date(Temporal::Infinity),
        DATE_NEGINF => Value::Date(Temporal::NegInfinity),
        TIME => Value::Time(time_from_nanos(reader.i128()?)?),
        TIMETZ => Value::TimeTz(TimeWithOffset {
            time: time_from_nanos(reader.i128()?)?,
            offset: FixedOffset::east_opt(reader.i32()?)?,
        }),
        TS => Value::Timestamp(Temporal::Finite(naive_from_parts(reader.i64()?, reader.u32()?)?)),
        TS_INF => Value::Timestamp(Temporal::Infinity),
        TS_NEGINF => Value::Timestamp(Temporal::NegInfinity),
        TSTZ => {
            let naive = naive_from_parts(reader.i64()?, reader.u32()?)?;
            let offset = FixedOffset::east_opt(reader.i32()?)?;
            Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
                DateTime::from_naive_utc_and_offset(naive, offset),
            )))
        }
        TSTZ_INF => Value::TimestampTz(Temporal::Infinity),
        TSTZ_NEGINF => Value::TimestampTz(Temporal::NegInfinity),
        INTERVAL => Value::Interval(SqlInterval {
            months: reader.i32()?,
            days: reader.i32()?,
            microseconds: reader.i64()?,
        }),
        _ => return None,
    })
}

fn time_from_nanos(total: i128) -> Option<SqlTime> {
    let magnitude = total.unsigned_abs();
    let nanos = u32::try_from(magnitude % 1_000_000_000).ok()?;
    let seconds_total = magnitude / 1_000_000_000;
    let seconds = u8::try_from(seconds_total % 60).ok()?;
    let minutes = u8::try_from(seconds_total / 60 % 60).ok()?;
    let hours = u32::try_from(seconds_total / 3_600).ok()?;
    SqlTime::new(total < 0, hours, minutes, seconds, nanos).ok()
}

fn naive_from_parts(seconds: i64, nanos: u32) -> Option<chrono::NaiveDateTime> {
    DateTime::from_timestamp(seconds, nanos).map(|stamp| stamp.naive_utc())
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "result spill file is malformed")
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, NaiveDate};
    use tablepro_core::value::{SqlDecimal, SqlTime, Temporal};

    use super::*;

    // Reads each value back the way the store holds it, then spills and reloads: a spilled cell must equal what the
    // store would have read without spilling.
    fn held_and_reloaded(values: &[Value]) -> (Vec<Value>, Vec<Value>) {
        let mut source = ResultBatch::new(1);
        for value in values {
            source.push_value(0, value.clone());
            source.end_row();
        }
        let held: Vec<Value> = (0..source.len()).map(|row| source.value(row, 0)).collect();

        let mut bytes = Vec::new();
        write_header(&mut bytes, 1, source.len() as u64).unwrap();
        for row in 0..source.len() {
            assert!(
                write_cell(&mut bytes, source.cell(row, 0)).unwrap(),
                "row {row} should spill"
            );
        }
        let reloaded = read_batches(&bytes, 1)
            .unwrap()
            .iter()
            .flat_map(|batch| (0..batch.len()).map(|row| batch.value(row, 0)))
            .collect();
        (held, reloaded)
    }

    #[test]
    fn every_typed_value_reads_back_equal() {
        let values = vec![
            Value::Null,
            Value::Bool(true),
            Value::Bool(false),
            Value::Int32(-7),
            Value::Int(i64::MIN),
            Value::UInt(u64::MAX),
            Value::Float32(1.5),
            Value::Float64(-2.25),
            Value::Uuid(uuid::Uuid::from_u128(0x1234_5678_9abc_def0_1122_3344_5566_7788)),
            Value::Text("héllo\nworld".to_owned()),
            Value::Bytes(vec![0, 1, 2, 0xff]),
            Value::Decimal("1.250".parse().unwrap()),
            Value::Decimal(SqlDecimal::from_scaled_i128(-1234, 2)),
            Value::WideInt("123456789012345678901234567890".parse().unwrap()),
            Value::Json(JsonText::parse(r#"{"a":[1,2,3]}"#.to_owned()).unwrap()),
            Value::Date(Temporal::Finite(NaiveDate::from_ymd_opt(1900, 1, 31).unwrap())),
            Value::Date(Temporal::Infinity),
            Value::Date(Temporal::NegInfinity),
            Value::Time(SqlTime::new(false, 23, 59, 59, 999_999_999).unwrap()),
            Value::Time(SqlTime::new(true, 100, 0, 0, 1).unwrap()),
            Value::Timestamp(Temporal::Finite(
                DateTime::from_timestamp(1_700_000_000, 123_456).unwrap().naive_utc(),
            )),
            Value::Timestamp(Temporal::Infinity),
            Value::Interval(SqlInterval {
                months: -13,
                days: 400,
                microseconds: -1_234_567,
            }),
        ];

        let (held, reloaded) = held_and_reloaded(&values);
        assert_eq!(reloaded, held, "a spill reads back what the store held");
        assert_eq!(held, values, "the store holds each value unchanged");
    }

    #[test]
    fn a_time_zone_offset_survives_the_round_trip() {
        let original = DateTime::parse_from_rfc3339("2024-06-15T13:45:30.5+07:00").unwrap();
        let value = Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(original)));

        let (held, reloaded) = held_and_reloaded(std::slice::from_ref(&value));
        assert_eq!(reloaded, held);
        assert_eq!(held, vec![value]);
    }

    #[test]
    fn an_opaque_value_is_refused() {
        let mut batch = ResultBatch::new(1);
        batch.push_value(0, Value::Array(vec![Value::Int(1)]));
        batch.end_row();

        assert!(!write_cell(&mut Vec::new(), batch.cell(0, 0)).unwrap());
    }

    #[test]
    fn a_short_or_wrong_map_is_malformed() {
        assert!(read_batches(b"nope", 1).is_err());
        let mut bytes = Vec::new();
        write_header(&mut bytes, 2, 0).unwrap();
        assert!(
            read_batches(&bytes, 1).is_err(),
            "a width that does not match is refused"
        );
    }
}
