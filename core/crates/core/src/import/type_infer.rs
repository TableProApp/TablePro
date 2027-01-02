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
/// Prefers unbounded text and decimal/float types so sample values fit without truncation errors.
pub fn suggest_sql_type(ddl: &dyn DdlDialect, kind: InferredKind) -> &'static str {
    suggest_sql_type_for(ddl, kind, None, None, None)
}

fn suggest_sql_type_for(
    ddl: &dyn DdlDialect,
    kind: InferredKind,
    needs_i64: Option<bool>,
    max_whole: Option<u32>,
    max_frac: Option<u32>,
) -> &'static str {
    let dialect = ddl.sql_dialect();
    let parsed: Vec<(&'static str, ColumnKind)> = ddl
        .type_suggestions()
        .iter()
        .copied()
        .filter_map(|suggestion| dialect.parse_type(suggestion).ok().map(|ty| (suggestion, ty.kind)))
        .collect();
    choose_suggested_type(
        &parsed,
        kind,
        needs_i64.unwrap_or(false),
        max_whole.unwrap_or(0),
        max_frac.unwrap_or(0),
        ddl.default_column_type(),
    )
}

fn choose_suggested_type<'a>(
    suggestions: &[(&'a str, ColumnKind)],
    kind: InferredKind,
    wide_int: bool,
    whole: u32,
    frac: u32,
    default_type: &'a str,
) -> &'a str {
    use crate::column::{IntegerWidth, TextLength};

    let find_first = |predicate: &dyn Fn(&ColumnKind) -> bool| {
        suggestions
            .iter()
            .find(|(_, candidate)| predicate(candidate))
            .map(|(name, _)| *name)
    };

    let chosen = match kind {
        InferredKind::Integer => {
            if wide_int {
                find_first(&|candidate| {
                    matches!(
                        candidate,
                        ColumnKind::Integer(int)
                            if matches!(int.width, IntegerWidth::W64 | IntegerWidth::W128 | IntegerWidth::W256)
                    )
                })
            } else {
                find_first(&|candidate| matches!(candidate, ColumnKind::Integer(_)))
            }
        }
        InferredKind::Decimal => find_first(&|candidate| match candidate {
            ColumnKind::Decimal {
                precision: None,
                scale: None,
            } => true,
            ColumnKind::Decimal {
                precision: Some(p),
                scale: Some(s),
            } => *p >= *s && (*p - *s) >= whole && *s >= frac,
            _ => false,
        })
        .or_else(|| find_first(&|candidate| matches!(candidate, ColumnKind::Float(_)))),
        InferredKind::Boolean => find_first(&|candidate| matches!(candidate, ColumnKind::Bool(_))),
        InferredKind::Date => find_first(&|candidate| matches!(candidate, ColumnKind::Date)),
        InferredKind::Text => None,
    };

    chosen
        .or_else(|| {
            find_first(&|candidate| {
                matches!(
                    candidate,
                    ColumnKind::Text {
                        length: TextLength::Unbounded
                    }
                )
            })
        })
        .or_else(|| find_first(&|candidate| matches!(candidate, ColumnKind::Text { .. })))
        .unwrap_or(default_type)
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
            let mut needs_i64 = false;
            let mut max_whole = 0u32;
            let mut max_frac = 0u32;
            let mut inferred_count = 0usize;
            for row in &sheet.rows {
                let Some(raw) = row.get(field) else { continue };
                let value = raw.trim();
                if value.is_empty() || value == null_marker {
                    continue;
                }
                if inferred_count >= MAX_INFER_ROWS {
                    break;
                }
                inferred_count += 1;
                if is_integer_literal(value) {
                    if value.parse::<i32>().is_err() {
                        needs_i64 = true;
                    }
                    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
                    max_whole = max_whole.max(u32::try_from(digits.len()).unwrap_or(u32::MAX));
                } else if is_decimal_literal(value) {
                    let body = value.strip_prefix(['+', '-']).unwrap_or(value);
                    if let Some((whole, frac)) = body.split_once('.') {
                        max_whole = max_whole.max(u32::try_from(whole.len()).unwrap_or(u32::MAX));
                        max_frac = max_frac.max(u32::try_from(frac.len()).unwrap_or(u32::MAX));
                    }
                }
            }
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
                type_name: suggest_sql_type_for(ddl, kind, Some(needs_i64), Some(max_whole), Some(max_frac)).to_owned(),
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

    #[test]
    fn suggest_sql_type_respects_integer_width_decimal_scale_and_unbounded_text() {
        use crate::column::{IntegerKind, IntegerWidth, TextLength};

        let suggestions = [
            (
                "INT",
                ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W32,
                    signed: true,
                }),
            ),
            (
                "BIGINT",
                ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W64,
                    signed: true,
                }),
            ),
            (
                "DECIMAL(10, 2)",
                ColumnKind::Decimal {
                    precision: Some(10),
                    scale: Some(2),
                },
            ),
            (
                "VARCHAR(255)",
                ColumnKind::Text {
                    length: TextLength::Varying(255),
                },
            ),
            (
                "TEXT",
                ColumnKind::Text {
                    length: TextLength::Unbounded,
                },
            ),
        ];

        assert_eq!(
            choose_suggested_type(&suggestions, InferredKind::Integer, false, 2, 0, "TEXT"),
            "INT"
        );
        assert_eq!(
            choose_suggested_type(&suggestions, InferredKind::Integer, true, 10, 0, "TEXT"),
            "BIGINT"
        );
        assert_eq!(
            choose_suggested_type(&suggestions, InferredKind::Decimal, false, 2, 2, "TEXT"),
            "DECIMAL(10, 2)"
        );
        assert_eq!(
            choose_suggested_type(&suggestions, InferredKind::Decimal, false, 1, 5, "TEXT"),
            "TEXT"
        );
        assert_eq!(
            choose_suggested_type(&suggestions, InferredKind::Text, false, 0, 0, "TEXT"),
            "TEXT"
        );
    }
}
