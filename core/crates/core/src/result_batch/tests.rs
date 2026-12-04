use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeDelta};

use super::*;
use crate::value::{
    BitString, JsonText, OffsetTimestamp, OtherValue, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset,
    UndecodableReason, UndecodedValue, WideInteger,
};

fn stamp(text: &str, nanos: u32) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
        .expect("a timestamp")
        .checked_add_signed(TimeDelta::nanoseconds(i64::from(nanos)))
        .expect("in range")
}

fn every_kind() -> Vec<Value> {
    let offset = FixedOffset::east_opt(7 * 3600 + 30 * 60).expect("an offset");
    vec![
        Value::Null,
        Value::Bool(true),
        Value::Int32(-7),
        Value::Int(i64::MIN),
        Value::UInt(u64::MAX),
        Value::WideInt(WideInteger::from_i128(-(1_i128 << 100))),
        Value::Float32(0.1),
        Value::Float64(f64::MIN_POSITIVE),
        Value::Decimal("-12.3400".parse().expect("a decimal")),
        Value::Decimal(SqlDecimal::nan()),
        Value::Text("héllo".to_owned()),
        Value::Bytes(vec![0, 0xff]),
        Value::Uuid(uuid::Uuid::from_u128(42)),
        Value::Json(JsonText::parse("{\"b\":1,\"a\":2}".to_owned()).expect("json")),
        Value::Date(Temporal::Finite(NaiveDate::from_ymd_opt(-44, 3, 15).expect("a date"))),
        Value::Date(Temporal::Infinity),
        Value::Time(SqlTime::new(true, 838, 59, 59, 123_456_789).expect("a time")),
        Value::TimeTz(TimeWithOffset {
            time: SqlTime::from_micros(3_600_000_001).expect("a time"),
            offset,
        }),
        Value::Timestamp(Temporal::Finite(stamp("2024-06-15 12:00:00", 123_456_789))),
        Value::Timestamp(Temporal::NegInfinity),
        Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(
            DateTime::from_naive_utc_and_offset(stamp("1999-12-31 23:59:59", 1), offset),
        ))),
        Value::Interval(SqlInterval {
            months: -1,
            days: 40,
            microseconds: 5,
        }),
        Value::Bits(BitString::from_u64(0b1011, 12)),
        Value::Array(vec![Value::Int(1), Value::Null]),
        Value::Other(Box::new(OtherValue {
            type_name: "inet".to_owned(),
            text: "10.0.0.1".to_owned(),
        })),
        Value::Undecodable(Box::new(UndecodedValue {
            type_name: "geometry".to_owned(),
            reason: UndecodableReason::UnsupportedType,
        })),
    ]
}

#[test]
fn every_value_reads_back_as_the_value_pushed() {
    let values = every_kind();
    let mut batch = ResultBatch::new(values.len());
    batch.push_row(values.clone());
    batch.push_row(values.clone());

    assert_eq!(batch.row(1), values);
    assert_eq!(batch.clone().into_rows(), vec![values.clone(), values.clone()]);
    for value in &values {
        let mut single = ResultBatch::new(1);
        single.push_row(vec![value.clone()]);
        assert_eq!(single.value(0, 0), *value, "{value:?} on its own");
    }
}

#[test]
fn a_leap_second_is_kept_whole() {
    let leap = NaiveDate::from_ymd_opt(2016, 12, 31)
        .and_then(|date| date.and_hms_nano_opt(23, 59, 59, 1_500_000_000))
        .expect("a leap second");
    let values = vec![
        Value::Timestamp(Temporal::Finite(stamp("2016-12-31 23:59:58", 0))),
        Value::Timestamp(Temporal::Finite(leap)),
    ];
    let batch = ResultBatch::from_rows(values.iter().map(|value| vec![value.clone()]).collect());

    assert_eq!(
        batch.into_rows(),
        values.into_iter().map(|value| vec![value]).collect::<Vec<_>>()
    );
}

#[test]
fn one_kind_per_column_costs_its_slot_and_a_mixed_column_a_kind_and_place() {
    let mut batch = ResultBatch::new(4);
    for row in 0..10_i64 {
        batch.push(0, ValueRef::Int(row));
        batch.push(1, ValueRef::Text("abc"));
        batch.push(
            2,
            ValueRef::Timestamp(Temporal::Finite(stamp("2024-01-01 00:00:00", 0))),
        );
        match row % 2 {
            0 => batch.push(3, ValueRef::Int(row)),
            _ => batch.push(3, ValueRef::Text("x")),
        }
        batch.end_row();
    }

    assert_eq!(batch.row_bytes(0), 8 + (4 + 3) + 8 + (5 + 8));
    assert_eq!(batch.cell(7, 0), ValueRef::Int(7));
    assert_eq!(
        batch.row_bytes(1),
        8 + (4 + 3) + 8 + (5 + (4 + 1)),
        "the mixed column holds text in an odd row"
    );
    let sum: u64 = (0..batch.len()).map(|row| batch.row_bytes(row)).sum();
    assert_eq!(batch.bytes(), sum);
    assert_eq!(batch.cell(3, 3), ValueRef::Text("x"));
    assert_eq!(batch.cell(4, 3), ValueRef::Int(4));
}

#[test]
fn a_missing_cell_reads_as_null_and_a_second_cell_in_a_row_is_dropped() {
    let mut batch = ResultBatch::new(2);
    batch.push(0, ValueRef::Int(1));
    batch.end_row();
    batch.push(0, ValueRef::Int(2));
    batch.push(0, ValueRef::Int(3));
    batch.push(1, ValueRef::Text("b"));
    batch.end_row();
    batch.push(5, ValueRef::Int(9));
    batch.end_row();

    assert_eq!(
        batch.into_rows(),
        [
            vec![Value::Int(1), Value::Null],
            vec![Value::Int(2), Value::Text("b".to_owned())],
            vec![Value::Null, Value::Null],
        ]
    );
}

#[test]
fn a_column_of_nulls_then_values_keeps_its_nulls() {
    let mut batch = ResultBatch::new(1);
    for value in [Value::Null, Value::Null, Value::Text("a".to_owned()), Value::Null] {
        batch.push_row(vec![value]);
    }

    let read: Vec<Value> = batch.rows().map(|mut row| row.remove(0)).collect();
    assert_eq!(
        read,
        [Value::Null, Value::Null, Value::Text("a".to_owned()), Value::Null]
    );
}

fn column(values: &[Value]) -> ResultBatch {
    ResultBatch::from_rows(values.iter().map(|value| vec![value.clone()]).collect())
}

#[test]
fn batches_join_whatever_lanes_their_columns_hold() {
    let text = |text: &str| Value::Text(text.to_owned());
    let parts: Vec<Vec<Value>> = vec![
        vec![Value::Null, Value::Null],
        vec![Value::Int(1), Value::Null, Value::Int(2)],
        vec![text("a"), Value::Null],
        vec![Value::Int(3)],
        vec![Value::Null],
        vec![Value::Array(vec![Value::Bool(true)]), text("b")],
    ];
    let mut joined = column(&parts[0]);
    for part in &parts[1..] {
        assert!(joined.append(column(part)).is_ok());
    }

    let expected: Vec<Value> = parts.concat();
    let read: Vec<Value> = joined.rows().map(|mut row| row.remove(0)).collect();
    assert_eq!(read, expected);
    let sum: u64 = (0..joined.len()).map(|row| joined.row_bytes(row)).sum();
    assert_eq!(joined.bytes(), sum);
}

#[test]
fn a_join_across_bitmap_words_keeps_every_null_in_place() {
    let first: Vec<Value> = (0..70)
        .map(|row| if row % 3 == 0 { Value::Null } else { Value::Int(row) })
        .collect();
    let second: Vec<Value> = (0..70)
        .map(|row| if row % 4 == 0 { Value::Null } else { Value::Int(-row) })
        .collect();
    let mut joined = column(&first);
    assert!(joined.append(column(&second)).is_ok());

    let read: Vec<Value> = joined.rows().map(|mut row| row.remove(0)).collect();
    assert_eq!(read, [first, second].concat());
}

#[test]
fn a_batch_of_another_width_is_handed_back() {
    let mut batch = column(&[Value::Int(1)]);

    let other = ResultBatch::from_rows(vec![vec![Value::Int(1), Value::Int(2)]]);
    assert_eq!(batch.append(other.clone()), Err(other));
    assert_eq!(batch.len(), 1);
}

#[test]
fn a_truncated_batch_keeps_its_first_rows_in_every_lane() {
    let values = [
        Value::Int(1),
        Value::Text("two".to_owned()),
        Value::Null,
        Value::Int(4),
        Value::Text("five".to_owned()),
    ];
    let mut batch = column(&values);

    batch.truncate(4);
    batch.push_row(vec![Value::Text("again".to_owned())]);

    let read: Vec<Value> = batch.rows().map(|mut row| row.remove(0)).collect();
    assert_eq!(read, [&values[..4], &[Value::Text("again".to_owned())]].concat());
    let sum: u64 = (0..batch.len()).map(|row| batch.row_bytes(row)).sum();
    assert_eq!(batch.bytes(), sum);
}

#[test]
fn the_first_batch_fills_at_256_rows_and_each_next_at_twice_that() {
    let mut batch = ResultBatch::new(1);
    let mut sizes = Vec::new();
    for row in 0..(256 + 512 + 1) {
        if batch.push_row(vec![Value::Int(row)]) {
            sizes.push(batch.take().len());
        }
    }
    sizes.push(batch.take().len());

    assert_eq!(sizes, [256, 512, 1]);
}

#[test]
fn a_batch_of_wide_rows_is_full_at_4_mib() {
    let mut batch = ResultBatch::new(1);
    let wide = || vec![Value::Text("x".repeat(1024 * 1024))];

    assert!(!batch.push_row(wide()));
    assert!(!batch.push_row(wide()));
    assert!(!batch.push_row(wide()));
    assert!(batch.push_row(wide()));
    assert_eq!(batch.len(), 4);

    batch.take();
    assert!(
        !batch.push_row(vec![Value::Null]),
        "taking the rows starts the count again"
    );
}

#[test]
fn a_float_keeps_its_width_and_its_bits() {
    let batch = column(&[Value::Float32(0.1), Value::Float64(f64::NAN), Value::Float32(-0.0)]);

    assert_eq!(batch.cell(0, 0), ValueRef::Float32(0.1));
    assert!(matches!(batch.cell(1, 0), ValueRef::Float64(nan) if nan.is_nan()));
    assert!(matches!(batch.cell(2, 0), ValueRef::Float32(zero) if zero.is_sign_negative()));
}

#[test]
fn a_stamp_below_a_microsecond_keeps_its_nanos_in_the_first_row_and_across_a_join() {
    let first = Value::Timestamp(Temporal::Finite(stamp("2024-06-15 12:00:00", 123_456_789)));
    let whole = Value::Timestamp(Temporal::Finite(stamp("2024-06-15 12:00:01", 0)));
    let lone = column(std::slice::from_ref(&first));
    assert_eq!(lone.value(0, 0), first);

    let mut joined = column(&[Value::Text("a".to_owned()), Value::Int(1)]);
    assert!(joined.append(column(&[whole.clone(), first.clone()])).is_ok());
    let mut plain = column(std::slice::from_ref(&whole));
    assert!(plain.append(column(std::slice::from_ref(&first))).is_ok());

    let read = |batch: &ResultBatch| -> Vec<Value> { batch.rows().map(|mut row| row.remove(0)).collect() };
    assert_eq!(read(&joined)[2..], [whole.clone(), first.clone()]);
    assert_eq!(read(&plain), [whole, first]);
}

#[test]
fn text_that_does_not_read_as_its_kind_is_kept_as_text_and_a_wrapped_value_takes_its_lane() {
    let mut batch = ResultBatch::new(3);
    batch.push(0, ValueRef::Json("{not json"));
    batch.push(1, ValueRef::Decimal("1.2.3"));
    batch.push(2, ValueRef::Value(&Value::Int(7)));
    batch.end_row();
    batch.push(2, ValueRef::Int(8));
    batch.end_row();

    assert_eq!(batch.value(0, 0), Value::Text("{not json".to_owned()));
    assert_eq!(batch.value(0, 1), Value::Text("1.2.3".to_owned()));
    assert_eq!(
        batch.row_bytes(1),
        4 + 4 + 8,
        "two null text slots and the int lane's slot"
    );
}
