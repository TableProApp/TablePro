use std::str::FromStr;

use chrono::{NaiveDate, NaiveDateTime};

use super::{
    JsonText, OffsetTimestamp, OtherValue, SqlDecimal, SqlInterval, SqlTime, Temporal, TimeWithOffset, Value,
    WideInteger,
};

// A value as a result batch holds it: fixed kinds by value, text and bytes borrowed from the batch's buffer.
// `Decimal` and `WideInt` borrow their exact text; any other kind a batch keeps whole is `Value`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueRef<'a> {
    Null,
    Bool(bool),
    Int32(i32),
    Int(i64),
    UInt(u64),
    Float32(f32),
    Float64(f64),
    Uuid(uuid::Uuid),
    Date(Temporal<NaiveDate>),
    Time(SqlTime),
    TimeTz(TimeWithOffset),
    Timestamp(Temporal<NaiveDateTime>),
    TimestampTz(Temporal<OffsetTimestamp>),
    Interval(SqlInterval),
    Text(&'a str),
    // Text `JsonText::parse` accepts: it reads back as a `JsonText` without being parsed again.
    Json(&'a str),
    Bytes(&'a [u8]),
    Decimal(&'a str),
    WideInt(&'a str),
    Value(&'a Value),
}

impl ValueRef<'_> {
    pub fn is_null(&self) -> bool {
        match self {
            Self::Null => true,
            Self::Value(value) => value.is_null(),
            _ => false,
        }
    }

    // Exact: a batch keeps a decimal and a wide integer as the text their `Display` writes, which reads back equal.
    pub fn to_value(&self) -> Value {
        match *self {
            Self::Null => Value::Null,
            Self::Bool(flag) => Value::Bool(flag),
            Self::Int32(number) => Value::Int32(number),
            Self::Int(number) => Value::Int(number),
            Self::UInt(number) => Value::UInt(number),
            Self::Float32(number) => Value::Float32(number),
            Self::Float64(number) => Value::Float64(number),
            Self::Uuid(uuid) => Value::Uuid(uuid),
            Self::Date(date) => Value::Date(date),
            Self::Time(time) => Value::Time(time),
            Self::TimeTz(time) => Value::TimeTz(time),
            Self::Timestamp(stamp) => Value::Timestamp(stamp),
            Self::TimestampTz(stamp) => Value::TimestampTz(stamp),
            Self::Interval(interval) => Value::Interval(interval),
            Self::Text(text) => Value::Text(text.to_owned()),
            Self::Json(text) => Value::Json(JsonText::from_checked(text)),
            Self::Bytes(bytes) => Value::Bytes(bytes.to_vec()),
            Self::Decimal(text) => {
                SqlDecimal::from_str(text).map_or_else(|_| text_as_other("numeric", text), Value::Decimal)
            }
            Self::WideInt(text) => {
                WideInteger::from_str(text).map_or_else(|_| text_as_other("integer", text), Value::WideInt)
            }
            Self::Value(value) => value.clone(),
        }
    }
}

// Never reached: a batch writes only text these parse, and a value is not dropped for a broken invariant.
fn text_as_other(type_name: &str, text: &str) -> Value {
    Value::Other(Box::new(OtherValue {
        type_name: type_name.to_owned(),
        text: text.to_owned(),
    }))
}

impl<'a> From<&'a Value> for ValueRef<'a> {
    fn from(value: &'a Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::Int32(number) => Self::Int32(*number),
            Value::Int(number) => Self::Int(*number),
            Value::UInt(number) => Self::UInt(*number),
            Value::Float32(number) => Self::Float32(*number),
            Value::Float64(number) => Self::Float64(*number),
            Value::Uuid(uuid) => Self::Uuid(*uuid),
            Value::Date(date) => Self::Date(*date),
            Value::Time(time) => Self::Time(*time),
            Value::TimeTz(time) => Self::TimeTz(*time),
            Value::Timestamp(stamp) => Self::Timestamp(*stamp),
            Value::TimestampTz(stamp) => Self::TimestampTz(*stamp),
            Value::Interval(interval) => Self::Interval(*interval),
            Value::Text(text) => Self::Text(text),
            Value::Json(json) => Self::Json(json.as_str()),
            Value::Bytes(bytes) => Self::Bytes(bytes),
            Value::Decimal(_)
            | Value::WideInt(_)
            | Value::Bits(_)
            | Value::Array(_)
            | Value::Other(_)
            | Value::Undecodable(_) => Self::Value(value),
        }
    }
}
