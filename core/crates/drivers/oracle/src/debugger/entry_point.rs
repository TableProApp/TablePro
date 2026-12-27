use tablepro_core::debug::{DebugEntryPoint, DebugParameter, DebugParameterMode, DebugResultValue};

use super::unit::{Entry, escape, quoted};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EntryPoint {
    pub(super) entry: Entry,
    pub(super) parameters: Vec<Parameter>,
    pub(super) result: Option<Parameter>,
}

impl EntryPoint {
    pub(super) fn signature(&self) -> String {
        let list: Vec<String> = self
            .parameters
            .iter()
            .map(|parameter| format!("{} {}", parameter.name, parameter.shown_type()))
            .collect();
        let call = match list.is_empty() {
            true => self.entry.subprogram.clone(),
            false => format!("{}({})", self.entry.subprogram, list.join(", ")),
        };
        match &self.result {
            Some(result) => format!("{call} RETURN {}", result.shown_type()),
            None => call,
        }
    }

    // Holds what a person was asked for too, so a routine that was replaced since does not answer to it.
    pub(super) fn identity(&self) -> String {
        let parameters: Vec<String> = self.parameters.iter().map(Parameter::shape).collect();
        let result = self.result.as_ref().map(Parameter::shape).unwrap_or_default();
        format!(
            "{}/{}",
            self.entry.identity(),
            escape(&format!("{}:{result}", parameters.join(",")))
        )
    }

    // The entry an identity names, whatever its signature is now.
    pub(super) fn named_by(identity: &str) -> Option<Entry> {
        Entry::from_identity(identity.rsplit_once('/')?.0)
    }

    // What the routine handed back, by name, with the types it was declared with.
    pub(super) fn results(&self, outputs: Vec<(String, Option<String>)>) -> Vec<DebugResultValue> {
        let result = self.result.iter().map(|result| (&self.entry.subprogram, result));
        let parameters = self.parameters.iter().map(|parameter| (&parameter.name, parameter));
        let described: Vec<_> = result.chain(parameters).collect();
        outputs
            .into_iter()
            .map(|(name, value)| DebugResultValue {
                type_name: described
                    .iter()
                    .find(|(described, _)| **described == name)
                    .map(|(_, parameter)| parameter.shown_type())
                    .unwrap_or_default(),
                name,
                value,
            })
            .collect()
    }

    pub(super) fn described(&self) -> DebugEntryPoint {
        DebugEntryPoint {
            identity: self.identity(),
            signature: self.signature(),
            parameters: self
                .parameters
                .iter()
                .map(|parameter| DebugParameter {
                    name: parameter.name.clone(),
                    type_name: parameter.shown_type(),
                    mode: parameter.mode,
                    has_default: parameter.has_default,
                })
                .collect(),
        }
    }
}

// A parameter as ALL_ARGUMENTS describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Parameter {
    pub(super) name: String,
    pub(super) data_type: String,
    pub(super) mode: DebugParameterMode,
    pub(super) has_default: bool,
    pub(super) type_owner: Option<String>,
    pub(super) type_name: Option<String>,
    pub(super) type_subname: Option<String>,
    pub(super) pls_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scalar {
    Text,
    NationalText,
    Integer,
    Number,
    BinaryFloat,
    BinaryDouble,
    Date,
    Timestamp,
    TimestampWithZone,
    TimestampWithLocalZone,
    YearsToMonths,
    DaysToSeconds,
    Raw,
    Clob,
    NationalClob,
    Blob,
    RowId,
    BFile,
    Boolean,
}

impl Parameter {
    fn shape(&self) -> String {
        let default = if self.has_default { " DEFAULT" } else { "" };
        let (name, declared) = (quoted(&self.name), self.shown_type());
        format!("{name} {:?} {} {declared}{default}", self.mode, self.data_type)
    }

    pub(super) fn shown_type(&self) -> String {
        if let Some(pls_type) = &self.pls_type {
            return pls_type.clone();
        }
        match self.type_path() {
            Some(path) => path.join("."),
            None => self.data_type.clone(),
        }
    }

    fn type_path(&self) -> Option<Vec<&str>> {
        self.type_name.as_ref()?;
        let parts = [&self.type_owner, &self.type_name, &self.type_subname];
        Some(parts.into_iter().flatten().map(String::as_str).collect())
    }

    fn scalar(&self) -> Option<Scalar> {
        Some(match self.data_type.to_uppercase().as_str() {
            "VARCHAR2" | "VARCHAR" | "CHAR" | "LONG" | "STRING" => Scalar::Text,
            "NVARCHAR2" | "NCHAR" => Scalar::NationalText,
            "NUMBER"
            | "FLOAT"
            | "INTEGER"
            | "BINARY_INTEGER"
            | "PLS_INTEGER"
            | "BINARY_FLOAT"
            | "BINARY_DOUBLE"
            | "PL/SQL PLS INTEGER"
            | "PL/SQL BINARY INTEGER"
            | "NATURAL"
            | "NATURALN"
            | "POSITIVE"
            | "POSITIVEN"
            | "SIMPLE_INTEGER" => self.number(),
            "DATE" => Scalar::Date,
            "TIMESTAMP" => Scalar::Timestamp,
            "TIMESTAMP WITH TIME ZONE" => Scalar::TimestampWithZone,
            "TIMESTAMP WITH LOCAL TIME ZONE" => Scalar::TimestampWithLocalZone,
            "INTERVAL YEAR TO MONTH" => Scalar::YearsToMonths,
            "INTERVAL DAY TO SECOND" => Scalar::DaysToSeconds,
            "RAW" | "LONG RAW" => Scalar::Raw,
            "CLOB" => Scalar::Clob,
            "NCLOB" => Scalar::NationalClob,
            "BLOB" => Scalar::Blob,
            "ROWID" | "UROWID" => Scalar::RowId,
            "BFILE" => Scalar::BFile,
            "PL/SQL BOOLEAN" | "BOOLEAN" => Scalar::Boolean,
            _ => return None,
        })
    }

    // An integer subtype that refuses NULL or has a range cannot be declared bare. PLS_INTEGER holds them all.
    fn number(&self) -> Scalar {
        let named = self.pls_type.as_ref().unwrap_or(&self.data_type).to_uppercase();
        match named.as_str() {
            "BINARY_FLOAT" => Scalar::BinaryFloat,
            "BINARY_DOUBLE" => Scalar::BinaryDouble,
            "PLS_INTEGER"
            | "BINARY_INTEGER"
            | "PL/SQL PLS INTEGER"
            | "PL/SQL BINARY INTEGER"
            | "NATURAL"
            | "NATURALN"
            | "POSITIVE"
            | "POSITIVEN"
            | "SIMPLE_INTEGER"
            | "SIGNTYPE" => Scalar::Integer,
            _ => Scalar::Number,
        }
    }

    // The type of a local that holds the argument. None when no local of it can be declared.
    pub(super) fn declaration(&self) -> Option<String> {
        if let Some(scalar) = self.scalar() {
            return Some(scalar.declaration().to_owned());
        }
        if self.data_type.eq_ignore_ascii_case("REF CURSOR") {
            return Some("SYS_REFCURSOR".to_owned());
        }
        let path: Vec<String> = self.type_path()?.into_iter().map(quoted).collect();
        Some(path.join("."))
    }

    // The text to bind for what a person typed. None when the server would make NULL of it without a word.
    pub(super) fn bound(&self, text: &str) -> Option<String> {
        if self.scalar() != Some(Scalar::Boolean) || text.is_empty() {
            return Some(text.to_owned());
        }
        let is_true = match text.trim().to_ascii_uppercase().as_str() {
            "TRUE" | "1" => true,
            "FALSE" | "0" => false,
            _ => return None,
        };
        Some(if is_true { "TRUE" } else { "FALSE" }.to_owned())
    }

    // The bound text, converted in the session's own formats. None when text cannot become this type.
    pub(super) fn value_of(&self, bind: &str) -> Option<String> {
        self.scalar()?.value_of(bind)
    }

    // The call that writes the value into the payload. None for one without a text.
    pub(super) fn put(&self, variable: &str) -> Option<String> {
        self.scalar()?.put(variable)
    }
}

impl Scalar {
    fn declaration(self) -> &'static str {
        match self {
            Self::Text => "VARCHAR2(32767)",
            Self::NationalText => "NVARCHAR2(16383)",
            Self::Integer => "PLS_INTEGER",
            Self::Number => "NUMBER",
            Self::BinaryFloat => "BINARY_FLOAT",
            Self::BinaryDouble => "BINARY_DOUBLE",
            Self::Date => "DATE",
            Self::Timestamp => "TIMESTAMP(9)",
            Self::TimestampWithZone => "TIMESTAMP(9) WITH TIME ZONE",
            Self::TimestampWithLocalZone => "TIMESTAMP(9) WITH LOCAL TIME ZONE",
            Self::YearsToMonths => "INTERVAL YEAR(9) TO MONTH",
            Self::DaysToSeconds => "INTERVAL DAY(9) TO SECOND(9)",
            Self::Raw => "RAW(32767)",
            Self::Clob => "CLOB",
            Self::NationalClob => "NCLOB",
            Self::Blob => "BLOB",
            Self::RowId => "UROWID",
            Self::BFile => "BFILE",
            Self::Boolean => "BOOLEAN",
        }
    }

    fn value_of(self, bind: &str) -> Option<String> {
        let function = match self {
            Self::Text => return Some(bind.to_owned()),
            Self::Boolean => {
                return Some(format!("CASE {bind} WHEN 'TRUE' THEN TRUE WHEN 'FALSE' THEN FALSE END"));
            }
            Self::Blob | Self::BFile => return None,
            Self::NationalText => "TO_NCHAR",
            Self::Integer | Self::Number => "TO_NUMBER",
            Self::BinaryFloat => "TO_BINARY_FLOAT",
            Self::BinaryDouble => "TO_BINARY_DOUBLE",
            Self::Date => "TO_DATE",
            Self::Timestamp | Self::TimestampWithLocalZone => "TO_TIMESTAMP",
            Self::TimestampWithZone => "TO_TIMESTAMP_TZ",
            Self::YearsToMonths => "TO_YMINTERVAL",
            Self::DaysToSeconds => "TO_DSINTERVAL",
            Self::Raw => "HEXTORAW",
            Self::Clob => "TO_CLOB",
            Self::NationalClob => "TO_NCLOB",
            Self::RowId => "CHARTOROWID",
        };
        Some(format!("{function}({bind})"))
    }

    fn put(self, variable: &str) -> Option<String> {
        Some(match self {
            Self::Blob | Self::BFile => return None,
            Self::NationalText => format!("put_national({variable})"),
            Self::Raw => format!("put_raw({variable})"),
            Self::Clob => format!("put_lob({variable})"),
            Self::NationalClob => format!("put_national_lob({variable})"),
            Self::RowId => format!("put(ROWIDTOCHAR({variable}))"),
            Self::Boolean => format!("put(CASE WHEN {variable} THEN 'TRUE' WHEN NOT {variable} THEN 'FALSE' END)"),
            _ => format!("put(TO_CHAR({variable}))"),
        })
    }
}
