mod json;
mod object;
mod scalar;
mod vector;
mod zones;

use object::object_text;
pub(crate) use zones::{RegionNames, Zones};

use oracledb::{
    DB_TYPE_BFILE, DB_TYPE_BINARY_DOUBLE, DB_TYPE_BINARY_FLOAT, DB_TYPE_BLOB, DB_TYPE_BOOLEAN, DB_TYPE_CHAR,
    DB_TYPE_CLOB, DB_TYPE_DATE, DB_TYPE_INTERVAL_DS, DB_TYPE_INTERVAL_YM, DB_TYPE_JSON, DB_TYPE_LONG,
    DB_TYPE_LONG_NVARCHAR, DB_TYPE_LONG_RAW, DB_TYPE_NCHAR, DB_TYPE_NCLOB, DB_TYPE_NUMBER, DB_TYPE_NVARCHAR,
    DB_TYPE_OBJECT, DB_TYPE_RAW, DB_TYPE_ROWID, DB_TYPE_TIMESTAMP, DB_TYPE_TIMESTAMP_LTZ, DB_TYPE_TIMESTAMP_TZ,
    DB_TYPE_UROWID, DB_TYPE_VARCHAR, DB_TYPE_VECTOR, DbObject, Error, FromDbValue, JsonValue, Lob, Metadata,
    NestedTable, OracleIntervalDS, OracleIntervalYM, OracleNumber, OracleTimestamp, Row, Varray, Vector,
};
use tablepro_core::Value;
use tablepro_core::value::{OtherValue, UndecodableReason, UndecodedValue};

use crate::bfile;
use crate::column_type::type_name;

pub(crate) fn decode_row(row: &mut Row, zones: &Zones<'_>) -> Vec<Value> {
    (0..row.columns().len()).map(|index| cell(row, index, zones)).collect()
}

fn cell(row: &mut Row, index: usize, zones: &Zones<'_>) -> Value {
    let Some(metadata) = row.columns().get(index).cloned() else {
        return Value::Null;
    };
    decode(Cell { row, index }, &metadata, zones)
        .unwrap_or_else(|_| undecodable(&metadata, UndecodableReason::OutOfRange))
}

// Where a value of some type is read from: one cell or attribute, or every element of a collection.
trait Source {
    type Out;

    fn read<T: for<'a> FromDbValue<'a>>(self, value: impl Fn(T) -> Value) -> Result<Self::Out, Error>;

    fn unsupported(self, metadata: &Metadata) -> Self::Out;
}

struct Cell<'r> {
    row: &'r mut Row,
    index: usize,
}

impl Source for Cell<'_> {
    type Out = Value;

    fn read<T: for<'a> FromDbValue<'a>>(self, value: impl Fn(T) -> Value) -> Result<Value, Error> {
        Ok(self.row.take::<Option<T>>(self.index)?.map_or(Value::Null, value))
    }

    fn unsupported(self, metadata: &Metadata) -> Value {
        undecodable(metadata, UndecodableReason::UnsupportedType)
    }
}

fn decode<S: Source>(source: S, metadata: &Metadata, zones: &Zones<'_>) -> Result<S::Out, Error> {
    let db_type = metadata.db_type();
    let zoned = |value: Option<Value>| value.unwrap_or_else(|| undecodable(metadata, UndecodableReason::OutOfRange));
    if db_type == DB_TYPE_NUMBER {
        source.read(|number: OracleNumber| scalar::number(&number, metadata))
    } else if [
        DB_TYPE_VARCHAR,
        DB_TYPE_NVARCHAR,
        DB_TYPE_CHAR,
        DB_TYPE_NCHAR,
        DB_TYPE_LONG,
        DB_TYPE_LONG_NVARCHAR,
        DB_TYPE_CLOB,
        DB_TYPE_NCLOB,
        DB_TYPE_ROWID,
        DB_TYPE_UROWID,
    ]
    .contains(&db_type)
    {
        source.read(Value::Text)
    } else if [DB_TYPE_RAW, DB_TYPE_LONG_RAW, DB_TYPE_BLOB].contains(&db_type) {
        source.read(Value::Bytes)
    } else if db_type == DB_TYPE_DATE || db_type == DB_TYPE_TIMESTAMP {
        source.read(|stamp: OracleTimestamp| scalar::timestamp(&stamp, metadata))
    } else if db_type == DB_TYPE_TIMESTAMP_TZ {
        source.read(|stamp: OracleTimestamp| zoned(zones.stored(&stamp)))
    } else if db_type == DB_TYPE_TIMESTAMP_LTZ {
        source.read(|stamp: OracleTimestamp| zoned(zones.local(&stamp)))
    } else if db_type == DB_TYPE_BINARY_FLOAT {
        source.read(Value::Float32)
    } else if db_type == DB_TYPE_BINARY_DOUBLE {
        source.read(Value::Float64)
    } else if db_type == DB_TYPE_BOOLEAN {
        source.read(Value::Bool)
    } else if db_type == DB_TYPE_INTERVAL_DS {
        source.read(|interval: OracleIntervalDS| scalar::day_interval(&interval, metadata))
    } else if db_type == DB_TYPE_INTERVAL_YM {
        source.read(|interval: OracleIntervalYM| scalar::year_interval(&interval, metadata))
    } else if db_type == DB_TYPE_JSON {
        source.read(|document: JsonValue| json::value(&document, metadata))
    } else if db_type == DB_TYPE_VECTOR {
        source.read(|vector: Vector| vector::value(&vector))
    } else if db_type == DB_TYPE_OBJECT {
        object(source, metadata, zones)
    } else if db_type == DB_TYPE_BFILE {
        source.read(|file: Lob| match file.file_name() {
            Ok((directory, name)) => other(metadata, bfile::text(&directory, &name)),
            Err(_) => undecodable(metadata, UndecodableReason::OutOfRange),
        })
    } else {
        Ok(source.unsupported(metadata))
    }
}

fn object<S: Source>(source: S, metadata: &Metadata, zones: &Zones<'_>) -> Result<S::Out, Error> {
    let failed = |_| undecodable(metadata, UndecodableReason::UnsupportedType);
    match metadata.db_object_type() {
        Some(kind) if kind.is_nested_table() => source.read(|table: NestedTable| {
            let element = table.db_object_type().element_metadata().cloned();
            object::elements(table, element.as_ref(), zones).map_or_else(failed, Value::Array)
        }),
        Some(kind) if kind.is_varray() => source.read(|array: Varray| {
            let element = array.db_object_type().element_metadata().cloned();
            object::elements(array, element.as_ref(), zones).map_or_else(failed, Value::Array)
        }),
        Some(kind) if kind.is_object() && !kind.attributes().is_empty() => {
            source.read(|object: DbObject| object_text(object, zones).map_or_else(failed, |text| other(metadata, text)))
        }
        // An opaque type, such as ANYDATA, has no attributes to show.
        _ => Ok(source.unsupported(metadata)),
    }
}

fn undecodable(metadata: &Metadata, reason: UndecodableReason) -> Value {
    Value::Undecodable(Box::new(UndecodedValue {
        type_name: type_name(metadata),
        reason,
    }))
}

fn other(metadata: &Metadata, text: String) -> Value {
    Value::Other(Box::new(OtherValue {
        type_name: type_name(metadata),
        text,
    }))
}
