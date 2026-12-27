use oracledb::{DbObject, Error, FromDbValue, Metadata, NestedTable, Varray};
use tablepro_core::Value;
use tablepro_core::value::{IntervalText, Temporal, UndecodableReason};

use super::{Source, Zones, decode, undecodable};

struct Attribute {
    object: DbObject,
    name: String,
}

impl Source for &mut Attribute {
    type Out = Value;

    fn read<T: for<'a> FromDbValue<'a>>(self, value: impl Fn(T) -> Value) -> Result<Value, Error> {
        Ok(self.object.take::<Option<T>>(&self.name)?.map_or(Value::Null, value))
    }

    fn unsupported(self, metadata: &Metadata) -> Value {
        undecodable(metadata, UndecodableReason::UnsupportedType)
    }
}

// As the constructor that makes it, `SHOP.POINT(1, 2)`.
pub(super) fn object_text(object: DbObject, zones: &Zones<'_>) -> Result<String, Error> {
    let kind = object.db_object_type().clone();
    let mut attribute = Attribute {
        object,
        name: String::new(),
    };
    let mut parts = Vec::with_capacity(kind.attributes().len());
    for metadata in kind.attributes() {
        attribute.name = metadata.name().to_owned();
        parts.push(literal(&decode(&mut attribute, metadata, zones)?));
    }
    Ok(format!("{}({})", kind.fqn(), parts.join(", ")))
}

pub(super) trait Collection: Sized {
    fn into_values<T: for<'a> FromDbValue<'a>>(self) -> Result<Vec<T>, Error>;
}

macro_rules! collection {
    ($($kind:ty),+) => {$(
        impl Collection for $kind {
            fn into_values<T: for<'a> FromDbValue<'a>>(self) -> Result<Vec<T>, Error> {
                Vec::<T>::try_from(self)
            }
        }
    )+};
}

collection!(NestedTable, Varray);

struct Elements<C>(C);

impl<C: Collection> Source for Elements<C> {
    type Out = Vec<Value>;

    fn read<T: for<'a> FromDbValue<'a>>(self, value: impl Fn(T) -> Value) -> Result<Vec<Value>, Error> {
        let elements = self.0.into_values::<Option<T>>()?;
        Ok(elements
            .into_iter()
            .map(|element| element.map_or(Value::Null, &value))
            .collect())
    }

    fn unsupported(self, metadata: &Metadata) -> Vec<Value> {
        vec![undecodable(metadata, UndecodableReason::UnsupportedType)]
    }
}

pub(super) fn elements<C: Collection>(
    collection: C,
    element: Option<&Metadata>,
    zones: &Zones<'_>,
) -> Result<Vec<Value>, Error> {
    match element {
        Some(metadata) => decode(Elements(collection), metadata, zones),
        None => Ok(Vec::new()),
    }
}

fn literal(value: &Value) -> String {
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "''"));
    match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.to_owned(),
        Value::Int(integer) => integer.to_string(),
        Value::Decimal(decimal) => decimal.to_string(),
        Value::Float32(real) => real.to_string(),
        Value::Float64(real) => real.to_string(),
        Value::Text(text) => quoted(text),
        Value::Json(json) => quoted(json.as_str()),
        Value::Bytes(bytes) => format!("HEXTORAW('{}')", tablepro_core::hex::encode_lower(bytes)),
        Value::Timestamp(Temporal::Finite(stamp)) => format!("TIMESTAMP '{stamp}'"),
        Value::TimestampTz(Temporal::Finite(stamp)) => {
            format!("TIMESTAMP '{}'", stamp.to_datetime().format("%Y-%m-%d %H:%M:%S%.f %:z"))
        }
        Value::Interval(interval) => quoted(&interval.text(match interval.months {
            0 => IntervalText::DayToSecond,
            _ => IntervalText::YearToMonth,
        })),
        Value::Array(values) => format!("({})", values.iter().map(literal).collect::<Vec<_>>().join(", ")),
        Value::Other(other) => other.text.clone(),
        other => format!("<{}>", other.variant_name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_inside_an_object_is_quoted() {
        assert_eq!(literal(&Value::Text("it's".to_owned())), "'it''s'");
        assert_eq!(literal(&Value::Array(vec![Value::Int(1), Value::Null])), "(1, NULL)");
        assert_eq!(literal(&Value::Bytes(vec![0, 255])), "HEXTORAW('00ff')");
    }
}
