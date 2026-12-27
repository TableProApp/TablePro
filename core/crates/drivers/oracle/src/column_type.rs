use oracledb::{
    DB_TYPE_BINARY_DOUBLE, DB_TYPE_BINARY_FLOAT, DB_TYPE_BLOB, DB_TYPE_BOOLEAN, DB_TYPE_CHAR, DB_TYPE_CLOB,
    DB_TYPE_DATE, DB_TYPE_INTERVAL_DS, DB_TYPE_INTERVAL_YM, DB_TYPE_JSON, DB_TYPE_LONG, DB_TYPE_LONG_NVARCHAR,
    DB_TYPE_LONG_RAW, DB_TYPE_NCHAR, DB_TYPE_NCLOB, DB_TYPE_NUMBER, DB_TYPE_NVARCHAR, DB_TYPE_OBJECT, DB_TYPE_RAW,
    DB_TYPE_ROWID, DB_TYPE_TIMESTAMP, DB_TYPE_TIMESTAMP_LTZ, DB_TYPE_TIMESTAMP_TZ, DB_TYPE_UROWID, DB_TYPE_VARCHAR,
    DB_TYPE_VECTOR, DB_TYPE_XMLTYPE, Metadata,
};
use tablepro_core::column::{
    BoolStorage, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TemporalZone,
    TextLength,
};
use tablepro_core::value::IntervalText;

// Every whole number of this many digits fits an i64.
const INT64_DIGITS: u32 = 18;

pub(crate) fn result_column(metadata: &Metadata) -> ResultColumn {
    ResultColumn::new(
        metadata.name(),
        ColumnType {
            name: type_name(metadata),
            kind: kind(metadata),
            catalog: None,
            dynamic_storage: false,
            read_form: match metadata.db_type() == DB_TYPE_TIMESTAMP_TZ {
                true => ReadForm::ServerText,
                false => ReadForm::Native,
            },
        },
    )
}

// A LOB is fetched inside the row, which the server reports as a LONG.
pub(crate) fn type_name(metadata: &Metadata) -> String {
    let db_type = metadata.db_type();
    if let Some(object) = metadata.db_object_type() {
        return object.fqn();
    }
    if db_type == DB_TYPE_NUMBER {
        return number_name(metadata.precision(), metadata.scale());
    }
    if db_type == DB_TYPE_NVARCHAR {
        return format!("NVARCHAR2({})", metadata.max_size());
    }
    if db_type == DB_TYPE_VARCHAR {
        return format!("VARCHAR2({})", metadata.max_size());
    }
    if db_type == DB_TYPE_LONG_NVARCHAR {
        return "NCLOB".to_owned();
    }
    metadata.data_type()
}

pub(crate) fn lob_name(fetched_as: String) -> String {
    match fetched_as.as_str() {
        "LONG" => "CLOB".to_owned(),
        "LONG RAW" => "BLOB".to_owned(),
        _ => fetched_as,
    }
}

fn number_name(precision: u8, scale: i8) -> String {
    match (precision, scale) {
        (0, -127) => "NUMBER".to_owned(),
        // FLOAT counts its precision in binary digits.
        (precision, -127) => format!("FLOAT({precision})"),
        (0, scale) => format!("NUMBER(*,{scale})"),
        (precision, 0) => format!("NUMBER({precision})"),
        (precision, scale) => format!("NUMBER({precision},{scale})"),
    }
}

pub(crate) fn number_kind(precision: Option<u32>, scale: Option<i32>) -> ColumnKind {
    match (precision, scale) {
        (Some(1..=INT64_DIGITS), Some(0)) => ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }),
        (Some(precision), Some(scale)) => match u32::try_from(scale) {
            Ok(scale) => ColumnKind::Decimal {
                precision: Some(precision),
                scale: Some(scale),
            },
            Err(_) => ANY_NUMBER,
        },
        _ => ANY_NUMBER,
    }
}

const ANY_NUMBER: ColumnKind = ColumnKind::Decimal {
    precision: None,
    scale: None,
};

fn kind(metadata: &Metadata) -> ColumnKind {
    let db_type = metadata.db_type();
    let size = metadata.max_size();
    let digits = u8::try_from(metadata.scale()).ok();
    let timestamp = |digits, zone| ColumnKind::Timestamp {
        fractional_digits: digits,
        zone,
    };
    if db_type == DB_TYPE_NUMBER {
        let precision = Some(u32::from(metadata.precision())).filter(|digits| *digits > 0);
        let scale = Some(i32::from(metadata.scale())).filter(|scale| *scale != -127);
        number_kind(precision, scale)
    } else if db_type == DB_TYPE_BINARY_FLOAT {
        ColumnKind::Float(FloatWidth::F32)
    } else if db_type == DB_TYPE_BINARY_DOUBLE {
        ColumnKind::Float(FloatWidth::F64)
    } else if db_type == DB_TYPE_BOOLEAN {
        ColumnKind::Bool(BoolStorage::Native)
    } else if db_type == DB_TYPE_DATE {
        timestamp(Some(0), TemporalZone::Naive)
    } else if db_type == DB_TYPE_TIMESTAMP {
        timestamp(digits, TemporalZone::Naive)
    } else if db_type == DB_TYPE_TIMESTAMP_TZ || db_type == DB_TYPE_TIMESTAMP_LTZ {
        timestamp(digits, TemporalZone::Offset)
    } else if db_type == DB_TYPE_INTERVAL_DS {
        ColumnKind::Interval(IntervalText::DayToSecond)
    } else if db_type == DB_TYPE_INTERVAL_YM {
        ColumnKind::Interval(IntervalText::YearToMonth)
    } else if db_type == DB_TYPE_CHAR || db_type == DB_TYPE_NCHAR {
        ColumnKind::Text {
            length: TextLength::Fixed(size),
        }
    } else if db_type == DB_TYPE_VARCHAR || db_type == DB_TYPE_NVARCHAR {
        ColumnKind::Text {
            length: TextLength::Varying(size),
        }
    } else if [
        DB_TYPE_LONG,
        DB_TYPE_LONG_NVARCHAR,
        DB_TYPE_CLOB,
        DB_TYPE_NCLOB,
        DB_TYPE_ROWID,
        DB_TYPE_UROWID,
    ]
    .contains(&db_type)
    {
        ColumnKind::Text {
            length: TextLength::Unbounded,
        }
    } else if db_type == DB_TYPE_RAW {
        ColumnKind::Bytes {
            length: TextLength::Varying(size),
        }
    } else if [DB_TYPE_LONG_RAW, DB_TYPE_BLOB].contains(&db_type) {
        ColumnKind::Bytes {
            length: TextLength::Unbounded,
        }
    } else if db_type == DB_TYPE_JSON {
        ColumnKind::Json { binary: true }
    } else if db_type == DB_TYPE_XMLTYPE {
        ColumnKind::Xml
    } else if db_type == DB_TYPE_OBJECT {
        ColumnKind::Composite
    } else if db_type == DB_TYPE_VECTOR {
        ColumnKind::Array {
            element: Box::new(ColumnKind::Float(FloatWidth::F64)),
        }
    } else {
        ColumnKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_an_integer_only_where_every_value_fits_one() {
        let whole = ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        });

        assert_eq!(number_kind(Some(18), Some(0)), whole);
        assert_eq!(
            number_kind(Some(19), Some(0)),
            ColumnKind::Decimal {
                precision: Some(19),
                scale: Some(0)
            }
        );
        assert_eq!(
            number_kind(Some(10), Some(2)),
            ColumnKind::Decimal {
                precision: Some(10),
                scale: Some(2)
            }
        );
        assert_eq!(number_kind(Some(5), Some(-2)), ANY_NUMBER);
        assert_eq!(number_kind(None, None), ANY_NUMBER);
    }

    #[test]
    fn a_number_is_named_as_it_was_declared() {
        assert_eq!(number_name(0, -127), "NUMBER");
        assert_eq!(number_name(126, -127), "FLOAT(126)");
        assert_eq!(number_name(10, 0), "NUMBER(10)");
        assert_eq!(number_name(10, 2), "NUMBER(10,2)");
        assert_eq!(number_name(0, 0), "NUMBER(*,0)");
    }
}
