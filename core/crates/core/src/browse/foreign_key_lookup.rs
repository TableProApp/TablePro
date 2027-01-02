use crate::column::{ColumnInfo, ColumnKind};
use crate::dialect::SqlDialect;
use crate::edit::parse_filter_text;
use crate::filter::{Combinator, FilterOp, FilterRule, FilterSet, FilterValue, build_filter};
use crate::meta::TableRef;
use crate::statement::{Statement, StatementBuilder};

use super::BrowseSqlError;
use super::select_parts::where_clause;

pub const FK_LOOKUP_LIMIT: u64 = 50;

pub const FK_PREFERRED_LABEL_NAMES: &[&str] = &["name", "title", "label", "username", "email", "code", "description"];

#[derive(Debug, Clone, PartialEq)]
pub enum ForeignKeyLookupPlan {
    Query(Statement),
    TermNotSearchable,
}

/// Text columns and untyped SQLite columns accept `LIKE '%term%'` safely.
pub fn supports_pattern_match(column: &ColumnInfo) -> bool {
    matches!(column.column_type.kind, ColumnKind::Text { .. })
        || (matches!(column.column_type.kind, ColumnKind::Other) && column.column_type.name.trim().is_empty())
}

/// Prevents typing a word like `"Big"` into an integer/decimal FK picker.
pub fn accepts_typed_key(term: &str, key: &ColumnInfo) -> bool {
    let trimmed = term.trim();
    if trimmed.is_empty() {
        return false;
    }
    match key.column_type.kind {
        ColumnKind::Integer(_) | ColumnKind::Decimal { .. } | ColumnKind::Money { .. } => {
            parse_filter_text(trimmed, &key.column_type).is_ok()
        }
        _ => true,
    }
}

/// Picks label columns for a foreign key picker, matching macOS `ForeignKeyLabelColumn.resolve`.
pub fn fk_label_columns<'a>(
    columns: &'a [ColumnInfo],
    key_column: &str,
    chosen: Option<&[String]>,
) -> Vec<&'a ColumnInfo> {
    let selectable: Vec<&ColumnInfo> = columns.iter().filter(|column| column.name != key_column).collect();
    if let Some(chosen) = chosen {
        if chosen.is_empty() {
            return Vec::new();
        }
        let picked: Vec<&ColumnInfo> = selectable
            .iter()
            .copied()
            .filter(|column| chosen.iter().any(|name| name == &column.name))
            .collect();
        if !picked.is_empty() {
            return picked;
        }
        // Only the key column was saved and it still exists: keep "no label" rather than falling back.
        if chosen
            .iter()
            .any(|name| columns.iter().any(|column| column.name == *name))
        {
            return Vec::new();
        }
    }

    let candidates: Vec<&ColumnInfo> = selectable
        .into_iter()
        .filter(|column| supports_pattern_match(column))
        .collect();
    for preferred in FK_PREFERRED_LABEL_NAMES {
        if let Some(found) = candidates
            .iter()
            .copied()
            .find(|column| column.name.eq_ignore_ascii_case(preferred))
        {
            return vec![found];
        }
    }
    candidates.into_iter().take(1).collect()
}

pub fn build_fk_lookup(
    dialect: &dyn SqlDialect,
    target: &TableRef,
    key: &ColumnInfo,
    labels: &[&ColumnInfo],
    search_term: &str,
    limit: u64,
) -> Result<ForeignKeyLookupPlan, BrowseSqlError> {
    if crate::document::speaks_shell(dialect) {
        return Err(BrowseSqlError::SortUnsupported);
    }

    let mut selected: Vec<ColumnInfo> = Vec::with_capacity(1 + labels.len());
    selected.push(key.clone());
    for label in labels {
        if !selected.iter().any(|existing| existing.name == label.name) {
            selected.push((*label).clone());
        }
    }

    let names: Vec<String> = selected
        .iter()
        .map(|column| dialect.quote_identifier(&column.name))
        .collect();
    let projection = selected
        .iter()
        .map(|column| dialect.projection(column))
        .collect::<Vec<_>>()
        .join(", ");

    let mut builder = StatementBuilder::new();
    let mut conditions = Vec::new();

    // Nullable UNIQUE keys can sort NULLs first, so always exclude NULL keys.
    let not_null = FilterSet {
        combinator: Combinator::And,
        rules: vec![FilterRule {
            column: key.name.clone(),
            op: FilterOp::IsNotNull,
            value: None,
        }],
        extra_sql: None,
    };
    if build_filter(&mut builder, dialect, &selected, &not_null)? {
        conditions.push(builder.take_fragment());
    }

    let trimmed = search_term.trim();
    if !trimmed.is_empty() {
        let mut search_rules = Vec::new();
        for label in selected.iter().skip(1) {
            if supports_pattern_match(label) && dialect.filter_operators(label).contains(&FilterOp::Contains) {
                search_rules.push(FilterRule {
                    column: label.name.clone(),
                    op: FilterOp::Contains,
                    value: Some(FilterValue::Single(trimmed.to_owned())),
                });
            }
        }
        if supports_pattern_match(key) && dialect.filter_operators(key).contains(&FilterOp::Contains) {
            search_rules.push(FilterRule {
                column: key.name.clone(),
                op: FilterOp::Contains,
                value: Some(FilterValue::Single(trimmed.to_owned())),
            });
        } else if matches!(
            key.column_type.kind,
            ColumnKind::Integer(_) | ColumnKind::Decimal { .. } | ColumnKind::Money { .. } | ColumnKind::Uuid
        ) && dialect.filter_operators(key).contains(&FilterOp::Eq)
            && parse_filter_text(trimmed, &key.column_type).is_ok()
        {
            search_rules.push(FilterRule {
                column: key.name.clone(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Single(trimmed.to_owned())),
            });
        }

        if search_rules.is_empty() {
            return Ok(ForeignKeyLookupPlan::TermNotSearchable);
        }

        let search = FilterSet {
            combinator: Combinator::Or,
            rules: search_rules,
            extra_sql: None,
        };
        if build_filter(&mut builder, dialect, &selected, &search)? {
            conditions.push(builder.take_fragment());
        }
    }

    let order_by = dialect.quote_identifier(&key.name);
    let read = format!(
        "SELECT {projection} FROM {}{}",
        dialect.qualify(target),
        where_clause(&conditions),
    );
    let paged = dialect.page_read(&read, &names, Some(&order_by), limit, 0);
    builder.push_sql(&format!("{paged}{}", dialect.filtered_read_suffix()));
    Ok(ForeignKeyLookupPlan::Query(builder.finish()))
}

#[cfg(test)]
mod tests {
    use crate::column::{ColumnDefault, ColumnType, IntegerKind, IntegerWidth, ReadForm, TextLength};

    use super::*;

    fn column(name: &str, kind: ColumnKind, type_name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType {
                name: type_name.to_owned(),
                kind,
                catalog: None,
                dynamic_storage: false,
                read_form: ReadForm::Native,
            },
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn int_col(name: &str) -> ColumnInfo {
        column(
            name,
            ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: true,
            }),
            "INTEGER",
        )
    }

    fn text_col(name: &str) -> ColumnInfo {
        column(
            name,
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            "TEXT",
        )
    }

    #[test]
    fn label_heuristic_prefers_standard_names_and_honours_explicit_choice() {
        let cols = [
            int_col("id"),
            int_col("sort_order"),
            text_col("notes"),
            text_col("title"),
            text_col("name"),
        ];

        assert_eq!(
            fk_label_columns(&cols, "id", None)
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["name"]
        );
        assert!(fk_label_columns(&cols, "id", Some(&[])).is_empty());
        assert!(fk_label_columns(&cols, "id", Some(&["id".to_owned()])).is_empty());
        assert_eq!(
            fk_label_columns(&cols, "id", Some(&["title".to_owned(), "notes".to_owned()]))
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["notes", "title"]
        );
        assert_eq!(
            fk_label_columns(&cols, "id", Some(&["dropped".to_owned()]))
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["name"]
        );
    }

    #[test]
    fn accepts_typed_key_blocks_non_numeric_words_for_numeric_keys() {
        let id = int_col("id");
        let slug = text_col("slug");

        assert!(accepts_typed_key("42", &id));
        assert!(!accepts_typed_key("Big", &id));
        assert!(!accepts_typed_key("   ", &slug));
        assert!(accepts_typed_key("Big", &slug));
    }

    #[test]
    fn untyped_column_supports_pattern_match_while_int_does_not() {
        let untyped = column("label", ColumnKind::Other, "");
        let mystery = column("kind", ColumnKind::Other, "CUSTOM_ENUM");
        assert!(supports_pattern_match(&untyped));
        assert!(!supports_pattern_match(&mystery));
        assert!(!supports_pattern_match(&int_col("id")));
        assert!(supports_pattern_match(&text_col("name")));
    }
}
