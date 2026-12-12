use std::fmt::Display;
use std::io::Write;
use std::str::FromStr;

use chrono::{DateTime, FixedOffset, Offset, TimeDelta, Utc};
use tablepro_core::Value;
use tablepro_core::column::ColumnType;
use tablepro_core::export::value_text;
use tablepro_core::grid::{DateFormat, date_display};
use tablepro_core::value::{
    BitString, OffsetTimestamp, OtherValue, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset,
    UndecodableReason, UndecodedValue, ValueRef, WideInteger,
};

use super::ValueKind;

// A cell as the window, a copy and an export read it: the kind, `raw` and text the store wrote for each value on
// arrival before it kept the batch instead (#4522), so none of them changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cell<'a> {
    // `None` for null.
    pub kind: Option<ValueKind>,
    pub raw: i64,
    pub bytes: &'a [u8],
    // An int32 crosses as an `Integer`, and the store keeps its width for an edit to write back.
    pub int32: bool,
}

const NULL: Cell<'static> = Cell {
    kind: None,
    raw: 0,
    bytes: &[],
    int32: false,
};

impl<'a> Cell<'a> {
    fn of(kind: ValueKind, raw: i64, bytes: &'a [u8]) -> Self {
        Self {
            kind: Some(kind),
            raw,
            bytes,
            int32: false,
        }
    }

    fn sized(kind: ValueKind, bytes: &'a [u8]) -> Self {
        Self::of(kind, i64::try_from(bytes.len()).unwrap_or(i64::MAX), bytes)
    }
}

// `column` is the type the row arrived under: a later `ColumnsResolved` does not rewrite text already shown. Text and
// bytes are borrowed from the batch; only a value written out uses `scratch`, which a caller keeps between cells.
pub(super) fn view<'a>(value: ValueRef<'a>, column: &ColumnType, scratch: &'a mut Vec<u8>) -> Cell<'a> {
    let value = match value {
        ValueRef::Value(held) => ValueRef::from(held),
        value => value,
    };
    scratch.clear();
    match value {
        ValueRef::Null => NULL,
        ValueRef::Bool(flag) => Cell::of(
            ValueKind::Bool,
            i64::from(flag),
            if flag { b"true".as_slice() } else { b"false".as_slice() },
        ),
        ValueRef::Int32(number) => Cell {
            int32: true,
            ..Cell::of(ValueKind::Integer, i64::from(number), written(scratch, &number))
        },
        ValueRef::Int(number) => Cell::of(ValueKind::Integer, number, written(scratch, &number)),
        ValueRef::UInt(number) => Cell::of(
            ValueKind::UnsignedInteger,
            i64::from_ne_bytes(number.to_ne_bytes()),
            written(scratch, &number),
        ),
        ValueRef::Float32(number) => float(&number, f64::from(number), scratch),
        ValueRef::Float64(number) => float(&number, number, scratch),
        ValueRef::Uuid(uuid) => Cell::of(ValueKind::Uuid, 0, written(scratch, &uuid)),
        ValueRef::Text(text) => Cell::sized(ValueKind::Text, text.as_bytes()),
        ValueRef::Json(text) => Cell::sized(ValueKind::Json, text.as_bytes()),
        ValueRef::Bytes(bytes) => Cell::sized(ValueKind::Bytes, bytes),
        ValueRef::Decimal(text) => Cell::of(
            ValueKind::Decimal,
            0,
            padded(text, column.kind.decimal_scale(), scratch),
        ),
        ValueRef::WideInt(text) => Cell::of(ValueKind::WideInteger, 0, text.as_bytes()),
        // No text reads it back; the type's name lets the grid say what it could not read, as Linux's does.
        ValueRef::Value(Value::Undecodable(undecoded)) => {
            Cell::sized(ValueKind::Undecodable, undecoded.type_name.as_bytes())
        }
        ValueRef::Value(Value::Other(other)) => Cell::of(ValueKind::Other, 0, other.text.as_bytes()),
        ValueRef::Value(held) => formatted(held, column, scratch),
        fixed => formatted(&fixed.to_value(), column, scratch),
    }
}

// A copy, an edit and a key read `view` instead, which keeps the ISO text they parse back.
pub(super) fn shown<'a>(
    value: ValueRef<'a>,
    column: &ColumnType,
    format: DateFormat,
    scratch: &'a mut Vec<u8>,
) -> Cell<'a> {
    // A mixed column holds its values whole; only a temporal one is read again, so every other cell stays `view`'s.
    let typed = match value {
        ValueRef::Value(held) => ValueRef::from(held),
        value => value,
    };
    if format != DateFormat::Iso
        && matches!(
            typed,
            ValueRef::Date(_)
                | ValueRef::Time(_)
                | ValueRef::TimeTz(_)
                | ValueRef::Timestamp(_)
                | ValueRef::TimestampTz(_)
        )
    {
        let temporal = typed.to_value();
        if let Some(text) = date_display::formatted(&temporal, column, format) {
            scratch.clear();
            scratch.extend_from_slice(text.as_bytes());
            return Cell::of(ValueKind::of_value(&temporal), raw_of(&temporal), scratch);
        }
    }
    view(value, column, scratch)
}

fn written<'a>(scratch: &'a mut Vec<u8>, value: &dyn Display) -> &'a [u8] {
    let _ = write!(scratch, "{value}");
    scratch
}

// As `value_to_text` writes a float: the shortest digits at its own width, or a word for one that is not finite.
fn float<'a>(shown: &dyn Display, number: f64, scratch: &'a mut Vec<u8>) -> Cell<'a> {
    let bytes: &'a [u8] = match (number.is_nan(), number.is_infinite()) {
        (true, _) => b"NaN",
        (false, true) if number.is_sign_negative() => b"-Infinity",
        (false, true) => b"Infinity",
        (false, false) => written(scratch, shown),
    };
    Cell::of(ValueKind::Float, float_bits(number), bytes)
}

// As `value_text` pads a decimal out to its column's scale, never cutting a digit the value came with. The batch
// holds the text `Display` writes, so only a finite value has a point to pad after.
fn padded<'a>(text: &'a str, scale: Option<u32>, scratch: &'a mut Vec<u8>) -> &'a [u8] {
    let finite = !matches!(text, "NaN" | "Infinity" | "-Infinity");
    let present = text.split_once('.').map_or(0, |(_, fraction)| fraction.len());
    let missing = scale
        .filter(|_| finite)
        .and_then(|scale| usize::try_from(scale).ok())
        .and_then(|scale| scale.checked_sub(present))
        .filter(|missing| *missing > 0);
    let Some(missing) = missing else {
        return text.as_bytes();
    };
    scratch.extend_from_slice(text.as_bytes());
    if present == 0 {
        scratch.push(b'.');
    }
    scratch.resize(scratch.len() + missing, b'0');
    scratch
}

fn formatted<'a>(value: &Value, column: &ColumnType, scratch: &'a mut Vec<u8>) -> Cell<'a> {
    if let Some(text) = value_text(value, column) {
        scratch.extend_from_slice(text.as_bytes());
    }
    Cell::of(ValueKind::of_value(value), raw_of(value), scratch)
}

// Near enough to order by: what `view` kept in `raw` or as exact text, else the display text.
pub(super) fn cell_value(cell: Cell<'_>) -> Value {
    let Some(kind) = cell.kind else {
        return Value::Null;
    };
    let text = || String::from_utf8_lossy(cell.bytes);
    let raw = cell.raw;
    let parsed = match kind {
        ValueKind::Bool => Some(Value::Bool(raw != 0)),
        ValueKind::Integer if cell.int32 => i32::try_from(raw).ok().map(Value::Int32),
        ValueKind::Integer => Some(Value::Int(raw)),
        ValueKind::UnsignedInteger => Some(Value::UInt(u64::from_ne_bytes(raw.to_ne_bytes()))),
        ValueKind::Float => Some(Value::Float64(f64::from_bits(u64::from_ne_bytes(raw.to_ne_bytes())))),
        ValueKind::WideInteger => WideInteger::from_str(&text()).ok().map(Value::WideInt),
        ValueKind::Decimal => SqlDecimal::from_str(&text()).ok().map(Value::Decimal),
        ValueKind::Text | ValueKind::Json | ValueKind::Xml => Some(Value::Text(text().into_owned())),
        ValueKind::Bytes => Some(Value::Bytes(cell.bytes.to_vec())),
        ValueKind::Uuid => uuid::Uuid::try_parse(&text()).ok().map(Value::Uuid),
        ValueKind::Date => Some(Value::Date(from_raw(raw, |days| {
            DateTime::UNIX_EPOCH
                .date_naive()
                .checked_add_signed(TimeDelta::try_days(days)?)
        }))),
        ValueKind::Timestamp => Some(Value::Timestamp(from_raw(raw, |micros| {
            Some(DateTime::from_timestamp_micros(micros)?.naive_utc())
        }))),
        ValueKind::TimestampWithOffset => Some(Value::TimestampTz(from_raw(raw, |micros| {
            let offset = trailing_offset(&text()).unwrap_or_else(|| Utc.fix());
            Some(OffsetTimestamp::from_datetime(
                DateTime::from_timestamp_micros(micros)?.with_timezone(&offset),
            ))
        }))),
        ValueKind::Time => SqlTime::from_micros(raw).ok().map(Value::Time),
        ValueKind::TimeWithOffset => SqlTime::from_micros(raw).ok().and_then(|time| {
            Some(Value::TimeTz(TimeWithOffset {
                time,
                offset: trailing_offset(&text())?,
            }))
        }),
        ValueKind::Interval => SqlInterval::from_str(&text()).ok().map(Value::Interval),
        ValueKind::Bits => bits_of(cell.bytes).map(Value::Bits),
        ValueKind::Undecodable => Some(Value::Undecodable(Box::new(UndecodedValue {
            type_name: text().into_owned(),
            reason: UndecodableReason::UnsupportedType,
        }))),
        ValueKind::Array | ValueKind::Network | ValueKind::Spatial | ValueKind::Other => None,
    };
    parsed.unwrap_or_else(|| {
        Value::Other(Box::new(OtherValue {
            type_name: String::new(),
            text: text().into_owned(),
        }))
    })
}

// The value a row was read with, for a key or an unchanged edit: what `view` kept exactly, or the text it wrote read back
// as the column it was read as, which `value_text` writes for that. `None` where neither names the stored value.
pub(super) fn stored_value(cell: Cell<'_>, column: &ColumnType) -> Option<Value> {
    let Some(kind) = cell.kind else {
        return Some(Value::Null);
    };
    match kind {
        ValueKind::Bool
        | ValueKind::Integer
        | ValueKind::UnsignedInteger
        | ValueKind::WideInteger
        | ValueKind::Decimal
        | ValueKind::Text
        | ValueKind::Bytes
        | ValueKind::Uuid
        | ValueKind::Date => match cell_value(cell) {
            Value::Other(_) => None,
            value => Some(value),
        },
        ValueKind::Time
        | ValueKind::TimeWithOffset
        | ValueKind::Timestamp
        | ValueKind::TimestampWithOffset
        | ValueKind::Interval
        | ValueKind::Bits => {
            let text = std::str::from_utf8(cell.bytes).ok()?;
            tablepro_core::edit::parse_literal_text(text, column).ok()
        }
        // A float widened to a double binds digits the column may not hold.
        ValueKind::Float
        | ValueKind::Json
        | ValueKind::Xml
        | ValueKind::Array
        | ValueKind::Network
        | ValueKind::Spatial
        | ValueKind::Other
        | ValueKind::Undecodable => None,
    }
}

fn from_raw<T>(raw: i64, finite: impl FnOnce(i64) -> Option<T>) -> Temporal<T> {
    match raw {
        i64::MAX => Temporal::Infinity,
        i64::MIN => Temporal::NegInfinity,
        // A value too far out for chrono still orders past every other.
        raw => finite(raw).map_or(
            if raw < 0 {
                Temporal::NegInfinity
            } else {
                Temporal::Infinity
            },
            Temporal::Finite,
        ),
    }
}

// The `+07:00` or `-03:30:15` that ends the text `value_text` writes, before a timestamp's era.
fn trailing_offset(text: &str) -> Option<FixedOffset> {
    let text = text.strip_suffix(" BC").unwrap_or(text);
    let digits = text.get(text.rfind(['+', '-'])?..)?;
    let negative = digits.starts_with('-');
    let mut parts = digits.get(1..)?.split(':').map(|part| part.parse::<i32>().ok());
    let hours = parts.next()??;
    let minutes = parts.next()??;
    let seconds = parts.next().flatten().unwrap_or(0);
    let total = hours * 3600 + minutes * 60 + seconds;
    FixedOffset::east_opt(if negative { -total } else { total })
}

fn bits_of(text: &[u8]) -> Option<BitString> {
    let bit_len = u32::try_from(text.len()).ok()?;
    let mut bytes = vec![0u8; text.len().div_ceil(8)];
    for (position, bit) in text.iter().enumerate() {
        match bit {
            b'1' => *bytes.get_mut(position / 8)? |= 0x80 >> (position % 8),
            b'0' => {}
            _ => return None,
        }
    }
    BitString::from_bytes(bit_len, bytes).ok()
}

fn raw_of(value: &Value) -> i64 {
    match value {
        Value::Date(date) => temporal(date, |date| {
            date.signed_duration_since(DateTime::UNIX_EPOCH.date_naive()).num_days()
        }),
        Value::Timestamp(stamp) => temporal(stamp, |stamp| stamp.and_utc().timestamp_micros()),
        Value::TimestampTz(stamp) => temporal(stamp, |stamp| stamp.to_datetime().timestamp_micros()),
        Value::Time(time) => whole_micros(time),
        Value::TimeTz(time) => whole_micros(&time.time),
        _ => 0,
    }
}

// Cut to the microsecond as a timestamp's is, so a time with nanoseconds still reads back and orders near its value.
fn whole_micros(time: &SqlTime) -> i64 {
    i64::try_from(time.total_nanos() / 1_000).unwrap_or(0)
}

fn float_bits(number: f64) -> i64 {
    i64::from_ne_bytes(number.to_bits().to_ne_bytes())
}

fn temporal<T>(value: &Temporal<T>, finite: impl FnOnce(&T) -> i64) -> i64 {
    match value {
        Temporal::Finite(value) => finite(value),
        Temporal::Infinity => i64::MAX,
        Temporal::NegInfinity => i64::MIN,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use chrono::{NaiveDate, NaiveDateTime};
    use tablepro_core::ResultBatch;

    use super::*;

    // A cell read out of its batch, so a test can hold several at once.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(in crate::results) struct Read {
        pub kind: Option<ValueKind>,
        pub raw: i64,
        pub bytes: Vec<u8>,
        pub int32: bool,
    }

    impl Read {
        pub(in crate::results) fn cell(&self) -> Cell<'_> {
            Cell {
                kind: self.kind,
                raw: self.raw,
                bytes: &self.bytes,
                int32: self.int32,
            }
        }

        fn text(&self) -> &str {
            std::str::from_utf8(&self.bytes).unwrap()
        }
    }

    pub(in crate::results) fn read(cell: Cell<'_>) -> Read {
        Read {
            kind: cell.kind,
            raw: cell.raw,
            bytes: cell.bytes.to_vec(),
            int32: cell.int32,
        }
    }

    pub(in crate::results) fn batch(values: &[Value]) -> ResultBatch {
        ResultBatch::with_rows(1, values.iter().map(|value| vec![value.clone()]).collect())
    }

    pub(in crate::results) fn reads(batch: &ResultBatch, column: &ColumnType) -> Vec<Read> {
        let mut scratch = Vec::new();
        (0..batch.len())
            .map(|row| read(view(batch.cell(row, 0), column, &mut scratch)))
            .collect()
    }

    fn column() -> ColumnType {
        ColumnType::untyped_text("")
    }

    fn cells(values: &[Value]) -> Vec<Read> {
        reads(&batch(values), &column())
    }

    #[test]
    fn each_value_keeps_its_exact_text_and_raw() {
        let date = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
        let stamp: NaiveDateTime = date.and_hms_micro_opt(3, 4, 5, 600_007).unwrap();
        let cells = cells(&[
            Value::Int(-42),
            Value::UInt(u64::MAX),
            Value::Float64(0.1),
            Value::Decimal("2553875341786898348777948.6813196487".parse::<SqlDecimal>().unwrap()),
            Value::Date(Temporal::Finite(date)),
            Value::Timestamp(Temporal::Finite(stamp)),
            Value::Date(Temporal::Infinity),
            Value::Null,
            Value::Text("héllo".to_owned()),
        ]);

        assert_eq!((cells[0].text(), cells[0].raw), ("-42", -42));
        assert_eq!((cells[1].text(), cells[1].raw), ("18446744073709551615", -1));
        assert_eq!(cells[2].text(), "0.1");
        assert_eq!(f64::from_bits(cells[2].raw as u64), 0.1);
        assert_eq!(cells[3].text(), "2553875341786898348777948.6813196487");
        assert_eq!((cells[4].text(), cells[4].raw), ("2024-01-02", 19_724));
        assert_eq!(cells[5].text(), "2024-01-02 03:04:05.600007");
        assert_eq!(cells[5].raw, stamp.and_utc().timestamp_micros());
        assert_eq!(cells[6].raw, i64::MAX);
        assert_eq!(cells[7].kind, None);
        assert_eq!((cells[8].text(), cells[8].raw), ("héllo", 6));
        assert_eq!(cells[8].kind, Some(ValueKind::Text));
    }

    #[test]
    fn an_unreadable_value_keeps_the_name_of_its_type() {
        let undecoded = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "money".to_owned(),
            reason: UndecodableReason::OutOfRange,
        }));
        let cells = cells(&[undecoded]);

        assert_eq!(cells[0].kind, Some(ValueKind::Undecodable));
        assert_eq!(cells[0].text(), "money");
        assert!(matches!(
            cell_value(cells[0].cell()),
            Value::Undecodable(read) if read.type_name == "money"
        ));
    }

    #[test]
    fn a_time_finer_than_a_microsecond_keeps_its_microseconds_in_raw() {
        let time = SqlTime::new(false, 10, 0, 0, 1).unwrap();
        let negative = SqlTime::new(true, 1, 0, 0, 1_500).unwrap();
        let cells = cells(&[
            Value::Time(time),
            Value::TimeTz(TimeWithOffset {
                time,
                offset: FixedOffset::east_opt(3_600).unwrap(),
            }),
            Value::Time(negative),
        ]);

        assert_eq!((cells[0].text(), cells[0].raw), ("10:00:00.000000001", 36_000_000_000));
        assert_eq!(
            (cells[1].text(), cells[1].raw),
            ("10:00:00.000000001+01:00", 36_000_000_000)
        );
        assert_eq!(cells[2].raw, -3_600_000_001);
        assert_eq!(
            cell_value(cells[0].cell()),
            Value::Time(SqlTime::from_micros(36_000_000_000).unwrap()),
            "read back at the microsecond, not as midnight"
        );
    }

    fn order_groups() -> Vec<Vec<Value>> {
        let at = |text: &str| {
            Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
                DateTime::parse_from_rfc3339(text).unwrap(),
            )))
        };
        let time_at = |micros, offset| {
            Value::TimeTz(TimeWithOffset {
                time: SqlTime::from_micros(micros).unwrap(),
                offset: FixedOffset::east_opt(offset).unwrap(),
            })
        };
        let stamp = |hour| {
            Value::Timestamp(Temporal::Finite(
                NaiveDate::from_ymd_opt(2024, 1, 2)
                    .unwrap()
                    .and_hms_opt(hour, 4, 5)
                    .unwrap(),
            ))
        };
        vec![
            vec![Value::Int(-5), Value::Int(3)],
            vec![Value::Int32(-5), Value::Int(-4), Value::Int32(3)],
            vec![Value::UInt(7), Value::UInt(u64::MAX)],
            vec![Value::Float64(-0.5), Value::Float64(f64::NAN)],
            vec![
                Value::WideInt(WideInteger::from_i128(-(1_i128 << 70))),
                Value::WideInt(WideInteger::from_u128(1_u128 << 100)),
            ],
            vec![
                Value::Decimal("0.10".parse().unwrap()),
                Value::Decimal("2553875341786898348777948.6813196487".parse().unwrap()),
            ],
            vec![
                Value::Date(Temporal::NegInfinity),
                Value::Date(Temporal::Finite(NaiveDate::from_ymd_opt(1999, 12, 31).unwrap())),
                Value::Date(Temporal::Infinity),
            ],
            vec![stamp(3), Value::Timestamp(Temporal::Infinity)],
            vec![
                at("2024-06-15T12:00:00+00:00"),
                at("2024-06-15T19:00:00+07:00"),
                at("2024-06-15T13:00:00+00:00"),
            ],
            vec![time_at(3_600_000_000, 0), time_at(3_600_000_000, -3600)],
            vec![
                Value::Time(SqlTime::from_micros(0).unwrap()),
                Value::Time(SqlTime::new(false, 10, 0, 0, 1).unwrap()),
                Value::Time(SqlTime::from_micros(32_400_000_000).unwrap()),
            ],
            vec![
                Value::Interval(SqlInterval {
                    months: 1,
                    days: 0,
                    microseconds: 0,
                }),
                Value::Interval(SqlInterval {
                    months: 0,
                    days: 40,
                    microseconds: 0,
                }),
            ],
            vec![
                Value::Bits(BitString::from_u64(0b1, 1)),
                Value::Bits(BitString::from_u64(0b01, 2)),
                Value::Bits(BitString::from_u64(0b10, 2)),
            ],
            vec![
                Value::Uuid(uuid::Uuid::from_u128(1)),
                Value::Uuid(uuid::Uuid::from_u128(2)),
            ],
            vec![Value::Bytes(vec![1, 2]), Value::Bytes(vec![1, 3])],
            vec![Value::Text("a".to_owned()), Value::Text("b".to_owned())],
            vec![Value::Bool(false), Value::Bool(true)],
        ]
    }

    #[test]
    fn a_cell_reads_back_as_a_value_that_orders_as_the_one_it_was_made_from() {
        use std::cmp::Ordering;

        use tablepro_core::value::order::compare;

        for values in order_groups() {
            let read: Vec<Value> = cells(&values).iter().map(|cell| cell_value(cell.cell())).collect();
            for (left, right) in (0..values.len()).flat_map(|left| (0..values.len()).map(move |right| (left, right))) {
                let expected: Ordering = compare(&values[left], &values[right]);
                assert_eq!(
                    compare(&read[left], &read[right]),
                    expected,
                    "{:?} against {:?}, read as {:?} and {:?}",
                    values[left],
                    values[right],
                    read[left],
                    read[right]
                );
            }
        }
        assert_eq!(cell_value(cells(&[Value::Null])[0].cell()), Value::Null);
    }

    #[test]
    fn an_int32_crosses_as_an_integer_and_reads_back_as_an_int32() {
        let mut target = batch(&[Value::Int(1)]);
        target
            .append(batch(&[Value::Int32(-7), Value::Int(-7), Value::Int32(i32::MAX)]))
            .unwrap();
        let target = reads(&target, &column());

        let int32 = &target[1];
        assert_eq!(
            (int32.kind, int32.raw, int32.text()),
            (Some(ValueKind::Integer), -7, "-7")
        );
        assert_eq!(cell_value(int32.cell()), Value::Int32(-7));
        assert_eq!(cell_value(target[2].cell()), Value::Int(-7));
        assert_eq!(cell_value(target[3].cell()), Value::Int32(i32::MAX));
        assert_eq!(target[2].kind, Some(ValueKind::Integer));
    }

    #[test]
    fn a_batch_joined_onto_another_reads_the_same() {
        let source = batch(&[
            Value::Null,
            Value::Text("bcd".to_owned()),
            Value::Bytes(vec![0xde, 0xad]),
        ]);
        let mut target = batch(&[Value::Text("first".to_owned())]);

        target.append(source).unwrap();
        let target = reads(&target, &column());

        assert_eq!(target.len(), 4);
        assert_eq!(target[0].text(), "first");
        assert_eq!(target[1].kind, None);
        assert_eq!(target[2].text(), "bcd");
        assert_eq!(target[3].bytes, [0xde, 0xad]);
        assert_eq!(target[3].raw, 2);
    }

    #[test]
    fn a_stored_value_is_exact_or_absent() {
        use tablepro_core::column::{ColumnKind, ReadForm, TemporalZone};

        let stamp_type = ColumnType {
            name: "datetime2".to_owned(),
            kind: ColumnKind::Timestamp {
                fractional_digits: Some(7),
                zone: TemporalZone::Naive,
            },
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        };
        let stamp = Value::Timestamp(Temporal::Finite(
            NaiveDate::from_ymd_opt(2024, 6, 15)
                .and_then(|date| date.and_hms_nano_opt(12, 0, 0, 123_456_700))
                .expect("a timestamp"),
        ));
        let timestamps = reads(&batch(std::slice::from_ref(&stamp)), &stamp_type);
        let held = cells(&[
            Value::Int(-7),
            Value::Text(" 2024-01-01 ".to_owned()),
            Value::Float64(0.1),
            Value::Null,
        ]);

        assert_eq!(stored_value(held[0].cell(), &column()), Some(Value::Int(-7)));
        assert_eq!(
            stored_value(held[1].cell(), &column()),
            Some(Value::Text(" 2024-01-01 ".to_owned()))
        );
        assert_eq!(stored_value(held[2].cell(), &column()), None);
        assert_eq!(stored_value(held[3].cell(), &column()), Some(Value::Null));
        assert_eq!(stored_value(timestamps[0].cell(), &stamp_type), Some(stamp));
    }

    fn shown_reads(values: &[Value], format: DateFormat) -> Vec<Read> {
        let batch = batch(values);
        let mut scratch = Vec::new();
        (0..batch.len())
            .map(|row| read(shown(batch.cell(row, 0), &column(), format, &mut scratch)))
            .collect()
    }

    #[test]
    fn a_shown_date_takes_the_format_and_keeps_its_kind_and_raw() {
        let day = NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
        let values = [
            Value::Date(Temporal::Finite(day)),
            Value::Timestamp(Temporal::Finite(day.and_hms_opt(23, 59, 58).unwrap())),
            Value::Date(Temporal::Infinity),
            Value::Text("2024-12-31".to_owned()),
            Value::Null,
        ];
        let iso = cells(&values);

        let european = shown_reads(&values, DateFormat::EuShort);
        let american = shown_reads(&values, DateFormat::UsLong);

        assert_eq!(european[0].text(), "31/12/2024");
        assert_eq!(european[1].text(), "31/12/2024");
        assert_eq!(american[1].text(), "12/31/2024 11:59:58 PM");
        for (shown, kept) in european.iter().zip(&iso).take(2) {
            assert_eq!((shown.kind, shown.raw), (kept.kind, kept.raw));
        }
        assert_eq!(european[2], iso[2], "infinity keeps the core's word");
        assert_eq!(european[3], iso[3], "text is never read as a date");
        assert_eq!(european[4], iso[4]);
        assert_eq!(shown_reads(&values, DateFormat::Iso), iso);
    }
}
