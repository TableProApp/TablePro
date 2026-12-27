use std::borrow::Cow;

use tablepro_core::column::{ColumnDefault, ColumnType, SqlExpression};
use tablepro_core::ddl::ddl_sql;
use tablepro_core::ddl::{
    BuildDdlError, CollationName, ColumnAttributes, ColumnVisibility, DdlOperation, DraftColumn, IdentitySeed,
    IdentityStyle, RefusalReason,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;

use crate::dialect::{OracleDialect, quote, string_literal};
use crate::fragment::{one_default, one_expression};

const FIRST_WITH_NEWER_COLUMNS: u32 = 12;
const FIRST_WITH_ON_NULL_FOR_UPDATE: u32 = 23;

pub(super) fn column_definition(dialect: &OracleDialect, column: &DraftColumn) -> Result<String, BuildDdlError> {
    let resolved = column.column_type.resolve(dialect, &column.name)?;
    let attributes = column.original.as_ref().map(|original| &original.attributes);
    let older = dialect.major_version() < FIRST_WITH_NEWER_COLUMNS;
    let refused = |operation| BuildDdlError::Refused {
        column: column.name.clone(),
        operation,
        reason: RefusalReason::EngineUnsupported,
    };
    let mut parts = vec![quote(&column.name), type_sql(dialect, &column.name, &resolved.sql)?];
    if let Some(collation) = attributes.and_then(|attributes| attributes.collation.as_ref()) {
        if older {
            return Err(refused(DdlOperation::AlterColumnCollation));
        }
        parts.push(collate_sql(&column.name, collation)?);
    }
    if attributes.is_some_and(|attributes| attributes.visibility == ColumnVisibility::Invisible) {
        if older {
            return Err(refused(DdlOperation::AddColumn));
        }
        parts.push("INVISIBLE".to_owned());
    }
    let default = default_sql(dialect, &column.name, &column.default, &resolved.column_type)?;
    if let Some(generated) = attributes.and_then(|attributes| attributes.generated.as_ref()) {
        parts.push(format!(
            "GENERATED ALWAYS AS ({}) VIRTUAL",
            expression_sql(&column.name, &generated.expression)?
        ));
    } else if column.auto_increment {
        if older {
            return Err(BuildDdlError::Unsupported(DdlOperation::AlterAutoIncrement));
        }
        if default.is_some() {
            return Err(BuildDdlError::Refused {
                column: column.name.clone(),
                operation: DdlOperation::ColumnDefault,
                reason: RefusalReason::IdentityColumn,
            });
        }
        // An identity is NOT NULL on its own.
        parts.push(identity(dialect, &column.name, attributes)?);
        return Ok(parts.join(" "));
    } else if let Some(default) = default {
        let keyword = default_keyword(dialect, &column.name, attributes)?;
        parts.push(format!("{keyword} {default}"));
    }
    if !column.nullable {
        parts.push("NOT NULL".to_owned());
    }
    Ok(parts.join(" "))
}

// A copy's columns come from another server, which can say anything of them.
pub(crate) fn type_sql(dialect: &OracleDialect, column: &str, declared: &str) -> Result<String, BuildDdlError> {
    match dialect.parse_type(declared) {
        Ok(_) => Ok(declared.to_owned()),
        Err(error) => Err(BuildDdlError::InvalidType {
            column: column.to_owned(),
            error,
        }),
    }
}

// Every collation is a word, which goes in as it is.
pub(crate) fn collate_sql(column: &str, collation: &CollationName) -> Result<String, BuildDdlError> {
    let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
    match collation.name.chars().all(is_word) {
        true => Ok(format!("COLLATE {}", collation.name)),
        false => Err(unreadable(column, DdlOperation::AlterColumnCollation)),
    }
}

pub(crate) fn expression_sql<'a>(column: &str, expression: &'a SqlExpression) -> Result<Cow<'a, str>, BuildDdlError> {
    one_expression(expression.as_sql()).ok_or_else(|| unreadable(column, DdlOperation::GeneratedColumn))
}

fn unreadable(column: &str, operation: DdlOperation) -> BuildDdlError {
    BuildDdlError::Refused {
        column: column.to_owned(),
        operation,
        reason: RefusalReason::UnreadableDefinition,
    }
}

pub(crate) fn default_sql(
    dialect: &OracleDialect,
    column: &str,
    default: &ColumnDefault,
    column_type: &ColumnType,
) -> Result<Option<String>, BuildDdlError> {
    match default {
        ColumnDefault::Expression(expression) => match one_default(expression.as_sql()) {
            Some(sql) => Ok(Some(sql.into_owned())),
            None => Err(unreadable(column, DdlOperation::ColumnDefault)),
        },
        _ => ddl_sql::default_sql(dialect, column, default, column_type),
    }
}

// The one attribute the catalogue leaves unmodeled is the clause itself, DEFAULT ON NULL.
pub(super) fn default_keyword<'a>(
    dialect: &OracleDialect,
    column: &str,
    attributes: Option<&'a ColumnAttributes>,
) -> Result<&'a str, BuildDdlError> {
    let Some(clause) = attributes.and_then(|attributes| attributes.unmodeled.first()) else {
        return Ok("DEFAULT");
    };
    let first_with_it = match clause.name.ends_with("UPDATE") {
        true => FIRST_WITH_ON_NULL_FOR_UPDATE,
        false => FIRST_WITH_NEWER_COLUMNS,
    };
    if dialect.major_version() < first_with_it {
        return Err(BuildDdlError::Refused {
            column: column.to_owned(),
            operation: DdlOperation::ColumnDefault,
            reason: RefusalReason::EngineUnsupported,
        });
    }
    Ok(&clause.name)
}

fn identity(
    dialect: &OracleDialect,
    column: &str,
    attributes: Option<&ColumnAttributes>,
) -> Result<String, BuildDdlError> {
    let kind = match attributes.map(|attributes| attributes.identity) {
        Some(IdentityStyle::GeneratedAlways) => "ALWAYS".to_owned(),
        Some(IdentityStyle::GeneratedByDefault) => format!("BY {}", default_keyword(dialect, column, attributes)?),
        _ => "BY DEFAULT ON NULL".to_owned(),
    };
    let options = attributes
        .and_then(|attributes| attributes.identity_seed.as_ref())
        .and_then(sequence_options)
        .unwrap_or_default();
    Ok(format!("GENERATED {kind} AS IDENTITY{options}"))
}

// Counting up stops at 1 and counting down at -1 unless told otherwise, so a start outside that needs its own limit.
fn sequence_options(seed: &IdentitySeed) -> Option<String> {
    let (start, step) = (seed.seed(), seed.increment());
    let limit = match (step.starts_with('-'), start.starts_with('-')) {
        (true, false) => format!(" MAXVALUE {start}"),
        (false, true) => format!(" MINVALUE {start}"),
        (false, false) if start == "0" => " MINVALUE 0".to_owned(),
        _ => String::new(),
    };
    let plain = (start, step) == ("1", "1");
    (!plain).then(|| format!(" (START WITH {start} INCREMENT BY {step}{limit})"))
}

pub(super) fn column_comment(dialect: &OracleDialect, table: &TableRef, column: &DraftColumn) -> String {
    format!(
        "COMMENT ON COLUMN {}.{} IS {}",
        dialect.qualify(table),
        quote(&column.name),
        string_literal(column.comment_text().unwrap_or_default())
    )
}
