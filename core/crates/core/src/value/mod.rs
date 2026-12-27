mod bit_string;
mod decimal;
mod identity;
mod interval;
mod json_text;
mod offset_timestamp;
pub mod order;
mod other;
mod temporal;
mod time;
mod time_with_offset;
mod undecodable;
mod value_ref;
mod wide_integer;

pub use bit_string::{BitString, BitStringError};
pub use decimal::{DecimalParseError, SqlDecimal};
pub use identity::{ValueIdentity, same_value};
pub use interval::{IntervalParseError, IntervalText, SqlInterval};
pub use json_text::{JsonText, JsonTextError};
pub use offset_timestamp::OffsetTimestamp;
pub use other::OtherValue;
pub use temporal::Temporal;
pub use time::{SqlTime, TimeRangeError};
pub use time_with_offset::TimeWithOffset;
pub use undecodable::{UndecodableReason, UndecodedValue};
pub use value_ref::ValueRef;
pub use wide_integer::{WideInteger, WideIntegerParseError};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    // MongoDB's int32, read apart from a long so an edit writes it back as one; other engines read Int.
    Int32(i32),
    Int(i64),
    UInt(u64),
    WideInt(WideInteger),
    Float32(f32),
    Float64(f64),
    Decimal(SqlDecimal),
    Text(String),
    Bytes(Vec<u8>),
    Uuid(uuid::Uuid),
    Json(JsonText),
    Date(Temporal<chrono::NaiveDate>),
    Time(SqlTime),
    TimeTz(TimeWithOffset),
    Timestamp(Temporal<chrono::NaiveDateTime>),
    TimestampTz(Temporal<OffsetTimestamp>),
    Interval(SqlInterval),
    Bits(BitString),
    Array(Vec<Value>),
    Other(Box<OtherValue>),
    Undecodable(Box<UndecodedValue>),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Whether the value reads as a number, so a column of no declared
    /// type holding only such values lines up as numbers do.
    pub fn is_number(&self) -> bool {
        match self {
            Self::Int32(_)
            | Self::Int(_)
            | Self::UInt(_)
            | Self::WideInt(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::Decimal(_) => true,
            Self::Text(text) => text.parse::<f64>().is_ok(),
            Self::Other(other) => other.text.parse::<f64>().is_ok(),
            _ => false,
        }
    }

    pub fn variant_name(&self) -> &'static str {
        match self {
            Self::Null => "Null",
            Self::Bool(_) => "Bool",
            Self::Int32(_) => "Int32",
            Self::Int(_) => "Int",
            Self::UInt(_) => "UInt",
            Self::WideInt(_) => "WideInt",
            Self::Float32(_) => "Float32",
            Self::Float64(_) => "Float64",
            Self::Decimal(_) => "Decimal",
            Self::Text(_) => "Text",
            Self::Bytes(_) => "Bytes",
            Self::Uuid(_) => "Uuid",
            Self::Json(_) => "Json",
            Self::Date(_) => "Date",
            Self::Time(_) => "Time",
            Self::TimeTz(_) => "TimeTz",
            Self::Timestamp(_) => "Timestamp",
            Self::TimestampTz(_) => "TimestampTz",
            Self::Interval(_) => "Interval",
            Self::Bits(_) => "Bits",
            Self::Array(_) => "Array",
            Self::Other(_) => "Other",
            Self::Undecodable(_) => "Undecodable",
        }
    }

    pub fn as_exact_u64(&self) -> Option<u64> {
        match self {
            Self::Int32(value) => u64::try_from(*value).ok(),
            Self::Int(value) => u64::try_from(*value).ok(),
            Self::UInt(value) => Some(*value),
            Self::Decimal(decimal) => match decimal.to_scaled_i128() {
                Some((mantissa, 0)) => u64::try_from(mantissa).ok(),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_size_is_at_most_32_bytes() {
        assert!(std::mem::size_of::<Value>() <= 32, "{}", std::mem::size_of::<Value>());
    }

    #[test]
    fn as_exact_u64_accepts_only_exact_non_negative_integers() {
        assert_eq!(Value::Int(7).as_exact_u64(), Some(7));
        assert_eq!(Value::Int(-1).as_exact_u64(), None);
        assert_eq!(Value::Int32(7).as_exact_u64(), Some(7));
        assert_eq!(Value::UInt(u64::MAX).as_exact_u64(), Some(u64::MAX));
        assert_eq!(Value::Decimal("42".parse().unwrap()).as_exact_u64(), Some(42));
        assert_eq!(Value::Decimal("42.0".parse().unwrap()).as_exact_u64(), None);
        assert_eq!(Value::Text("7".to_owned()).as_exact_u64(), None);
        assert!(Value::Null.is_null());
        assert_eq!(Value::Array(Vec::new()).variant_name(), "Array");
    }
}
