use std::collections::HashSet;

use chrono::NaiveDate;

use crate::column::{ColumnDefault, ColumnInfo, ColumnKind};
use crate::ddl::{BuildDdlError, DdlDialect, DdlPlan, DraftColumn, DraftType, TableDraft};
use crate::dialect::SqlDialect;
use crate::meta::TableRef;

use super::{CsvImportOptions, CsvRowError, CsvSheet, ImportColumn, ImportPlan, plan_import, row_to_cells};

/// How many sample rows inference inspects per column so large files stay fast.
pub const MAX_INFER_ROWS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InferredKind {
    Text,
    Integer,
    Decimal,
    Boolean,
    Date,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTableColumnSpec {
    /// Index of the source field in the CSV file.
    pub field: usize,
    pub name: String,
    /// SQL type text parsed through the dialect (for example `INTEGER` or `TEXT`).
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
}

/// What a new-table import writes: DDL to create the table, then row inserts.
#[derive(Debug, Clone, PartialEq)]
pub struct NewTableImportPlan {
    pub ddl: DdlPlan,
    pub rows: Option<ImportPlan>,
}

#[derive(Debug, thiserror::Error)]
pub enum NewTableImportError {
    #[error("no columns were selected for the new table")]
    NoColumns,
    #[error(transparent)]
    Ddl(#[from] BuildDdlError),
    #[error("row {line}, column {column}: {reason}")]
    Row {
        line: usize,
        column: String,
        text: String,
        reason: String,
    },
    #[error("{code}: {message}")]
    Sql { code: &'static str, message: String },
}

/// Infers a column kind from up to `MAX_INFER_ROWS` non-empty values.
/// Any mixed or unrecognised value falls back to `Text` so imports do not fail needlessly.
pub fn infer_column_kind<'a>(values: impl IntoIterator<Item = &'a str>, null_marker: &str) -> InferredKind {
    let mut seen: Option<InferredKind> = None;
    let mut count = 0usize;
    for raw in values {
        if count >= MAX_INFER_ROWS {
            break;
        }
        let value = raw.trim();
        if value.is_empty() || value == null_marker {
            continue;
        }
        count += 1;
        let kind = classify_value(value);
        seen = match seen {
            None => Some(kind),
            Some(prev) if prev == kind => Some(prev),
            Some(InferredKind::Integer) if kind == InferredKind::Decimal => Some(InferredKind::Decimal),
            Some(InferredKind::Decimal) if kind == InferredKind::Integer => Some(InferredKind::Decimal),
            Some(_) => return InferredKind::Text,
        };
    }
    seen.unwrap_or(InferredKind::Text)
}

fn classify_value(value: &str) -> InferredKind {
    if matches!(value.to_ascii_lowercase().as_str(), "true" | "false") {
        return InferredKind::Boolean;
    }
    // Preserve leading-zero identifiers such as ZIP codes or IDs as text.
    if is_integer_literal(value) {
        return InferredKind::Integer;
    }
    if is_decimal_literal(value) {
        return InferredKind::Decimal;
    }
    if value.len() == 10 && NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok() {
        return InferredKind::Date;
    }
    InferredKind::Text
}

fn is_integer_literal(value: &str) -> bool {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return false;
    }
    value.parse::<i64>().is_ok()
}

fn is_decimal_literal(value: &str) -> bool {
    let body = value.strip_prefix(['+', '-']).unwrap_or(value);
    let Some((whole, frac)) = body.split_once('.') else {
        return false;
    };
    if whole.is_empty() || frac.is_empty() {
        return false;
    }
    if whole.len() > 1 && whole.starts_with('0') {
        return false;
    }
    whole.bytes().all(|byte| byte.is_ascii_digit()) && frac.bytes().all(|byte| byte.is_ascii_digit())
}

/// Picks a dialect-native SQL type string matching `kind` from `ddl.type_suggestions()`.
pub fn suggest_sql_type(ddl: &dyn DdlDialect, kind: InferredKind) -> &'static str {
    let dialect = ddl.sql_dialect();
    let suggestions = ddl.type_suggestions();
    let matches_kind = |candidate: &ColumnKind| match kind {
        InferredKind::Integer => matches!(candidate, ColumnKind::Integer(_)),
        InferredKind::Decimal => matches!(candidate, ColumnKind::Decimal { .. } | ColumnKind::Float(_)),
        InferredKind::Boolean => matches!(candidate, ColumnKind::Bool(_)),
        InferredKind::Date => matches!(candidate, ColumnKind::Date),
        InferredKind::Text => matches!(candidate, ColumnKind::Text { .. }),
    };

    for suggestion in suggestions {
        if let Ok(parsed) = dialect.parse_type(suggestion)
            && matches_kind(&parsed.kind)
        {
            return suggestion;
        }
    }
    if kind != InferredKind::Text {
        for suggestion in suggestions {
            if let Ok(parsed) = dialect.parse_type(suggestion)
                && matches!(parsed.kind, ColumnKind::Text { .. })
            {
                return suggestion;
            }
        }
    }
    ddl.default_column_type()
}

/// Builds clean, unique column proposals from a CSV preview and the target dialect.
pub fn propose_columns(sheet: &CsvSheet, null_marker: &str, ddl: &dyn DdlDialect) -> Vec<NewTableColumnSpec> {
    let width = sheet
        .headers
        .len()
        .max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0));
    let mut used = HashSet::new();
    (0..width)
        .map(|field| {
            let raw_name = sheet
                .headers
                .get(field)
                .map(|header| header.trim())
                .filter(|header| !header.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("column_{}", field + 1));
            let name = unique_name(&raw_name, &mut used);
            let kind = infer_column_kind(
                sheet.rows.iter().filter_map(|row| row.get(field).map(String::as_str)),
                null_marker,
            );
            let has_empty = sheet.rows.iter().any(|row| {
                row.get(field)
                    .is_none_or(|value| value.trim().is_empty() || value == null_marker)
            });
            NewTableColumnSpec {
                field,
                name,
                type_name: suggest_sql_type(ddl, kind).to_owned(),
                nullable: has_empty || sheet.rows.is_empty(),
                primary_key: false,
            }
        })
        .collect()
}

fn unique_name(base: &str, used: &mut HashSet<String>) -> String {
    let lowered = base.to_ascii_lowercase();
    if used.insert(lowered) {
        return base.to_owned();
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}_{suffix}");
        if used.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Plans `CREATE TABLE` and row `INSERT` batches for a new table from parsed CSV records.
pub fn plan_new_table_import(
    ddl: &dyn DdlDialect,
    dialect: &dyn SqlDialect,
    table: &TableRef,
    specs: &[NewTableColumnSpec],
    sheet: &CsvSheet,
    options: &CsvImportOptions,
) -> Result<NewTableImportPlan, NewTableImportError> {
    if specs.is_empty() {
        return Err(NewTableImportError::NoColumns);
    }

    let mut draft = TableDraft::new(table.clone());
    let mut import_columns = Vec::with_capacity(specs.len());
    let mut mapping = Vec::with_capacity(specs.len());

    for spec in specs {
        let name = spec.name.trim();
        let draft_type = DraftType::Typed(spec.type_name.trim().to_owned());
        let resolved = draft_type.resolve(dialect, name)?;
        let mut column = DraftColumn::new(name.to_owned(), draft_type);
        column.nullable = spec.nullable && !spec.primary_key;
        column.primary_key = spec.primary_key;
        if spec.primary_key {
            draft.key_order.push(name.to_owned());
        }
        draft.columns.push(column);

        import_columns.push(ImportColumn {
            info: ColumnInfo {
                name: name.to_owned(),
                column_type: resolved.column_type,
                nullable: spec.nullable && !spec.primary_key,
                primary_key: spec.primary_key,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment: None,
            },
            server_filled: false,
        });
        mapping.push(Some(spec.field));
    }

    let ddl_plan = ddl.plan_create_table(&draft)?;
    if sheet.rows.is_empty() {
        return Ok(NewTableImportPlan {
            ddl: ddl_plan,
            rows: None,
        });
    }

    let first_line = if options.has_header { 2 } else { 1 };
    let mut rows = Vec::with_capacity(sheet.rows.len());
    for (index, row) in sheet.rows.iter().enumerate() {
        match row_to_cells(row, &mapping, &import_columns, options, first_line + index, dialect) {
            Ok(cells) => rows.push(cells),
            Err(CsvRowError {
                line,
                column,
                text,
                reason,
            }) => {
                return Err(NewTableImportError::Row {
                    line,
                    column,
                    text,
                    reason: reason.code().to_owned(),
                });
            }
        }
    }

    let import_plan = plan_import(dialect, table, &import_columns, rows).map_err(|error| NewTableImportError::Sql {
        code: error.code(),
        message: error.to_string(),
    })?;

    Ok(NewTableImportPlan {
        ddl: ddl_plan,
        rows: Some(import_plan),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_scalar_kinds_and_falls_back_to_text_on_mixed_values() {
        assert_eq!(infer_column_kind(["1", "42", "-7", ""], ""), InferredKind::Integer);
        assert_eq!(infer_column_kind(["1", "2.5", "3"], ""), InferredKind::Decimal);
        assert_eq!(infer_column_kind(["true", "FALSE", ""], ""), InferredKind::Boolean);
        assert_eq!(infer_column_kind(["2027-01-02", "2026-12-31"], ""), InferredKind::Date);
        assert_eq!(infer_column_kind(["02139", "10001"], ""), InferredKind::Text);
        assert_eq!(infer_column_kind(["42", "hello"], ""), InferredKind::Text);
        assert_eq!(infer_column_kind(["", "NULL"], "NULL"), InferredKind::Text);
    }

    #[test]
    fn unique_name_deduplicates_case_insensitively() {
        let mut used = HashSet::new();
        assert_eq!(unique_name("id", &mut used), "id");
        assert_eq!(unique_name("ID", &mut used), "ID_2");
        assert_eq!(unique_name("id", &mut used), "id_3");
    }
}
