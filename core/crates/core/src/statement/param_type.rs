use crate::column::SqlTypeExpr;
use crate::value::Value;

/// What the server expects a parameter to be.
///
/// The driver binds by this rather than by guessing from the value, so
/// an `Int` reaching a `smallint` column is caught here rather than
/// coming back as a server error the user has to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamType {
    Bool,
    Int16,
    Int32,
    Int64,
    UInt64,
    Float32,
    Float64,
    Decimal,
    Text,
    /// CHAR and friends: text the server pads to a fixed width.
    FixedText,
    Bytes,
    /// A string of bits, which an engine with a bit-string type sends in
    /// its own encoding rather than as bytes.
    Bits,
    Uuid,
    Json,
    JsonBinary,
    Date,
    Time,
    TimeTz,
    Timestamp,
    TimestampTz,
    Interval,
    /// A type only the server names, bound as text and cast on the way
    /// in. Enums, ranges, composites and geometry arrive here, as text
    /// the user typed or as the server's own text read back. An array
    /// does too: the driver writes the text its server reads one from.
    ServerText(SqlTypeExpr),
}

impl ParamType {
    /// Whether this parameter can carry the value.
    ///
    /// Null is accepted everywhere: every SQL type is nullable at the
    /// parameter level, and the column's own constraint is the
    /// server's to enforce.
    pub fn accepts(&self, value: &Value) -> bool {
        if value.is_null() {
            return true;
        }
        matches!(
            (self, value),
            (Self::Bool, Value::Bool(_))
                | (Self::Int16 | Self::Int32 | Self::Int64, Value::Int(_) | Value::Int32(_))
                | (Self::Int64 | Self::UInt64, Value::UInt(_))
                | (Self::Float32, Value::Float32(_))
                | (Self::Float64, Value::Float64(_) | Value::Float32(_))
                | (
                    Self::Decimal,
                    Value::Decimal(_) | Value::Int32(_) | Value::Int(_) | Value::UInt(_) | Value::WideInt(_)
                )
                | (Self::Text | Self::FixedText | Self::ServerText(_), Value::Text(_))
                | (Self::ServerText(_), Value::Other(_) | Value::Array(_))
                | (Self::Bytes, Value::Bytes(_))
                | (Self::Bits, Value::Bits(_))
                | (Self::Uuid, Value::Uuid(_))
                | (Self::Json | Self::JsonBinary, Value::Json(_))
                | (Self::Date, Value::Date(_))
                | (Self::Time, Value::Time(_))
                | (Self::TimeTz, Value::TimeTz(_))
                | (Self::Timestamp, Value::Timestamp(_))
                | (Self::TimestampTz, Value::TimestampTz(_))
                | (Self::Interval, Value::Interval(_))
        )
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Bool => "Bool",
            Self::Int16 => "Int16",
            Self::Int32 => "Int32",
            Self::Int64 => "Int64",
            Self::UInt64 => "UInt64",
            Self::Float32 => "Float32",
            Self::Float64 => "Float64",
            Self::Decimal => "Decimal",
            Self::Text => "Text",
            Self::FixedText => "FixedText",
            Self::Bytes => "Bytes",
            Self::Bits => "Bits",
            Self::Uuid => "Uuid",
            Self::Json => "Json",
            Self::JsonBinary => "JsonBinary",
            Self::Date => "Date",
            Self::Time => "Time",
            Self::TimeTz => "TimeTz",
            Self::Timestamp => "Timestamp",
            Self::TimestampTz => "TimestampTz",
            Self::Interval => "Interval",
            Self::ServerText(_) => "ServerText",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_TYPE: [ParamType; 21] = [
        ParamType::Bool,
        ParamType::Int16,
        ParamType::Int32,
        ParamType::Int64,
        ParamType::UInt64,
        ParamType::Float32,
        ParamType::Float64,
        ParamType::Decimal,
        ParamType::Text,
        ParamType::FixedText,
        ParamType::Bytes,
        ParamType::Bits,
        ParamType::Uuid,
        ParamType::Json,
        ParamType::JsonBinary,
        ParamType::Date,
        ParamType::Time,
        ParamType::TimeTz,
        ParamType::Timestamp,
        ParamType::TimestampTz,
        ParamType::Interval,
    ];

    #[test]
    fn param_type_accepts_null_for_every_variant() {
        for param_type in EVERY_TYPE {
            assert!(param_type.accepts(&Value::Null), "{param_type:?}");
        }
        assert!(
            ParamType::ServerText(SqlTypeExpr::from_catalog_text("mood")).accepts(&Value::Null),
            "a server type refused a null"
        );
    }

    #[test]
    fn a_param_type_refuses_a_value_of_another_shape() {
        assert!(!ParamType::Uuid.accepts(&Value::Text("not a uuid".to_owned())));
        assert!(!ParamType::Int32.accepts(&Value::Text("7".to_owned())));
        assert!(!ParamType::Bool.accepts(&Value::Int(1)));
        assert!(
            !ParamType::Timestamp.accepts(&Value::Date(crate::value::Temporal::Finite(
                chrono::NaiveDate::from_ymd_opt(2024, 1, 1).expect("a date")
            )))
        );
    }

    #[test]
    fn bits_and_bytes_are_bound_apart() {
        let bits = Value::Bits(crate::value::BitString::from_u64(0b101, 3));

        assert!(ParamType::Bits.accepts(&bits));
        assert!(!ParamType::Bytes.accepts(&bits), "bits went out as bytes");
        assert!(!ParamType::Bits.accepts(&Value::Bytes(vec![5])));
    }

    #[test]
    fn a_server_type_takes_its_own_text_back() {
        let server = ParamType::ServerText(SqlTypeExpr::from_catalog_text("inet"));
        let read_back = Value::Other(Box::new(crate::value::OtherValue {
            type_name: "inet".to_owned(),
            text: "10.0.0.1/32".to_owned(),
        }));

        assert!(server.accepts(&read_back));
        assert!(server.accepts(&Value::Text("10.0.0.1".to_owned())));
        assert!(
            !ParamType::Text.accepts(&read_back),
            "only a server type parses the server's own text"
        );
    }

    #[test]
    fn only_a_server_type_takes_an_array() {
        let tags = Value::Array(vec![Value::Text("x".to_owned())]);

        assert!(ParamType::ServerText(SqlTypeExpr::from_catalog_text("Array(String)")).accepts(&tags));
        assert!(!ParamType::Text.accepts(&tags));
        assert!(!ParamType::Json.accepts(&tags));
    }

    #[test]
    fn widening_conversions_the_server_does_anyway_are_accepted() {
        // The server widens these itself, so refusing them here would
        // only make the caller write a cast.
        assert!(ParamType::Float64.accepts(&Value::Float32(1.5)));
        assert!(ParamType::Decimal.accepts(&Value::Int(3)));
        assert!(ParamType::Int64.accepts(&Value::UInt(3)));
        assert!(ParamType::Int64.accepts(&Value::Int32(3)));
        assert!(ParamType::Decimal.accepts(&Value::Int32(3)));
        assert!(
            !ParamType::Float64.accepts(&Value::Int32(3)),
            "an int32 bound as a double"
        );
        assert!(
            !ParamType::Float32.accepts(&Value::Float64(1.5)),
            "narrowing was accepted"
        );
    }
}
