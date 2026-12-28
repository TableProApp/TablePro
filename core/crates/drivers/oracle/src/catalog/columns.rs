use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType, SqlExpression};
use tablepro_core::ddl::{
    CollationName, ColumnAttributes, ColumnDefinition, ColumnVisibility, GeneratedColumn, GeneratedStorage,
    IdentitySeed, IdentityStyle, UnmodeledAttribute,
};
use tablepro_core::edit::parse_literal_text;
use tablepro_core::sql_syntax::{LiteralToken, MAX_EXPRESSION_LEN, SqlGrammar, parse_expression};
use tablepro_core::{DriverError, ServerInfo, TableColumns, Value};

use super::declared_type::TypeFacts;
use super::{Cells, dictionary_sql, relation_rows};
use crate::encode::text;
use crate::server::{Relation, Server};
use crate::session::Session;

// ALL_TAB_COLS also lists the columns Oracle made for itself, as behind an index on an expression.
const COLUMNS_SQL: &str = "SELECT c.column_name, c.data_type, c.data_length, c.data_precision, c.data_scale, \
        c.char_length, c.char_used, c.data_type_owner, c.data_type_mod, {vector_info}, c.nullable, \
        c.virtual_column, c.hidden_column, {default_on_null}, {on_null_update}, i.generation_type, \
        i.identity_options, m.comments, k.column_name, c.table_name, {collation}, {table_collation}, c.data_default \
    FROM sys.all_tab_cols c \
    {table_join} \
    LEFT JOIN {identities} i \
        ON i.owner = c.owner AND i.table_name = c.table_name AND i.column_name = c.column_name \
    LEFT JOIN sys.all_col_comments m \
        ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name \
    LEFT JOIN ( \
        SELECT p.owner, p.table_name, pc.column_name \
        FROM sys.all_constraints p \
        JOIN sys.all_cons_columns pc ON pc.owner = p.owner AND pc.constraint_name = p.constraint_name \
        WHERE p.constraint_type = 'P' \
    ) k ON k.owner = c.owner AND k.table_name = c.table_name AND k.column_name = c.column_name \
    WHERE c.owner = :1 {of_table} AND {own_column} \
    ORDER BY c.table_name, c.column_id NULLS LAST, c.internal_column_id";

// What a column has that was given none: the session's settings say how its text compares.
const SESSION_COLLATION: &str = "USING_NLS_COMP";

fn columns_sql(server: &ServerInfo, of_table: &str) -> String {
    let (vector_info, on_null_update) = match server.at_least(23, 4, 0) {
        true => ("c.vector_info", "c.default_on_null_upd"),
        false => ("NULL", "'NO'"),
    };
    let (collation, table_collation, table_join) = match server.at_least(12, 2, 0) {
        true => (
            "c.collation",
            "t.default_collation",
            "LEFT JOIN sys.all_all_tables t ON t.owner = c.owner AND t.table_name = c.table_name",
        ),
        false => ("NULL", "NULL", ""),
    };
    dictionary_sql(COLUMNS_SQL, server.major)
        .replace("{of_table}", of_table)
        .replace("{vector_info}", vector_info)
        .replace("{collation}", collation)
        .replace("{table_collation}", table_collation)
        .replace("{table_join}", table_join)
        .replace("{on_null_update}", on_null_update)
}

pub(crate) fn columns(
    session: &Session<'_>,
    server: &Server,
    relation: &Relation,
) -> Result<Vec<ColumnInfo>, DriverError> {
    let definitions = column_definitions(session, server, relation)?;
    Ok(definitions.into_iter().map(|definition| definition.info).collect())
}

pub(crate) fn column_definitions(
    session: &Session<'_>,
    server: &Server,
    relation: &Relation,
) -> Result<Vec<ColumnDefinition>, DriverError> {
    relation_rows(session, &columns_sql(&server.info, "AND c.table_name = :2"), relation)?
        .iter()
        .map(|row| column_definition(&Cells::new(row, "ALL_TAB_COLS"), &relation.owner))
        .collect()
}

pub(crate) fn schema_columns(
    session: &Session<'_>,
    server: &Server,
    owner: &str,
) -> Result<Vec<TableColumns>, DriverError> {
    let mut tables: Vec<TableColumns> = Vec::new();
    for row in session.rows(&columns_sql(&server.info, ""), &[text(owner)])? {
        let cells = Cells::new(&row, "ALL_TAB_COLS");
        let (table, column) = (cells.required_text(19)?, column_definition(&cells, owner)?);
        match tables.last_mut() {
            Some(last) if last.table == table => last.columns.push(column),
            _ => tables.push(TableColumns {
                table,
                columns: vec![column],
            }),
        }
    }
    Ok(tables)
}

fn column_definition(cells: &Cells<'_>, owner: &str) -> Result<ColumnDefinition, DriverError> {
    let column_type = TypeFacts {
        name: cells.required_text(1)?,
        length: cells.int(2),
        precision: cells.int(3),
        scale: cells.int(4),
        char_length: cells.int(5),
        counts_characters: cells.is(6, "C"),
        owner: cells.text(7),
        reference: cells.is(8, "REF"),
        vector_info: cells.text(9),
        table_owner: owner.to_owned(),
    }
    .column_type();
    let stored = cells.text(22).and_then(|text| stored_expression(&text));
    let identity = match cells.text(15).as_deref() {
        Some("ALWAYS") => IdentityStyle::GeneratedAlways,
        Some(_) => IdentityStyle::GeneratedByDefault,
        None => IdentityStyle::None,
    };
    let identifies = identity != IdentityStyle::None;
    // Oracle also calls an XMLTYPE column and a nested table virtual, neither of which has an expression.
    let generated = stored
        .clone()
        .filter(|_| cells.yes(11))
        .map(|expression| GeneratedColumn {
            expression: SqlExpression::from_catalog_text(expression),
            storage: GeneratedStorage::Virtual,
        });
    let default = match stored {
        Some(text) if !identifies && generated.is_none() => classify_default(&text, &column_type),
        _ => ColumnDefault::None,
    };
    let replaces_null = match (cells.yes(13), cells.yes(14)) {
        (_, true) => Some("DEFAULT ON NULL FOR INSERT AND UPDATE"),
        (true, false) => Some("DEFAULT ON NULL"),
        (false, false) => None,
    };
    let info = ColumnInfo {
        name: cells.required_text(0)?,
        column_type,
        nullable: cells.yes(10),
        primary_key: cells.text(18).is_some(),
        is_auto_increment: identifies,
        is_generated: generated.is_some(),
        partition_scoped: false,
        default,
        comment: cells.text(17),
    };
    let attributes = ColumnAttributes {
        generated,
        visibility: match cells.yes(12) {
            true => ColumnVisibility::Invisible,
            false => ColumnVisibility::Visible,
        },
        identity,
        identity_seed: cells.text(16).as_deref().and_then(identity_seed),
        // Compare against the table's own default so an explicit USING_NLS_COMP on another default is kept.
        collation: cells.text(20).and_then(|name| {
            let default = cells.text(21);
            let default = default.as_deref().unwrap_or(SESSION_COLLATION);
            (name != default).then(|| CollationName::new(None, name))
        }),
        unmodeled: replaces_null.map(UnmodeledAttribute::new).into_iter().collect(),
        ..ColumnAttributes::default()
    };
    Ok(ColumnDefinition::new(info, attributes))
}

// The text as it was typed, up to what followed it, so a line comment at its end would take the rest of a statement.
fn stored_expression(text: &str) -> Option<String> {
    let text = text.trim();
    match text.is_empty() {
        true => None,
        false if text.contains("--") => Some(format!("{text}\n")),
        false => Some(text.to_owned()),
    }
}

fn classify_default(text: &str, column_type: &ColumnType) -> ColumnDefault {
    let expression = || ColumnDefault::Expression(SqlExpression::from_catalog_text(text));
    let Ok(parsed) = parse_expression(SqlGrammar::Oracle, text, MAX_EXPRESSION_LEN) else {
        return expression();
    };
    let literal = match parsed.literal {
        None => return expression(),
        Some(LiteralToken::Null) => return ColumnDefault::None,
        Some(LiteralToken::Text(text)) => text,
        Some(LiteralToken::Number(number)) => number.to_string(),
        Some(LiteralToken::Boolean(flag)) => flag.to_string(),
    };
    match parse_literal_text(&literal, column_type) {
        Ok(Value::Null) | Err(_) => expression(),
        Ok(value) => ColumnDefault::Literal(value),
    }
}

// START WITH: 1, INCREMENT BY: 1, MAX_VALUE: 9999, ...
fn identity_seed(options: &str) -> Option<IdentitySeed> {
    let option = |name: &str| {
        options
            .split(',')
            .filter_map(|option| option.split_once(':'))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim())
    };
    IdentitySeed::new(option("START WITH")?, option("INCREMENT BY")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(collation: Value, table_collation: Value) -> ColumnDefinition {
        let text = |text: &str| Value::Text(text.to_owned());
        let mut row = vec![Value::Null; 23];
        row[0] = text("C");
        row[1] = text("VARCHAR2");
        row[2] = Value::Int(20);
        row[5] = Value::Int(20);
        row[10] = text("Y");
        row[19] = text("T");
        row[20] = collation;
        row[21] = table_collation;
        row[22] = text("'x'");
        column_definition(&Cells::new(&row, "ALL_TAB_COLS"), "SHOP").unwrap()
    }

    #[test]
    fn a_column_says_how_its_text_compares_when_it_differs_from_its_table() {
        let text = |name: &str| Value::Text(name.to_owned());
        let of = |collation: Value, table_collation: Value| {
            read(collation, table_collation)
                .attributes
                .collation
                .map(|collation| collation.name)
        };

        assert_eq!(
            of(text("USING_NLS_COMP"), text("BINARY_CI")).as_deref(),
            Some("USING_NLS_COMP")
        );
        assert_eq!(of(text("BINARY_CI"), text("BINARY_CI")), None);
        assert_eq!(of(text("BINARY_AI"), text("BINARY_CI")).as_deref(), Some("BINARY_AI"));
        assert_eq!(of(text("USING_NLS_COMP"), text("USING_NLS_COMP")), None);
        assert_eq!(
            of(text("BINARY_CI"), text("USING_NLS_COMP")).as_deref(),
            Some("BINARY_CI")
        );
        assert_eq!(of(text("USING_NLS_COMP"), Value::Null), None);
        assert_eq!(of(text("BINARY_CI"), Value::Null).as_deref(), Some("BINARY_CI"));
        assert_eq!(of(Value::Null, text("BINARY_CI")), None);
        assert_eq!(
            read(Value::Null, Value::Null).info.default,
            ColumnDefault::Literal(Value::Text("x".to_owned()))
        );
    }

    #[test]
    fn a_collation_is_asked_for_where_the_dictionary_has_it() {
        let sql = |major, minor| columns_sql(&ServerInfo::new("Oracle Database", "", major, minor, 0), "");

        for (major, minor, has_it) in [(11, 2, false), (12, 1, false), (12, 2, true), (19, 0, true)] {
            let sql = sql(major, minor);
            assert_eq!(sql.contains("c.collation"), has_it, "{major}.{minor}");
            assert_eq!(sql.contains("t.default_collation"), has_it, "{major}.{minor}");
            assert_eq!(sql.contains("LEFT JOIN sys.all_all_tables"), has_it, "{major}.{minor}");
            assert!(!sql.contains('{'), "{sql}");
            let select_list = sql.split(" FROM ").next().unwrap();
            assert!(select_list.trim_end().ends_with("c.data_default"), "{select_list}");
        }
    }

    #[test]
    fn an_identity_starts_and_steps_as_its_options_say() {
        let seed = identity_seed("START WITH: 5, INCREMENT BY: -2, MAX_VALUE: 99, MIN_VALUE: 1, CYCLE_FLAG: N");

        assert_eq!(seed, IdentitySeed::new("5", "-2"));
        assert_eq!(identity_seed(""), None);
    }

    #[test]
    fn a_comment_after_a_default_stays_on_its_own_line() {
        assert_eq!(stored_expression("  7\n  "), Some("7".to_owned()));
        assert_eq!(stored_expression("9 -- nine"), Some("9 -- nine\n".to_owned()));
        assert_eq!(stored_expression("  "), None);
    }
}
