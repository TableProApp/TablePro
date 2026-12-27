use tablepro_core::column::{
    BoolStorage, CatalogType, ColumnKind, ColumnType, FloatWidth, ReadForm, SqlTypeExpr, TemporalZone, TextLength,
};
use tablepro_core::value::IntervalText;

use crate::column_type::number_kind;
use crate::dialect::quote;

const DEFAULT_UROWID_LENGTH: i64 = 4_000;

#[derive(Debug, Clone, Default)]
pub(crate) struct TypeFacts {
    pub(crate) name: String,
    pub(crate) length: Option<i64>,
    pub(crate) precision: Option<i64>,
    pub(crate) scale: Option<i64>,
    pub(crate) char_length: Option<i64>,
    pub(crate) counts_characters: bool,
    pub(crate) owner: Option<String>,
    pub(crate) reference: bool,
    pub(crate) vector_info: Option<String>,
    pub(crate) table_owner: String,
}

impl TypeFacts {
    // The type as CREATE TABLE takes it back.
    pub(crate) fn declaration(&self) -> String {
        match self.owner.as_deref() {
            Some(owner) => self.user_type(owner),
            None if self.reference => self.user_type(&self.table_owner),
            None => self.built_in(),
        }
    }

    pub(crate) fn column_type(&self) -> ColumnType {
        let declaration = self.declaration();
        match (self.owner.as_deref(), self.name.as_str()) {
            (None, _) if !self.reference => column_type(&declaration),
            (_, "XMLTYPE") => ColumnType {
                name: declaration.clone(),
                ..column_type("XMLTYPE")
            },
            (Some("MDSYS"), "SDO_GEOMETRY") => typed(&declaration, ColumnKind::Spatial, ReadForm::Native),
            _ => typed(&declaration, ColumnKind::Composite, ReadForm::Native),
        }
    }

    fn built_in(&self) -> String {
        let name = &self.name;
        let sized = |length: Option<i64>| match length.filter(|length| *length > 0) {
            Some(length) => format!("{name}({length})"),
            None => name.clone(),
        };
        match name.as_str() {
            // A bare length takes the unit of the session that runs the statement.
            "VARCHAR2" | "CHAR" => {
                let (length, unit) = match self.counts_characters {
                    true => (self.char_length, "CHAR"),
                    false => (self.length, "BYTE"),
                };
                length.map_or_else(|| name.clone(), |length| format!("{name}({length} {unit})"))
            }
            "NVARCHAR2" | "NCHAR" => sized(self.char_length),
            "RAW" => sized(self.length),
            "UROWID" => sized(self.length.filter(|length| *length != DEFAULT_UROWID_LENGTH)),
            "FLOAT" => sized(self.precision),
            "NUMBER" => match (self.precision, self.scale) {
                (None, None) => name.clone(),
                (None, Some(scale)) => format!("NUMBER(*,{scale})"),
                (Some(precision), None | Some(0)) => format!("NUMBER({precision})"),
                (Some(precision), Some(scale)) => format!("NUMBER({precision},{scale})"),
            },
            "VECTOR" => self
                .vector_info
                .as_deref()
                .and_then(vector_declaration)
                .unwrap_or_else(|| name.clone()),
            _ => name.clone(),
        }
    }

    // PUBLIC owns the synonyms types such as XMLTYPE are reached by.
    fn user_type(&self, owner: &str) -> String {
        let name = match owner == "PUBLIC" {
            true => self.name.clone(),
            false => format!("{}.{}", quote(owner), quote(&self.name)),
        };
        match self.reference {
            true => format!("REF {name}"),
            false => name,
        }
    }
}

// VECTOR(3,FLOAT32,DENSE) spells every part, `*` for one left open. DENSE is the storage a declaration leaves out.
fn vector_declaration(info: &str) -> Option<String> {
    let inner = info.strip_prefix("VECTOR(")?.strip_suffix(')')?;
    let mut parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.last() == Some(&"DENSE") {
        parts.pop();
    }
    while parts.last() == Some(&"*") {
        parts.pop();
    }
    Some(match parts.is_empty() {
        true => "VECTOR".to_owned(),
        false => format!("VECTOR({})", parts.join(", ")),
    })
}

fn typed(declaration: &str, kind: ColumnKind, read_form: ReadForm) -> ColumnType {
    let sql = SqlTypeExpr::from_catalog_text(declaration);
    ColumnType {
        name: declaration.to_owned(),
        kind,
        catalog: Some(CatalogType {
            declaration: sql.clone(),
            cast_target: sql,
        }),
        dynamic_storage: false,
        read_form,
    }
}

// What a declaration of a built-in type holds. A type of any other name is one somebody created.
pub(crate) fn column_type(declaration: &str) -> ColumnType {
    let parts = Parts::of(declaration);
    let text = |length| ColumnKind::Text { length };
    let size = parts.number(0).and_then(|size| u32::try_from(size).ok());
    let float = |width| ColumnKind::Float(width);
    let (kind, read_form) = match parts.name.as_str() {
        "NUMBER" | "NUMERIC" | "DECIMAL" | "DEC" => (parts.number_kind(), ReadForm::Native),
        "INTEGER" | "INT" | "SMALLINT" => (number_kind(None, Some(0)), ReadForm::Native),
        "FLOAT" | "REAL" | "DOUBLE PRECISION" => (number_kind(None, None), ReadForm::Native),
        "BINARY_FLOAT" => (float(FloatWidth::F32), ReadForm::Native),
        "BINARY_DOUBLE" => (float(FloatWidth::F64), ReadForm::Native),
        "BOOLEAN" | "BOOL" => (ColumnKind::Bool(BoolStorage::Native), ReadForm::Native),
        "CHAR" | "CHARACTER" | "NCHAR" => (text(TextLength::Fixed(size.unwrap_or(1))), ReadForm::Native),
        "VARCHAR2" | "VARCHAR" | "NVARCHAR2" | "CHAR VARYING" | "CHARACTER VARYING" => (
            text(size.map_or(TextLength::Unbounded, TextLength::Varying)),
            ReadForm::Native,
        ),
        "CLOB" | "NCLOB" | "LONG" | "ROWID" | "UROWID" => (text(TextLength::Unbounded), ReadForm::Native),
        "RAW" => (
            ColumnKind::Bytes {
                length: size.map_or(TextLength::Unbounded, TextLength::Varying),
            },
            ReadForm::Native,
        ),
        "BLOB" | "LONG RAW" => (
            ColumnKind::Bytes {
                length: TextLength::Unbounded,
            },
            ReadForm::Native,
        ),
        "BFILE" => (ColumnKind::Other, ReadForm::Native),
        "DATE" => (timestamp(Some(0), TemporalZone::Naive), ReadForm::Native),
        "TIMESTAMP" => (timestamp(parts.fraction(), TemporalZone::Naive), ReadForm::Native),
        // A value stored in a region reads as text, since no offset says which region it is.
        "TIMESTAMP WITH TIME ZONE" => (timestamp(parts.fraction(), TemporalZone::Offset), ReadForm::ServerText),
        "TIMESTAMP WITH LOCAL TIME ZONE" => (timestamp(parts.fraction(), TemporalZone::Offset), ReadForm::Native),
        "INTERVAL YEAR TO MONTH" => (ColumnKind::Interval(IntervalText::YearToMonth), ReadForm::Native),
        "INTERVAL DAY TO SECOND" => (ColumnKind::Interval(IntervalText::DayToSecond), ReadForm::Native),
        "JSON" => (ColumnKind::Json { binary: true }, ReadForm::Native),
        "XMLTYPE" => (ColumnKind::Xml, ReadForm::ServerText),
        "SDO_GEOMETRY" => (ColumnKind::Spatial, ReadForm::Native),
        "VECTOR" => (
            ColumnKind::Array {
                element: Box::new(float(FloatWidth::F64)),
            },
            ReadForm::Native,
        ),
        _ => (ColumnKind::Composite, ReadForm::Native),
    };
    typed(declaration.trim(), kind, read_form)
}

fn timestamp(fractional_digits: Option<u8>, zone: TemporalZone) -> ColumnKind {
    ColumnKind::Timestamp {
        fractional_digits,
        zone,
    }
}

// A type's words in upper case, and what each pair of parentheses held.
struct Parts {
    name: String,
    arguments: Vec<String>,
}

impl Parts {
    fn of(declaration: &str) -> Self {
        let (mut words, mut arguments) = (String::new(), Vec::new());
        let mut rest = declaration;
        while let Some((before, after)) = rest.split_once('(') {
            let (inside, after) = after.split_once(')').unwrap_or((after, ""));
            words.push_str(before);
            words.push(' ');
            arguments.extend(inside.split(',').map(|part| part.trim().to_owned()));
            rest = after;
        }
        words.push_str(rest);
        Self {
            name: words
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_uppercase(),
            arguments,
        }
    }

    // `10 CHAR` counts ten.
    fn number(&self, index: usize) -> Option<i32> {
        self.arguments.get(index)?.split_whitespace().next()?.parse().ok()
    }

    fn fraction(&self) -> Option<u8> {
        match self.number(0) {
            Some(digits) => u8::try_from(digits).ok(),
            None => Some(6),
        }
    }

    fn number_kind(&self) -> ColumnKind {
        let precision = self.number(0).and_then(|digits| u32::try_from(digits).ok());
        let scale = match self.arguments.len() {
            0 => None,
            1 => Some(0),
            _ => self.number(1),
        };
        number_kind(precision, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(name: &str) -> TypeFacts {
        TypeFacts {
            name: name.to_owned(),
            table_owner: "SHOP".to_owned(),
            ..TypeFacts::default()
        }
    }

    #[test]
    fn a_type_is_spelled_as_a_create_table_takes_it_back() {
        let text = |characters| TypeFacts {
            length: Some(40),
            char_length: Some(10),
            counts_characters: characters,
            ..facts("VARCHAR2")
        };
        let number = |precision, scale| TypeFacts {
            precision,
            scale,
            ..facts("NUMBER")
        };

        assert_eq!(text(true).declaration(), "VARCHAR2(10 CHAR)");
        assert_eq!(text(false).declaration(), "VARCHAR2(40 BYTE)");
        assert_eq!(number(None, None).declaration(), "NUMBER");
        assert_eq!(number(None, Some(0)).declaration(), "NUMBER(*,0)");
        assert_eq!(number(Some(5), Some(-2)).declaration(), "NUMBER(5,-2)");
        assert_eq!(number(Some(10), Some(0)).declaration(), "NUMBER(10)");
        assert_eq!(
            facts("TIMESTAMP(6) WITH TIME ZONE").declaration(),
            "TIMESTAMP(6) WITH TIME ZONE"
        );
    }

    #[test]
    fn a_vector_leaves_out_what_was_left_open() {
        let vector = |info: &str| TypeFacts {
            vector_info: Some(info.to_owned()),
            ..facts("VECTOR")
        };

        assert_eq!(vector("VECTOR(3,FLOAT32,DENSE)").declaration(), "VECTOR(3, FLOAT32)");
        assert_eq!(vector("VECTOR(*,*,DENSE)").declaration(), "VECTOR");
        assert_eq!(vector("VECTOR(3,*,SPARSE)").declaration(), "VECTOR(3, *, SPARSE)");
    }

    #[test]
    fn a_created_type_is_named_by_its_owner() {
        let owned = |owner: &str, name: &str, reference| TypeFacts {
            owner: Some(owner.to_owned()),
            reference,
            ..facts(name)
        };

        assert_eq!(owned("PUBLIC", "XMLTYPE", false).declaration(), "XMLTYPE");
        assert_eq!(owned("PUBLIC", "XMLTYPE", false).column_type().kind, ColumnKind::Xml);
        assert_eq!(owned("SHOP", "point", false).declaration(), "\"SHOP\".\"point\"");
        assert_eq!(owned("SHOP", "POINT", true).declaration(), "REF \"SHOP\".\"POINT\"");
        assert_eq!(owned("SHOP", "DATE", false).column_type().kind, ColumnKind::Composite);
        assert_eq!(
            owned("MDSYS", "SDO_GEOMETRY", false).column_type().kind,
            ColumnKind::Spatial
        );
    }

    #[test]
    fn a_declaration_says_what_the_column_holds() {
        assert_eq!(column_type("number(10)").kind, number_kind(Some(10), Some(0)));
        assert_eq!(column_type("NUMBER(*,2)").kind, number_kind(None, Some(2)));
        assert_eq!(column_type("NUMBER").kind, number_kind(None, None));
        assert_eq!(
            column_type("TIMESTAMP(3) WITH LOCAL TIME ZONE").kind,
            timestamp(Some(3), TemporalZone::Offset)
        );
        assert_eq!(
            column_type("INTERVAL DAY(3) TO SECOND(9)").kind,
            ColumnKind::Interval(IntervalText::DayToSecond)
        );
        assert_eq!(
            column_type("INTERVAL YEAR(4) TO MONTH").kind,
            ColumnKind::Interval(IntervalText::YearToMonth)
        );
        assert_eq!(column_type("DATE").kind, timestamp(Some(0), TemporalZone::Naive));
        assert_eq!(
            column_type("VARCHAR2(10 CHAR)").kind,
            ColumnKind::Text {
                length: TextLength::Varying(10)
            }
        );
        assert_eq!(column_type("\"SHOP\".\"POINT\"").kind, ColumnKind::Composite);
    }
}
