//! How a DateTime or DateTime64 key column names a row.
//!
//! The server writes both as wall-clock text, which reads the same twice
//! in the hour a clock change repeats, and reads such text back as the
//! first of the two. So a page reads the seconds since 1970 beside the
//! cell and a save compares those. A row read by the user's own SQL has
//! only the text, so its condition matches both.

use tablepro_core::column::{ColumnInfo, ColumnKind};
use tablepro_core::statement::ParamType;
use tablepro_core::value::Value;

/// How exactly a column stores its instants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstantKey {
    /// DateTime: whole seconds.
    Seconds,
    /// DateTime64, with its fractional digits.
    Fraction(u8),
}

impl InstantKey {
    pub(crate) fn of(column: &ColumnInfo) -> Option<Self> {
        let ColumnKind::Timestamp { fractional_digits, .. } = column.column_type.kind else {
            return None;
        };
        let declared = column.column_type.catalog.as_ref()?.cast_target.as_sql();
        if declared.starts_with("DateTime64") {
            return fractional_digits.map(Self::Fraction);
        }
        declared.starts_with("DateTime").then_some(Self::Seconds)
    }

    /// The seconds since 1970 of `column_sql`, which no time zone
    /// changes. A DateTime64 can hold dates the server cannot write in
    /// every zone, so its UTC text would not do.
    pub(crate) fn read(self, column_sql: &str) -> String {
        match self {
            Self::Seconds => format!("toInt64({column_sql})"),
            Self::Fraction(digits) => format!("toDecimal128({column_sql}, {digits})"),
        }
    }

    /// The parameter `value` binds as, and the SQL around its marker,
    /// when `value` is what `read` gave.
    pub(crate) fn bind(self, value: &Value, param: &str) -> Option<(ParamType, String)> {
        match (self, value) {
            (Self::Seconds, Value::Int(_)) => Some((ParamType::Int64, format!("toDateTime({{{param}:Int64}})"))),
            (Self::Fraction(digits), Value::Decimal(_)) => Some((
                ParamType::Decimal,
                format!("toDateTime64({{{param}:Decimal(38, {digits})}}, {digits})"),
            )),
            _ => None,
        }
    }
}

/// The rows whose cell reads as the wall-clock time `marker_sql` names,
/// both hours of a repeated one included. The bounds only let the
/// sorting key narrow the read: no clock change moves a day. The server
/// takes a bare `toString(ts)` for ascending even where the clock goes
/// back, and then skips granules that hold a match (measured on 24.8, 25.8
/// and 26.3), so `concat` keeps it away from the sorting key.
pub(crate) fn reads_as(column_sql: &str, marker_sql: &str) -> String {
    let day = "INTERVAL 86400 SECOND";
    format!(
        "{column_sql} >= toDateTime64({marker_sql}, 0) - {day} \
         AND {column_sql} <= toDateTime64({marker_sql}, 0) + {day} \
         AND concat(toString({column_sql}), '') = toString({marker_sql})"
    )
}
