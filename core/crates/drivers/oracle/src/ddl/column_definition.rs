use tablepro_core::ddl::ddl_sql::default_sql;
use tablepro_core::ddl::{
    BuildDdlError, ColumnAttributes, ColumnVisibility, DdlOperation, DraftColumn, IdentitySeed, IdentityStyle,
    RefusalReason,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;

use crate::dialect::{OracleDialect, quote, string_literal};

const FIRST_WITH_NEWER_COLUMNS: u32 = 12;

pub(super) fn column_definition(dialect: &OracleDialect, column: &DraftColumn) -> Result<String, BuildDdlError> {
    let resolved = column.column_type.resolve(dialect, &column.name)?;
    let attributes = column.original.as_ref().map(|original| &original.attributes);
    let older = dialect.major_version() < FIRST_WITH_NEWER_COLUMNS;
    let refused = |operation| BuildDdlError::Refused {
        column: column.name.clone(),
        operation,
        reason: RefusalReason::EngineUnsupported,
    };
    let mut parts = vec![quote(&column.name), resolved.sql.clone()];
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
            generated.expression.as_sql()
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
        parts.push(identity(attributes));
        return Ok(parts.join(" "));
    } else if let Some(default) = default {
        let keyword = default_keyword(attributes);
        if older && keyword != "DEFAULT" {
            return Err(refused(DdlOperation::ColumnDefault));
        }
        parts.push(format!("{keyword} {default}"));
    }
    if !column.nullable {
        parts.push("NOT NULL".to_owned());
    }
    Ok(parts.join(" "))
}

// The one attribute the catalogue leaves unmodeled is the clause itself, DEFAULT ON NULL.
pub(super) fn default_keyword(attributes: Option<&ColumnAttributes>) -> &str {
    attributes
        .and_then(|attributes| attributes.unmodeled.first())
        .map_or("DEFAULT", |attribute| attribute.name.as_str())
}

fn identity(attributes: Option<&ColumnAttributes>) -> String {
    let kind = match attributes.map(|attributes| attributes.identity) {
        Some(IdentityStyle::GeneratedAlways) => "ALWAYS".to_owned(),
        Some(IdentityStyle::GeneratedByDefault) => format!("BY {}", default_keyword(attributes)),
        _ => "BY DEFAULT ON NULL".to_owned(),
    };
    let options = attributes
        .and_then(|attributes| attributes.identity_seed.as_ref())
        .and_then(sequence_options)
        .unwrap_or_default();
    format!("GENERATED {kind} AS IDENTITY{options}")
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
