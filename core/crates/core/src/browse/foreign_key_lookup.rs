use crate::column::{ColumnInfo, ColumnKind};
use crate::dialect::SqlDialect;
use crate::edit::parse_filter_text;
use crate::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter, contains_ignoring_case};
use crate::meta::TableRef;
use crate::statement::{Statement, StatementBuilder};
use crate::value::Value;

use super::BrowseSqlError;
use super::select_parts::{projection_list, where_clause};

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

/// The term as a value of the key, or None where the key could not hold
/// it, so a word searched for among the labels is never offered as the
/// value of a number or a UUID.
pub fn typed_key(term: &str, key: &ColumnInfo) -> Option<Value> {
    let trimmed = term.trim();
    if trimmed.is_empty() {
        return None;
    }
    parse_filter_text(trimmed, &key.column_type).ok()
}

// Kinds whose text is checked before it is bound, so a word the key cannot hold never reaches the server.
fn compares_typed_key(key: &ColumnInfo) -> bool {
    matches!(
        key.column_type.kind,
        ColumnKind::Integer(_)
            | ColumnKind::Decimal { .. }
            | ColumnKind::Money { .. }
            | ColumnKind::Uuid
            | ColumnKind::Date
            | ColumnKind::Time { .. }
            | ColumnKind::Timestamp { .. }
            | ColumnKind::Bytes { .. }
    )
}

/// The columns shown beside each key: the chosen ones, else the first
/// likely name, else the first text column. As on the Mac.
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

    let selected = selected_columns(key, labels);
    let mut builder = StatementBuilder::new();
    // A nullable unique key can hold NULL, which no foreign key can point at.
    let mut conditions = vec![key_condition(&mut builder, dialect, key, FilterOp::IsNotNull, None)?];

    let term = search_term.trim();
    if !term.is_empty() {
        let mut matches = Vec::new();
        for column in selected.iter().filter(|column| supports_pattern_match(column)) {
            matches.extend(contains_ignoring_case(&mut builder, dialect, column, term)?);
        }
        if compares_typed_key(key) && equals_term(dialect, key, term) {
            matches.push(key_condition(&mut builder, dialect, key, FilterOp::Eq, Some(term))?);
        }
        if matches.is_empty() {
            return Ok(ForeignKeyLookupPlan::TermNotSearchable);
        }
        conditions.push(matches.join(" OR "));
    }
    let statement = lookup_read(builder, dialect, target, key, &selected, &conditions, limit)?;
    Ok(ForeignKeyLookupPlan::Query(statement))
}

/// The rows whose key is the term, which a page of the search can end
/// before. None where the key is not compared with what was typed.
pub fn build_fk_key_lookup(
    dialect: &dyn SqlDialect,
    target: &TableRef,
    key: &ColumnInfo,
    labels: &[&ColumnInfo],
    search_term: &str,
    limit: u64,
) -> Result<Option<Statement>, BrowseSqlError> {
    let term = search_term.trim();
    if crate::document::speaks_shell(dialect)
        || !(compares_typed_key(key) || supports_pattern_match(key))
        || !equals_term(dialect, key, term)
    {
        return Ok(None);
    }
    let selected = selected_columns(key, labels);
    let mut builder = StatementBuilder::new();
    let conditions = [key_condition(&mut builder, dialect, key, FilterOp::Eq, Some(term))?];
    lookup_read(builder, dialect, target, key, &selected, &conditions, limit).map(Some)
}

fn equals_term(dialect: &dyn SqlDialect, key: &ColumnInfo, term: &str) -> bool {
    typed_key(term, key).is_some() && dialect.filter_operators(key).contains(&FilterOp::Eq)
}

// The key first, then each label once.
fn selected_columns(key: &ColumnInfo, labels: &[&ColumnInfo]) -> Vec<ColumnInfo> {
    let mut selected: Vec<ColumnInfo> = Vec::with_capacity(1 + labels.len());
    selected.push(key.clone());
    for label in labels {
        if !selected.iter().any(|existing| existing.name == label.name) {
            selected.push((*label).clone());
        }
    }
    selected
}

fn lookup_read(
    mut builder: StatementBuilder,
    dialect: &dyn SqlDialect,
    target: &TableRef,
    key: &ColumnInfo,
    selected: &[ColumnInfo],
    conditions: &[String],
    limit: u64,
) -> Result<Statement, BrowseSqlError> {
    let names: Vec<String> = selected
        .iter()
        .map(|column| dialect.quote_identifier(&column.name))
        .collect();
    let projection = projection_list(dialect, selected)?;
    let read = format!(
        "SELECT {projection} FROM {}{}",
        dialect.qualify(target),
        where_clause(conditions),
    );
    let order_by = dialect.sort_expression(target, key);
    let paged = dialect.page_read(&read, &names, Some(&order_by), limit, 0);
    builder.push_sql(&format!("{paged}{}", dialect.filtered_read_suffix()));
    Ok(builder.finish())
}

fn key_condition(
    builder: &mut StatementBuilder,
    dialect: &dyn SqlDialect,
    key: &ColumnInfo,
    op: FilterOp,
    value: Option<&str>,
) -> Result<String, BrowseSqlError> {
    let filter = FilterSet {
        rules: vec![FilterRule {
            column: key.name.clone(),
            op,
            value: value.map(|value| FilterValue::Single(value.to_owned())),
        }],
        ..FilterSet::default()
    };
    build_filter(builder, dialect, std::slice::from_ref(key), &filter)?;
    Ok(builder.take_fragment())
}

#[cfg(test)]
mod tests {
    use crate::column::{ColumnDefault, ColumnType, IntegerKind, IntegerWidth, ReadForm, TextLength};
    use crate::dialect::TestDialect;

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
    fn a_word_is_no_value_for_a_numeric_key() {
        let id = int_col("id");
        let slug = text_col("slug");

        assert_eq!(typed_key("42", &id), Some(Value::Int(42)));
        assert_eq!(typed_key("Big", &id), None);
        assert_eq!(typed_key("   ", &slug), None);
        assert!(typed_key("Big", &slug).is_some());
    }

    #[test]
    fn a_word_is_no_value_for_a_uuid_key() {
        let id = column("id", ColumnKind::Uuid, "uuid");

        assert_eq!(typed_key("ada", &id), None);
        assert!(typed_key(" 6f9619ff-8b86-d011-b42d-00c04fc964ff ", &id).is_some());
    }

    fn lookup(key: &ColumnInfo, labels: &[&ColumnInfo], term: &str) -> Option<(String, Vec<Value>)> {
        let target = TableRef::new(Some("app".to_owned()), "users");
        match build_fk_lookup(&TestDialect::default(), &target, key, labels, term, FK_LOOKUP_LIMIT).unwrap() {
            ForeignKeyLookupPlan::TermNotSearchable => None,
            ForeignKeyLookupPlan::Query(statement) => Some((
                statement.sql().to_owned(),
                statement.params().iter().map(|param| param.value().clone()).collect(),
            )),
        }
    }

    #[test]
    fn with_no_term_the_first_rows_by_key_are_read() {
        let name = text_col("name");

        let (sql, params) = lookup(&int_col("id"), &[&name], "  ").unwrap();

        assert_eq!(
            sql,
            r#"SELECT "id", "name" FROM "app"."users" WHERE "id" IS NOT NULL ORDER BY "users"."id" LIMIT 50"#
        );
        assert!(params.is_empty());
    }

    #[test]
    fn a_word_searches_the_labels_in_any_case_and_leaves_a_number_key_out() {
        let (name, email, age) = (text_col("name"), text_col("email"), int_col("age"));

        let (sql, params) = lookup(&int_col("id"), &[&name, &email, &age], "a_da").unwrap();

        assert!(
            sql.contains(
                r#"WHERE ("id" IS NOT NULL) AND ("name" ILIKE $1 ESCAPE '!' OR "email" ILIKE $2 ESCAPE '!') "#
            ),
            "{sql}"
        );
        assert_eq!(params, vec![Value::Text("%a!_da%".to_owned()); 2]);
    }

    #[test]
    fn a_term_the_key_could_hold_is_compared_with_it() {
        let name = text_col("name");

        let (sql, params) = lookup(&int_col("id"), &[&name], "42").unwrap();

        assert!(sql.contains(r#"("name" ILIKE $1 ESCAPE '!' OR "id" = $2)"#), "{sql}");
        assert_eq!(params, [Value::Text("%42%".to_owned()), Value::Int(42)]);
    }

    #[test]
    fn a_text_key_is_searched_as_its_labels_are() {
        let (sql, params) = lookup(&text_col("code"), &[], "vn").unwrap();

        assert!(sql.contains(r#"("code" ILIKE $1 ESCAPE '!')"#), "{sql}");
        assert_eq!(params.len(), 1);
    }

    #[test]
    fn a_word_no_shown_column_can_match_is_not_sent() {
        assert_eq!(lookup(&int_col("id"), &[], "ada"), None);
        assert_eq!(lookup(&column("id", ColumnKind::Uuid, "uuid"), &[], "ada"), None);
        assert_eq!(lookup(&int_col("id"), &[&int_col("age")], "ada"), None);
    }

    fn key_lookup(key: &ColumnInfo, term: &str) -> Option<(String, Vec<Value>)> {
        let target = TableRef::new(Some("app".to_owned()), "users");
        let name = text_col("name");
        let statement =
            build_fk_key_lookup(&TestDialect::default(), &target, key, &[&name], term, FK_LOOKUP_LIMIT).unwrap()?;
        let params = statement.params().iter().map(|param| param.value().clone()).collect();
        Some((statement.sql().to_owned(), params))
    }

    #[test]
    fn a_key_is_looked_up_by_the_whole_term_alone() {
        let (sql, params) = key_lookup(&int_col("id"), " 42 ").unwrap();
        assert_eq!(
            sql,
            r#"SELECT "id", "name" FROM "app"."users" WHERE "id" = $1 ORDER BY "users"."id" LIMIT 50"#
        );
        assert_eq!(params, [Value::Int(42)]);

        let (sql, params) = key_lookup(&text_col("code"), "US").unwrap();
        assert!(sql.contains(r#"WHERE "code" = $1 ORDER"#), "{sql}");
        assert_eq!(params, [Value::Text("US".to_owned())]);
    }

    #[test]
    fn a_term_the_key_is_not_compared_with_looks_no_key_up() {
        assert_eq!(key_lookup(&int_col("id"), "ada"), None);
        assert_eq!(key_lookup(&text_col("code"), "  "), None);
        assert_eq!(
            key_lookup(&column("kind", ColumnKind::Other, "CUSTOM_ENUM"), "ada"),
            None
        );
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
