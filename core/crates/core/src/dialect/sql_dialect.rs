use crate::admin::ActivityDialect;
use crate::app_sql::AppScript;
use crate::column::{ColumnInfo, ColumnType, SqlExpression};
use crate::ddl::DdlDialect;
use crate::dump::DumpDialect;
use crate::edit::{ArrayTextDialect, CellExpression, EditParseError};
use crate::filter::{Combinator, FilterOp, operators_for};
use crate::meta::{EngineRowId, EngineRowIdPart, TableRef};
use crate::plan::ExplainVariant;
use crate::server_settings::ServerSettingsDialect;
use crate::sql_syntax::{ExpressionSyntaxError, HistoryRecording, SqlGrammar, TypeSyntaxError};
use crate::value::Value;

use super::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertBatchLimits, KeysetDirection, LikeCase, LikeForm,
    LiteralError, Placeholder, TablePaging,
};

/// How one engine spells SQL.
///
/// Every builder in core goes through this rather than matching on a
/// driver id, so adding an engine is a new implementation rather than a
/// new branch in the browse, filter and write paths. No method reads
/// session state or knows which driver it belongs to.
///
/// Methods that take SQL fragments must keep them in the order given:
/// the builders bind markers in that order, and an engine with
/// positional markers (`?`) matches parameters by position.
pub trait SqlDialect: Send + Sync + std::fmt::Debug {
    fn capabilities(&self) -> DialectCapabilities;

    /// The grammar the engine's SQL is written in, for validating and
    /// lexing text the user typed.
    fn grammar(&self) -> SqlGrammar;

    // Whether the server escapes with a backslash in `'...'` where its grammar says it doesn't, as PostgreSQL does with
    // `standard_conforming_strings` off.
    fn escapes_plain_strings(&self) -> bool {
        false
    }

    /// Wrap an identifier so it cannot be read as anything else,
    /// whatever it contains.
    fn quote_identifier(&self, name: &str) -> String;

    // SAP HANA reads SQL Server's grammar but names its own types.
    fn data_types(&self) -> &'static [&'static str] {
        self.grammar().data_types()
    }

    /// Whether how a table keeps its rows limits the types a new column
    /// takes, as a SQLite STRICT table and a SAP HANA row table do, so
    /// completion reads the table's storage before it offers them.
    fn storage_limits_column_types(&self) -> bool {
        false
    }

    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::Single
    }

    /// Whether the catalog names the default schema's objects with no
    /// schema, as SQLite names main's, so an action on that schema names
    /// none either and lands on the same table the list shows.
    fn unqualified_default_schema(&self) -> bool {
        false
    }

    /// Bind one value, giving back the SQL that names it.
    ///
    /// `ordinal` is the number of parameters the statement already
    /// holds, so a returned parameter lands at that index in
    /// `Statement::params`. A numbered engine renders `$<ordinal + 1>`;
    /// one with named server-side parameters names it from the ordinal
    /// (ClickHouse `{p<ordinal>:<type>}`) and the driver binds
    /// `params[i]` under the same name. An engine with no parameters
    /// returns a literal and no parameter.
    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError>;

    fn regex_predicate(&self, _column_sql: &str, _pattern_sql: &str, _ignores_case: bool) -> Option<String> {
        None
    }

    // True of an empty value that reads as NULL though the server keeps the two apart. None for a type that has none, and
    // the type is None where the app doesn't know it.
    fn empty_read_as_null(&self, _column_sql: &str, _column_type: Option<&ColumnType>) -> Option<String> {
        None
    }

    // The condition of an UPDATE or DELETE that may match rows alike and is to change one of them.
    fn one_row_matching(&self, predicate: String) -> String {
        predicate
    }

    fn app_script(&self, _script: &AppScript) -> Option<String> {
        None
    }

    fn empty_text_is_null(&self) -> bool {
        false
    }

    // Whether the server takes parameters in this statement. Some parse them in reads and row changes alone.
    fn takes_parameters(&self, _sql: &str) -> bool {
        true
    }

    fn has_boolean_type(&self) -> bool {
        true
    }

    /// This engine takes no bound parameters on any statement it writes, so
    /// every builder inlines values through `literal` instead. Only StarRocks
    /// does, where `literal` renders each value so it reads the same in any
    /// sql_mode.
    fn inlines_values(&self) -> bool {
        false
    }

    /// A value written into SQL directly, for the places a parameter
    /// cannot go.
    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError>;

    /// Escape the wildcards in text the app is turning into a pattern,
    /// so a user searching for `50%` does not match everything.
    fn escape_like_text(&self, text: &str) -> String;

    /// The ORDER BY and row-window tail of a page query. It starts with
    /// a space, because the builders append it straight after the FROM
    /// or WHERE clause.
    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String;

    /// The whole read of one page, from the SELECT without its window.
    /// `names` are the quoted names of what it returns, in order, for an
    /// engine that can only number the rows of a query around it.
    fn page_read(&self, read: &str, _names: &[String], order_by: Option<&str>, limit: u64, offset: u64) -> String {
        format!("{read}{}", self.row_window(order_by, limit, offset))
    }

    // Whether a page after the first says more than the read did, unless its columns are named.
    fn later_pages_need_names(&self) -> bool {
        false
    }

    /// The comparison that reads the page after (or before) a row,
    /// given the key columns and the markers bound to its values.
    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String;

    /// The extra columns a page selects to carry the engine's own row
    /// address, one per part in `EngineRowId::parts` order, or `None`
    /// where the engine has none.
    fn engine_row_id(&self, id: EngineRowId) -> Option<String>;

    /// The column one part of that address is compared against in a
    /// predicate.
    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String>;

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError>;

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError>;

    /// Whether SQL the user ran may be kept in the query history. Each
    /// engine names the statements that can hold a password or a
    /// connection secret (`SqlGrammar::history_recording`), and those
    /// are never recorded.
    fn history_recording(&self, sql: &str) -> HistoryRecording;

    /// The engine's structure-change spelling, or `None` where the app
    /// does not edit this engine's structure.
    fn ddl(&self) -> Option<&dyn DdlDialect> {
        None
    }

    /// How the engine lists its server variables and status counters, or
    /// `None` where the app shows neither.
    fn settings(&self) -> Option<&dyn ServerSettingsDialect> {
        None
    }

    /// How the engine writes a SQL dump and runs one back, or `None`
    /// where the app has no dump for it.
    fn dump(&self) -> Option<&dyn DumpDialect> {
        None
    }

    /// How the engine lists its sessions and ends one, or `None` where it
    /// keeps no list the app shows.
    fn activity(&self) -> Option<&dyn ActivityDialect> {
        None
    }

    /// How the engine prints and reads array values as text, or `None`
    /// where array cells stay read-only.
    fn array_text(&self) -> Option<&dyn ArrayTextDialect> {
        None
    }

    /// Refuses a value the server would take and store as another one,
    /// such as a date it moves to the end of the type's range. A filter
    /// may still compare with one.
    fn refuse_misfit(&self, _value: &Value, _column: &ColumnType) -> Result<(), EditParseError> {
        Ok(())
    }

    /// How a page of a table is read. Where the server pages, a page
    /// carries no ORDER BY and no window, so a user sort is not offered.
    fn table_paging(&self) -> TablePaging {
        TablePaging::InStatement
    }

    /// Words a read with a WHERE clause takes at its end, such as CQL's
    /// ALLOW FILTERING, without which a condition on anything but the
    /// key is refused.
    fn filtered_read_suffix(&self) -> &'static str {
        ""
    }

    /// The filter operators the engine evaluates on the column, in the
    /// order the filter strip lists them.
    fn filter_operators(&self, column: &ColumnInfo) -> &'static [FilterOp] {
        operators_for(&column.column_type.kind)
    }

    /// How the engine joins filter rules. CQL has no OR.
    fn filter_combinators(&self) -> &'static [Combinator] {
        &[Combinator::And, Combinator::Or]
    }

    /// A raw predicate the user wrote, as it joins the generated rules.
    /// The parentheses keep its own OR from binding to them.
    fn raw_predicate_sql(&self, raw: &str) -> String {
        format!("({raw})")
    }

    fn qualify(&self, table: &TableRef) -> String {
        match table.schema.as_deref().filter(|schema| !schema.is_empty()) {
            Some(schema) => format!(
                "{}.{}",
                self.quote_identifier(schema),
                self.quote_identifier(&table.name)
            ),
            None => self.quote_identifier(&table.name),
        }
    }

    /// The table's name as text that stands outside this connection: in
    /// an export replayed elsewhere, and in a foreign key's REFERENCES.
    /// DuckDB names its file's catalogue in `qualify` and leaves it out
    /// here; the other engines name the table the same in both.
    fn portable_name(&self, table: &TableRef) -> String {
        self.qualify(table)
    }

    /// How a column is selected. A type the driver cannot decode is
    /// asked for as text instead, which is what `read_form` says.
    fn projection(&self, column: &ColumnInfo) -> String {
        self.quote_identifier(&column.name)
    }

    fn sort_expression(&self, table: &TableRef, column: &ColumnInfo) -> String {
        format!(
            "{}.{}",
            self.quote_identifier(&table.name),
            self.quote_identifier(&column.name)
        )
    }

    fn count_all(&self) -> &'static str {
        "COUNT(*)"
    }

    /// Whether ordering by the table's key sorts the whole table before
    /// the first row comes back, while a plain scan returns an unchanged
    /// table's rows in the same order every time. An export with no sort
    /// of the user's then keeps the scan's order.
    fn key_order_sorts_the_table(&self) -> bool {
        false
    }

    /// The column as text, where it meets a LIKE pattern or text the user
    /// typed, for a type the engine will not compare with text as it is.
    /// `None` when the column takes text as it is.
    fn text_operand(&self, _column: &ColumnInfo) -> Option<String> {
        None
    }

    /// Whether `=` and `IN` have to compare `text_operand`, because the
    /// type has no equality of its own.
    fn equality_as_text(&self, _column: &ColumnInfo) -> bool {
        false
    }

    /// What a page reads beside a key column to name the row again, for a
    /// type whose cell can show two values alike: a ClickHouse DateTime
    /// reads the same twice in the hour a clock change repeats.
    /// `placeholder` binds what this reads. `None` when the cell itself
    /// names the value.
    fn exact_key(&self, _column: &ColumnInfo) -> Option<String> {
        None
    }

    /// The condition that finds the rows whose key column holds `value`,
    /// which `marker_sql` names. It has to match every row whose cell
    /// reads as `value`, so a probe counts them all.
    fn key_condition(&self, column: &ColumnInfo, _value: &Value, marker_sql: &str) -> String {
        format!("{} = {marker_sql}", self.quote_identifier(&column.name))
    }

    /// The column where it meets a bound value of its own type, for a
    /// type the engine compares only once it is cast to another. `None`
    /// when the column compares as it is.
    fn compared_operand(&self, _column: &ColumnInfo) -> Option<String> {
        None
    }

    /// The marker of a bound value of the column's own type where it meets
    /// the column, for a type the engine compares only once the value is
    /// cast to it.
    fn compared_marker(&self, _column: &ColumnInfo, marker: String) -> String {
        marker
    }

    /// `!` rather than a backslash: a backslash means something else
    /// inside a string literal under some PostgreSQL and MySQL session
    /// modes, and is no escape at all on SQLite and SQL Server.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let operator = match (form.negated, form.case) {
            (false, LikeCase::EngineDefault) => "LIKE",
            (true, LikeCase::EngineDefault) => "NOT LIKE",
            (false, LikeCase::Insensitive) => "ILIKE",
            (true, LikeCase::Insensitive) => "NOT ILIKE",
        };
        match form.escaped {
            true => format!("{column_sql} {operator} {pattern_sql} ESCAPE '!'"),
            false => format!("{column_sql} {operator} {pattern_sql}"),
        }
    }

    fn update_statement(&self, table_sql: &str, assignments_sql: &str, predicate_sql: &str) -> String {
        format!("UPDATE {table_sql} SET {assignments_sql} WHERE {predicate_sql}")
    }

    /// An UPDATE of columns that hold one value per partition (CQL
    /// static columns), `predicate_sql` naming the partition. A save
    /// proves its row with a probe, so it carries no condition.
    fn partition_update_statement(&self, table_sql: &str, assignments_sql: &str, predicate_sql: &str) -> String {
        self.update_statement(table_sql, assignments_sql, predicate_sql)
    }

    fn delete_statement(&self, table_sql: &str, predicate_sql: &str) -> String {
        format!("DELETE FROM {table_sql} WHERE {predicate_sql}")
    }

    /// An INSERT of `rows_sql`, each row a parenthesised list of
    /// markers in `columns_sql` order.
    fn insert_statement(&self, table_sql: &str, columns_sql: &str, rows_sql: &str) -> String {
        format!("INSERT INTO {table_sql} ({columns_sql}) VALUES {rows_sql}")
    }

    /// Whether an INSERT names a column whose value is NULL. An engine
    /// that answers false has the column left out, as CQL does: an absent
    /// cell reads as NULL without the tombstone a written one leaves, and
    /// a partition's static row has no clustering value to write.
    fn insert_names_null_cells(&self) -> bool {
        true
    }

    /// How much one multi-row INSERT may carry.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits::DEFAULT
    }

    /// Insert a row of nothing but defaults, where the engine has a
    /// spelling for it.
    fn insert_default_row(&self, table_sql: &str) -> Option<String> {
        Some(format!("INSERT INTO {table_sql} DEFAULT VALUES"))
    }

    /// The same for an engine that has to name a column. `column_sql` is
    /// one the statement may set to its default.
    fn insert_defaults_into(&self, table_sql: &str, _column_sql: &str) -> Option<String> {
        self.insert_default_row(table_sql)
    }

    /// The clause between an INSERT's columns and VALUES that lets it set
    /// a column the engine numbers, where the engine refuses one without.
    fn insert_overriding_clause(&self) -> Option<&'static str> {
        None
    }

    /// The lines, `;` and all, that let the INSERTs after them set the
    /// table's identity column, or end that (`on` false), where the engine
    /// refuses a value there otherwise. An engine that runs a script batch
    /// by batch ends it in a batch of its own, so a run that fails partway
    /// still turns it off.
    fn identity_insert(&self, _table_sql: &str, _on: bool) -> Option<String> {
        None
    }

    /// Count the rows a predicate matches, stopping at two: the caller
    /// only needs to know whether it is exactly one.
    fn key_probe(&self, table_sql: &str, predicate_sql: &str) -> String {
        format!("SELECT COUNT(*) FROM (SELECT 1 AS one FROM {table_sql} WHERE {predicate_sql} LIMIT 2) AS probe")
    }

    /// The expressions a cell may be set to, each one run against the
    /// engine for the column kinds it lists.
    fn cell_expressions(&self) -> &'static [CellExpression] {
        &[]
    }

    /// Statements an import runs on its session before a file's SQL, so
    /// an engine inside this process keeps the file from the host's files.
    fn untrusted_script_preamble(&self) -> &'static [&'static str] {
        &[]
    }

    /// Whether `UPDATE ... SET c = DEFAULT` parses.
    fn update_sets_default(&self) -> bool {
        false
    }

    /// Whether a read gives NULL for a value the row does not hold, as a document's missing field.
    fn reads_missing_as_null(&self) -> bool {
        false
    }

    /// The plans this server gives where they differ from the driver's
    /// own `DatabaseDriver::explain_variants`, as CockroachDB's do.
    fn explain_variants(&self) -> Option<&'static [ExplainVariant]> {
        None
    }
}
