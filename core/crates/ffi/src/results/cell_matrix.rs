// Every value, under column kinds that change its text, reads back as the store wrote it on arrival before #4522
// (`ColumnCells::push`, restated in `legacy`): the same kind, `raw` and text in a cell, a window and `full_text`.

use std::sync::Arc;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use tablepro_core::Value;
use tablepro_core::column::{
    ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TemporalZone, TimeRange,
};
use tablepro_core::export::value_text;
use tablepro_core::value::{
    BitString, JsonText, OffsetTimestamp, OtherValue, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset,
    UndecodableReason, UndecodedValue, WideInteger,
};

use super::cell_view::tests::{Read, batch, reads};
use super::{Cursor, ResultStore, ValueKind, cell_text};
use crate::window_abi::TpWindow;

// The store's cell before #4522, with hunt F1's `raw` for a time finer than a microsecond: its microseconds, not 0.
fn legacy(value: &Value, column: &ColumnType) -> Read {
    let sized = |bytes: &[u8]| (bytes.len() as i64, bytes.to_vec());
    let (raw, bytes) = match value {
        Value::Null => {
            return Read {
                kind: None,
                raw: 0,
                bytes: Vec::new(),
                int32: false,
            };
        }
        Value::Int32(number) => {
            return Read {
                kind: Some(ValueKind::Integer),
                raw: i64::from(*number),
                bytes: number.to_string().into_bytes(),
                int32: true,
            };
        }
        Value::Bool(flag) => (i64::from(*flag), flag.to_string().into_bytes()),
        Value::Int(number) => (*number, number.to_string().into_bytes()),
        Value::UInt(number) => (*number as i64, number.to_string().into_bytes()),
        Value::Text(text) => sized(text.as_bytes()),
        Value::Json(json) => sized(json.as_str().as_bytes()),
        Value::Bytes(bytes) => sized(bytes),
        Value::Undecodable(undecoded) => sized(undecoded.type_name.as_bytes()),
        other => (
            legacy_raw(other),
            value_text(other, column).unwrap_or_default().into_bytes(),
        ),
    };
    Read {
        kind: Some(ValueKind::of_value(value)),
        raw,
        bytes,
        int32: false,
    }
}

fn legacy_raw(value: &Value) -> i64 {
    fn temporal<T>(value: &Temporal<T>, finite: impl FnOnce(&T) -> i64) -> i64 {
        match value {
            Temporal::Finite(value) => finite(value),
            Temporal::Infinity => i64::MAX,
            Temporal::NegInfinity => i64::MIN,
        }
    }
    let micros = |time: &SqlTime| (time.total_nanos() / 1_000) as i64;
    match value {
        Value::Float32(number) => f64::from(*number).to_bits() as i64,
        Value::Float64(number) => number.to_bits() as i64,
        Value::Date(date) => temporal(date, |date| {
            date.signed_duration_since(DateTime::UNIX_EPOCH.date_naive()).num_days()
        }),
        Value::Timestamp(stamp) => temporal(stamp, |stamp| stamp.and_utc().timestamp_micros()),
        Value::TimestampTz(stamp) => temporal(stamp, |stamp| stamp.to_datetime().timestamp_micros()),
        Value::Time(time) => micros(time),
        Value::TimeTz(time) => micros(&time.time),
        _ => 0,
    }
}

fn typed(kind: ColumnKind) -> ColumnType {
    ColumnType {
        name: "t".to_owned(),
        kind,
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

fn day(year: i32, month: u32, date: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, date).unwrap()
}

fn stamp(nanos: u32) -> NaiveDateTime {
    day(2024, 6, 15).and_hms_nano_opt(12, 34, 56, nanos).unwrap()
}

fn decimal(text: &str) -> Value {
    Value::Decimal(text.parse::<SqlDecimal>().unwrap())
}

fn temporal_values() -> Vec<Value> {
    let at = |offset, nanos| {
        Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
            DateTime::from_naive_utc_and_offset(stamp(nanos), FixedOffset::east_opt(offset).unwrap()),
        )))
    };
    let time = |negative, hours, nanos| SqlTime::new(negative, hours, 34, 56, nanos).unwrap();
    let leap = day(2024, 6, 30).and_hms_nano_opt(23, 59, 59, 1_500_000_000).unwrap();
    vec![
        Value::Date(Temporal::Finite(day(2024, 1, 2))),
        Value::Date(Temporal::Finite(day(-43, 3, 15))),
        Value::Date(Temporal::Infinity),
        Value::Date(Temporal::NegInfinity),
        Value::Time(time(false, 10, 1)),
        Value::Time(time(false, 12, 123_456_000)),
        Value::Time(time(true, 838, 0)),
        Value::TimeTz(TimeWithOffset {
            time: time(false, 1, 500),
            offset: FixedOffset::east_opt(19_800).unwrap(),
        }),
        Value::Timestamp(Temporal::Finite(stamp(123_456_789))),
        Value::Timestamp(Temporal::Finite(stamp(0))),
        Value::Timestamp(Temporal::Finite(leap)),
        Value::Timestamp(Temporal::Finite(day(-43, 3, 15).and_hms_opt(1, 2, 3).unwrap())),
        Value::Timestamp(Temporal::Infinity),
        at(25_200, 123_456_789),
        at(1_172, 0),
        at(-12_600, 100),
        Value::TimestampTz(Temporal::NegInfinity),
        Value::Interval(SqlInterval {
            months: 14,
            days: -3,
            microseconds: 3_723_000_001,
        }),
        Value::Interval(SqlInterval {
            months: 0,
            days: 0,
            microseconds: 0,
        }),
    ]
}

// Every variant, ClickHouse's Int, UInt and WideInt in one column, and a real beside doubles, as MSSQL sends them.
fn values() -> Vec<Value> {
    let mut values = vec![
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::Int32(-7),
        Value::Int32(i32::MAX),
        Value::Int(-42),
        Value::Int(i64::MIN),
        Value::UInt(7),
        Value::UInt(u64::MAX),
        Value::WideInt(WideInteger::from_i128(-(1_i128 << 70))),
        Value::WideInt(WideInteger::from_u128(u128::MAX)),
        Value::Float32(0.1),
        Value::Float32(f32::NAN),
        Value::Float32(-0.0),
        Value::Float32(f32::NEG_INFINITY),
        Value::Float64(1e300),
        Value::Float64(1e-7),
        Value::Float64(-0.0),
        Value::Float64(f64::INFINITY),
        Value::Float64(f64::NAN),
        decimal("1.5"),
        decimal("-0.10"),
        decimal("12"),
        decimal("2553875341786898348777948.6813196487"),
        Value::Decimal(SqlDecimal::nan()),
        Value::Decimal(SqlDecimal::infinity(true)),
        Value::Text("héllo\nworld\t👋".to_owned()),
        Value::Text(String::new()),
        Value::Bytes(vec![0xca, 0xfe]),
        Value::Bytes(Vec::new()),
        Value::Uuid(uuid::Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0)),
        Value::Json(JsonText::parse("{ \"a\": [1, 2.50] }".to_owned()).unwrap()),
        Value::Bits(BitString::from_u64(0b101, 10)),
        Value::Array(vec![
            decimal("1.5"),
            Value::Null,
            Value::Int(3),
            Value::Array(vec![Value::Text("x".to_owned())]),
        ]),
        Value::Other(Box::new(OtherValue {
            type_name: "inet".to_owned(),
            text: "10.0.0.1/8".to_owned(),
        })),
        Value::Undecodable(Box::new(UndecodedValue {
            type_name: "money".to_owned(),
            reason: UndecodableReason::OutOfRange,
        })),
    ];
    values.extend(temporal_values());
    values
}

fn columns() -> Vec<ColumnType> {
    let time = |fractional_digits, with_offset| {
        typed(ColumnKind::Time {
            fractional_digits,
            with_offset,
            range: TimeRange::LongDuration,
        })
    };
    let stamp = |fractional_digits, zone| {
        typed(ColumnKind::Timestamp {
            fractional_digits,
            zone,
        })
    };
    vec![
        ColumnType::untyped_text(""),
        typed(ColumnKind::Decimal {
            precision: Some(38),
            scale: Some(10),
        }),
        typed(ColumnKind::Money { scale: Some(4) }),
        stamp(Some(0), TemporalZone::Naive),
        stamp(Some(3), TemporalZone::Naive),
        stamp(None, TemporalZone::Naive),
        stamp(Some(9), TemporalZone::Offset),
        time(Some(0), false),
        time(Some(3), true),
        time(None, false),
        typed(ColumnKind::Float(FloatWidth::F64)),
        typed(ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: false,
        })),
        typed(ColumnKind::BitString {
            length: Some(10),
            varying: false,
        }),
        typed(ColumnKind::Array {
            element: Box::new(ColumnKind::Decimal {
                precision: Some(10),
                scale: Some(2),
            }),
        }),
        typed(ColumnKind::Json { binary: true }),
    ]
}

#[test]
fn every_value_reads_as_the_store_wrote_it_under_every_column() {
    let values = values();
    for column in columns() {
        let mixed = reads(&batch(&values), &column);
        for (value, read) in values.iter().zip(&mixed) {
            let expected = legacy(value, &column);
            assert_eq!(*read, expected, "{value:?} among others under {:?}", column.kind);
            let alone = reads(&batch(std::slice::from_ref(value)), &column);
            assert_eq!(alone, [expected], "{value:?} alone under {:?}", column.kind);
        }
    }
}

// One column's window as each cell's kind, `raw`, text (`None` for null) and whether it was cut.
fn window(window: &TpWindow) -> Vec<(u8, i64, Option<String>, bool)> {
    let cells = window.row_count as usize * window.column_count as usize;
    // SAFETY: the window's arrays hold `cells` entries until the next fetch.
    unsafe {
        let offsets = std::slice::from_raw_parts(window.offsets, cells + 1);
        let text = std::slice::from_raw_parts(window.text, offsets[cells] as usize);
        let nulls = std::slice::from_raw_parts(window.nulls, cells.div_ceil(8));
        let truncated = std::slice::from_raw_parts(window.truncated, cells.div_ceil(8));
        let raw = std::slice::from_raw_parts(window.raw, cells);
        let kinds = std::slice::from_raw_parts(window.cell_kinds, cells);
        let bit = |bits: &[u8], cell: usize| bits[cell / 8] & (1 << (cell % 8)) != 0;
        (0..cells)
            .map(|cell| {
                let shown = &text[offsets[cell] as usize..offsets[cell + 1] as usize];
                let shown = (!bit(nulls, cell)).then(|| String::from_utf8(shown.to_vec()).unwrap());
                (kinds[cell], raw[cell], shown, bit(truncated, cell))
            })
            .collect()
    }
}

#[test]
fn a_window_and_the_text_calls_read_every_value_as_before() {
    let values = values();
    for column in columns() {
        let store = Arc::new(ResultStore::new(vec![ResultColumn::new("v", column.clone())].into()));
        store.append(batch(&values));
        let mut cursor = Cursor::new(store.clone(), None);
        let shown = window(cursor.fetch(0, values.len() as u32, 0, 1, 40).unwrap());
        let null_kind = ValueKind::of_column(&column.kind) as u8;
        for (row, value) in values.iter().enumerate() {
            let before = legacy(value, &column);
            let at = row as u64;
            let mut text = Vec::new();
            let cut = before
                .kind
                .is_some_and(|kind| cell_text::display(kind, &before.bytes, 40, &mut text));
            let expected = match before.kind {
                Some(kind) => (kind as u8, before.raw, Some(String::from_utf8(text).unwrap()), cut),
                None => (null_kind, 0, None, false),
            };
            assert_eq!(shown[row], expected, "{value:?} under {:?}", column.kind);
            let full = before.kind.map(|kind| cell_text::full(kind, &before.bytes));
            assert_eq!(store.full_text(at, 0), Some(full), "{value:?} under {:?}", column.kind);
            assert_eq!(store.cell_kind(at, 0), Some(before.kind));
            assert_eq!(store.cell_len(at, 0), Some(before.bytes.len()));
        }
    }
}

#[test]
fn rows_keep_the_text_of_the_columns_they_arrived_under() {
    let at = |fractional_digits| {
        typed(ColumnKind::Timestamp {
            fractional_digits,
            zone: TemporalZone::Naive,
        })
    };
    let numeric = typed(ColumnKind::Decimal {
        precision: Some(38),
        scale: Some(2),
    });
    let read = |at: ColumnType, numeric: ColumnType| -> Arc<[ResultColumn]> {
        vec![ResultColumn::new("at", at), ResultColumn::new("n", numeric)].into()
    };
    let row = vec![Value::Timestamp(Temporal::Finite(stamp(123_456_789))), decimal("1.5")];
    let store = ResultStore::new(read(at(Some(3)), ColumnType::untyped_text("")));
    store.append_rows(vec![row.clone()]);

    store.resolve_columns(read(at(Some(0)), numeric));
    store.append_rows(vec![row]);

    assert_eq!(store.full_text(0, 0), Some(Some("2024-06-15 12:34:56.123".to_owned())));
    assert_eq!(store.full_text(1, 0), Some(Some("2024-06-15 12:34:56".to_owned())));
    assert_eq!(store.full_text(0, 1), Some(Some("1.5".to_owned())));
    assert_eq!(store.full_text(1, 1), Some(Some("1.50".to_owned())));
    assert_eq!(store.read().kinds, [ValueKind::Timestamp, ValueKind::Decimal]);
}
