//! Parameters as SQLite storage classes, as the SQLite driver binds
//! them: integers as INTEGER, floats as REAL, bytes as BLOB and the rest
//! as the text the app shows for it.

use tablepro_core::DriverError;
use tablepro_core::export::value_to_text;
use tablepro_core::statement::{BoundParam, Statement};
use tablepro_core::value::Value;
use tablepro_sqlite_dialect::CatalogParam;

use crate::hrana::{Arg, Stmt};
use crate::wire_value::encode_blob;

pub(crate) fn query(statement: &Statement) -> Result<Stmt, DriverError> {
    Ok(Stmt::query(statement.sql()).with_args(args(statement.params())?))
}

pub(crate) fn command(statement: &Statement) -> Result<Stmt, DriverError> {
    Ok(Stmt::command(statement.sql()).with_args(args(statement.params())?))
}

pub(crate) fn catalog_arg(param: CatalogParam) -> Arg {
    match param {
        CatalogParam::Text(value) => Arg::Text { value },
        CatalogParam::Integer(value) => integer(value),
        CatalogParam::Null => Arg::Null,
    }
}

fn args(params: &[BoundParam]) -> Result<Vec<Arg>, DriverError> {
    params.iter().map(|param| arg(param.value())).collect()
}

fn arg(value: &Value) -> Result<Arg, DriverError> {
    Ok(match value {
        Value::Null => Arg::Null,
        Value::Bool(flag) => integer(i64::from(*flag)),
        Value::Int32(value) => integer(i64::from(*value)),
        Value::Int(value) => integer(*value),
        // SQLite has no unsigned integer. Past i64 the digits go as text,
        // which keeps them exact where a real would round.
        Value::UInt(value) => i64::try_from(*value).map_or_else(|_| text(value.to_string()), integer),
        Value::WideInt(value) => match value.to_i128().and_then(|wide| i64::try_from(wide).ok()) {
            Some(value) => integer(value),
            None => text(value.to_string()),
        },
        Value::Float32(value) => float(f64::from(*value))?,
        Value::Float64(value) => float(*value)?,
        Value::Bytes(bytes) => Arg::Blob {
            base64: encode_blob(bytes),
        },
        Value::Undecodable(_) | Value::Array(_) => {
            return Err(DriverError::Protocol(format!(
                "a {} value cannot be sent as a libSQL parameter",
                value.variant_name()
            )));
        }
        other => value_to_text(other).map_or(Arg::Null, text),
    })
}

fn integer(value: i64) -> Arg {
    Arg::Integer {
        value: value.to_string(),
    }
}

fn text(value: String) -> Arg {
    Arg::Text { value }
}

/// JSON has no infinity, and the server would store the null it reads in
/// its place. A NaN is NULL to SQLite too.
fn float(value: f64) -> Result<Arg, DriverError> {
    if value.is_infinite() {
        return Err(DriverError::Protocol(
            "the libSQL protocol cannot carry an infinite number".to_owned(),
        ));
    }
    Ok(match value.is_nan() {
        true => Arg::Null,
        false => Arg::Float { value },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_goes_as_the_class_that_keeps_it() {
        assert_eq!(arg(&Value::Bool(true)), Ok(integer(1)));
        assert_eq!(arg(&Value::UInt(u64::MAX)), Ok(text("18446744073709551615".to_owned())));
        assert_eq!(arg(&Value::Float64(1.5)), Ok(Arg::Float { value: 1.5 }));
        assert_eq!(
            arg(&Value::Bytes(vec![0, 255])),
            Ok(Arg::Blob {
                base64: "AP8=".to_owned()
            })
        );
    }

    #[test]
    fn an_infinity_is_refused_rather_than_stored_as_null() {
        assert!(arg(&Value::Float64(f64::INFINITY)).is_err());
        assert_eq!(arg(&Value::Float64(f64::NAN)), Ok(Arg::Null));
    }
}
