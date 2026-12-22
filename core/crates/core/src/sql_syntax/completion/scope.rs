use std::ops::Range;

use crate::meta::TableRef;
use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptToken, ScriptTokenKind};
use crate::sql_syntax::{ColumnSlot, SqlGrammar};

use super::word::word_start;

// What the text before the caret asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionScope {
    // A table or view, from `schema` or the default one.
    Objects { schema: Option<String> },
    // A column of one of these tables.
    Columns { tables: Vec<TableRef> },
    // After `a.b.`: the columns of table `b` in schema `a`, or the objects of schema `b` when `a` names the database,
    // as SQL Server's `db.dbo.` does.
    Qualified { qualifier: String, name: String },
    // Keywords, objects, and the columns of the tables the statement already names.
    General { tables_in_statement: Vec<TableRef> },
    // A column's type, and the table an ALTER TABLE changes, whose storage can refuse some types. Types stay off
    // `keywords()` for highlighting.
    ColumnType { slot: ColumnSlot, table: Option<TableRef> },
}

impl CompletionScope {
    // After FROM, a dot, or a column name the place alone asks for a name, so a list is worth showing before anything
    // is typed.
    pub fn names_a_place(&self) -> bool {
        !matches!(self, Self::General { .. })
    }
}

// MySQL's STRAIGHT_JOIN is one word, a JOIN that keeps its tables' order.
const RELATION_WORDS: [&str; 6] = ["FROM", "JOIN", "STRAIGHT_JOIN", "INTO", "UPDATE", "TABLE"];

// The first word of a parenthesised query, inside which a FROM names tables again.
const QUERY_WORDS: [&str; 5] = ["SELECT", "WITH", "INSERT", "UPDATE", "DELETE"];

// Never an alias, though the grammar's keyword list leaves them out.
const CLAUSE_WORDS: [&str; 12] = [
    "FETCH",
    "FINAL",
    "FOR",
    "LATERAL",
    "LIMIT",
    "NATURAL",
    "OFFSET",
    "ONLY",
    "PREWHERE",
    "RETURNING",
    "TABLESAMPLE",
    "WINDOW",
];

// None inside a string, comment, quoted name or dollar-quoted body, where the text is not SQL the editor reads, inside
// a number or after a dot that follows no name, where nothing has a name, and after the part of a name a proposal
// would not replace whole, as the `2` of MySQL's `@u.2`.
pub fn analyze(text: &str, cursor: usize, grammar: SqlGrammar, settings: LexicalSettings) -> Option<CompletionScope> {
    let cursor = floor_char_boundary(text, cursor);
    let plan = ScriptPlan::build(text, grammar, settings);
    if plan
        .tokens(cursor.saturating_sub(1)..cursor + 1)
        .any(|token| encloses(&token, text, cursor))
    {
        return None;
    }
    // What MySQL's `@` runs on into is a variable or a host, never a name the catalog holds.
    if grammar == SqlGrammar::MySql && text.get(..cursor).is_some_and(|before| before.ends_with('@')) {
        return None;
    }
    let Some(statement) = statement_around(&plan, cursor) else {
        return Some(CompletionScope::General {
            tables_in_statement: Vec::new(),
        });
    };
    // What a MySQL executable comment holds is code, its markers are not.
    let lexemes: Vec<Lexeme<'_>> = plan
        .tokens(statement)
        .filter(|token| !token.kind.is_trivia() && token.kind != ScriptTokenKind::ExecutableMarker)
        .filter_map(|token| Lexeme::new(text, token))
        .collect();
    let tables = TableMap::collect(&lexemes, grammar);
    let mut before = lexemes.iter().take_while(|lexeme| lexeme.end <= cursor).count();
    if before
        .checked_sub(1)
        .and_then(|last| lexemes.get(last))
        .is_some_and(|last| last.kind == ScriptTokenKind::Word && last.end == cursor)
    {
        before -= 1;
    }
    scope_after(
        lexemes.get(..before).unwrap_or_default(),
        lexemes.get(before..).unwrap_or_default(),
        &tables,
        grammar,
    )
}

fn scope_after(
    before: &[Lexeme<'_>],
    after: &[Lexeme<'_>],
    tables: &TableMap,
    grammar: SqlGrammar,
) -> Option<CompletionScope> {
    let Some((last, rest)) = before.split_last() else {
        return Some(tables.general());
    };
    if last.is_punct(".") {
        let statement = statement_span(before, after);
        return after_dot(rest, tables, returning_scope(rest, grammar, tables), statement, grammar);
    }
    // Ahead of the relation words, since a column may be named `update`.
    if let Some(scope) = column_type_position(before, after, grammar) {
        return Some(scope);
    }
    let relation = relation_word(before, rest.len(), grammar).is_some();
    if relation || (last.is_punct(",") && in_from_list(rest, grammar)) {
        return Some(CompletionScope::Objects { schema: None });
    }
    Some(tables.general())
}

// Where a column's type goes; the name itself and the constraints after a type stay general.
fn column_type_position(before: &[Lexeme<'_>], after: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<CompletionScope> {
    // SQL Server keeps a batch's statements together until GO.
    let before = after_last_semicolon(before);
    let altered = |slot: ColumnSlot| CompletionScope::ColumnType {
        slot,
        table: altered_table(before, grammar),
    };
    if alter_type_clause(before, grammar) {
        return Some(altered(ColumnSlot::CHANGED));
    }
    let (name, rest) = before.split_last()?;
    if !is_column_name(name, grammar) {
        return None;
    }
    match list_entry(rest, grammar) {
        Some(ListEntry::Opened(open)) => {
            let head = rest.get(..open)?;
            if let Some(row_store) = create_table_head(head, grammar) {
                if starts_table_element(name, grammar) {
                    return None;
                }
                return created_column(after, grammar, row_store)
                    .map(|slot| CompletionScope::ColumnType { slot, table: None });
            }
            column_action(name, head, grammar, true).map(altered)
        }
        Some(ListEntry::Unenclosed) => {
            (added_after_comma(rest, grammar) && !starts_table_element(name, grammar)).then(|| altered(ColumnSlot::NEW))
        }
        None => column_action(name, rest, grammar, false)
            .or_else(|| changed_column(rest, grammar))
            .map(altered),
    }
}

// The table the last `ALTER TABLE [IF EXISTS] [ONLY] name` changes. Only PostgreSQL writes ONLY there, and SQLite no IF
// EXISTS, so elsewhere each is the table's own name, as SQLite's `only` can be.
fn altered_table(lexemes: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<TableRef> {
    let actions = alter_table_actions(lexemes)?;
    let word_at = |at: usize, word: &str| actions.get(at).is_some_and(|lexeme| lexeme.is_word(word));
    let mut at = 0;
    if grammar != SqlGrammar::Sqlite && word_at(0, "IF") && word_at(1, "EXISTS") {
        at = 2;
    }
    if grammar == SqlGrammar::PostgreSql && word_at(at, "ONLY") {
        at += 1;
    }
    let stored = |lexeme: &Lexeme<'_>| {
        let name = lexeme.identifier()?;
        // SAP HANA reads SQL Server's grammar and stores an unquoted name in upper case. Only an engine whose storage
        // limits the types is asked for it, and SQL Server is not one.
        Some(
            match grammar == SqlGrammar::MsSql && lexeme.kind == ScriptTokenKind::Word {
                true => name.to_uppercase(),
                false => name,
            },
        )
    };
    let mut parts = vec![stored(actions.get(at)?)?];
    at += 1;
    while actions.get(at).is_some_and(|dot| dot.is_punct(".")) {
        parts.push(stored(actions.get(at + 1)?)?);
        at += 2;
    }
    let name = parts.pop()?;
    Some(TableRef::new(parts.pop(), name))
}

fn after_last_semicolon<'a, 'b>(lexemes: &'a [Lexeme<'b>]) -> &'a [Lexeme<'b>] {
    let start = lexemes
        .iter()
        .rposition(|lexeme| lexeme.kind == ScriptTokenKind::Semicolon)
        .map_or(0, |at| at + 1);
    lexemes.get(start..).unwrap_or_default()
}

// PostgreSQL's and DuckDB's `ALTER [COLUMN] name [SET DATA] TYPE`, ClickHouse's `ALTER COLUMN [IF EXISTS] name TYPE`.
fn alter_type_clause(before: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    let Some(head) = strip_word(before, "TYPE") else {
        return false;
    };
    let head = match grammar {
        SqlGrammar::PostgreSql | SqlGrammar::DuckDb => strip_words(head, &["SET", "DATA"]),
        SqlGrammar::ClickHouse => head,
        _ => return false,
    };
    let Some((column, head)) = head.split_last() else {
        return false;
    };
    // TYPE follows the name, so an IF here is the name and not `IF EXISTS`.
    let column_word = column.is_word("COLUMN") && head.last().is_some_and(|verb| verb.is_word("ALTER"));
    if !is_column_name(column, grammar) || column_word {
        return false;
    }
    action_verb(head, grammar)
        .is_some_and(|(verb, written)| verb.is_word("ALTER") && (written || grammar != SqlGrammar::ClickHouse))
}

// A word the engine reads as a column's name where a definition starts. A word it reserves can still be a quoted name.
fn is_column_name(lexeme: &Lexeme<'_>, grammar: SqlGrammar) -> bool {
    let bare_name = lexeme.kind != ScriptTokenKind::Word || grammar.can_name_column(lexeme.text);
    lexeme.identifier().is_some() && bare_name
}

// Where a definition list or an ADD may hold a table constraint, an index or a period, its word starts one, though the
// engine may take the word as a column's name elsewhere.
fn starts_table_element(lexeme: &Lexeme<'_>, grammar: SqlGrammar) -> bool {
    const ALL: [&str; 5] = ["CHECK", "CONSTRAINT", "FOREIGN", "PRIMARY", "UNIQUE"];
    let own: &[&str] = match grammar {
        SqlGrammar::PostgreSql => &["EXCLUDE"],
        SqlGrammar::MySql => &["FULLTEXT", "INDEX", "KEY", "PERIOD", "SPATIAL"],
        SqlGrammar::MsSql => &["INDEX", "PERIOD"],
        SqlGrammar::ClickHouse => &["INDEX", "PROJECTION"],
        _ => &[],
    };
    ALL.iter().chain(own).any(|word| lexeme.is_word(word))
}

// An action's own COLUMN, right after its verb, and IF, after the verb or COLUMN, come before the column's name. SQLite
// writes no IF there, so its IF is a column's name.
fn is_action_word(name: &Lexeme<'_>, head: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    const VERBS: [&str; 4] = ["ADD", "ALTER", "CHANGE", "MODIFY"];
    let Some(last) = head.last() else {
        return false;
    };
    let after_verb = VERBS.iter().any(|verb| last.is_word(verb));
    let takes_if = grammar != SqlGrammar::Sqlite;
    (name.is_word("COLUMN") && after_verb) || (takes_if && name.is_word("IF") && (after_verb || last.is_word("COLUMN")))
}

// Where a name stands first in a column list: right after its `(`, or after a comma that separates columns.
enum ListEntry {
    Opened(usize),
    // After a comma outside every bracket, as in SQL Server's and CQL's ADD.
    Unenclosed,
}

fn list_entry(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<ListEntry> {
    let last = rest.last()?;
    if last.opens_group() {
        return Some(ListEntry::Opened(rest.len() - 1));
    }
    if !last.is_punct(",") {
        return None;
    }
    match innermost_open(rest, rest.len() - 1, grammar) {
        None => Some(ListEntry::Unenclosed),
        Some(open) if rest.get(open).is_some_and(Lexeme::opens_group) => Some(ListEntry::Opened(open)),
        // A comma in `ARRAY[...]`, `{...}` or CQL's `map<...>` separates no column.
        Some(_) => None,
    }
}

// `CREATE [OR REPLACE] [TEMPORARY | UNLOGGED | ...] TABLE [IF NOT EXISTS] name [ON CLUSTER c]` right before the
// column list, and whether it makes a SAP HANA row table.
fn create_table_head(before_paren: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<bool> {
    let rest = strip_qualified_name(strip_on_cluster(before_paren, grammar))?;
    let rest = strip_words(rest, &["IF", "NOT", "EXISTS"]);
    let rest = strip_word(rest, "TABLE")?;
    let (rest, row_store) = strip_table_modifiers(rest);
    let rest = strip_words(rest, &["OR", "REPLACE"]);
    ends_with_word(rest, "CREATE").then_some(row_store && grammar == SqlGrammar::MsSql)
}

// SAP HANA's COLUMN, ROW and HISTORY among them, and whether they make a row table: ROW does, and so does TEMPORARY
// without COLUMN, since a temporary table is stored by row unless it says otherwise.
fn strip_table_modifiers<'a, 'b>(mut rest: &'a [Lexeme<'b>]) -> (&'a [Lexeme<'b>], bool) {
    const MODIFIERS: [&str; 8] = [
        "COLUMN",
        "GLOBAL",
        "HISTORY",
        "LOCAL",
        "ROW",
        "TEMP",
        "TEMPORARY",
        "UNLOGGED",
    ];
    let (mut row, mut temporary, mut column) = (false, false, false);
    while let Some((last, before)) = rest.split_last() {
        if !MODIFIERS.iter().any(|word| last.is_word(word)) {
            break;
        }
        row |= last.is_word("ROW");
        temporary |= last.is_word("TEMPORARY");
        column |= last.is_word("COLUMN");
        rest = before;
    }
    (rest, row || (temporary && !column))
}

// A column CREATE TABLE lists. Where a query fills the table, only MySQL and ClickHouse take types in the list, and
// SQLite's STRICT takes only its own types.
fn created_column(after: &[Lexeme<'_>], grammar: SqlGrammar, row_store: bool) -> Option<ColumnSlot> {
    let options = after_list(after);
    if fills_from_query(options, grammar) && !matches!(grammar, SqlGrammar::MySql | SqlGrammar::ClickHouse) {
        return None;
    }
    Some(ColumnSlot {
        strict: grammar == SqlGrammar::Sqlite && is_strict(options),
        row_store,
        ..ColumnSlot::NEW
    })
}

// What follows the `)` that closes the list the caret is in, up to the statement's end; nothing while it is open.
fn after_list<'a, 'b>(after: &'a [Lexeme<'b>]) -> &'a [Lexeme<'b>] {
    let mut depth = 0_usize;
    for (at, lexeme) in after.iter().enumerate() {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen if depth == 0 => {
                let options = after.get(at + 1..).unwrap_or_default();
                let end = options
                    .iter()
                    .position(|lexeme| lexeme.kind == ScriptTokenKind::Semicolon)
                    .unwrap_or(options.len());
                return options.get(..end).unwrap_or_default();
            }
            ScriptTokenKind::CloseParen => depth -= 1,
            ScriptTokenKind::Semicolon => return &[],
            _ => {}
        }
    }
    &[]
}

// `AS SELECT ...` or `AS (SELECT ...)`, which SQL Server's `AS NODE` is not.
fn fills_from_query(options: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    const QUERY_STARTS: [&str; 5] = ["EXECUTE", "SELECT", "TABLE", "VALUES", "WITH"];
    // DuckDB's FROM-first query and its pivots.
    const DUCKDB_QUERY_STARTS: [&str; 5] = ["FROM", "PIVOT", "PIVOT_LONGER", "PIVOT_WIDER", "UNPIVOT"];
    let starts_query = |word: &Lexeme<'_>| {
        QUERY_STARTS.iter().any(|start| word.is_word(start))
            || (grammar == SqlGrammar::DuckDb && DUCKDB_QUERY_STARTS.iter().any(|start| word.is_word(start)))
    };
    let as_at = if grammar == SqlGrammar::MsSql {
        // A SQL Server batch goes on to its next statement, so SAP HANA's AS has to come first.
        options.first().is_some_and(|first| first.is_word("AS")).then_some(0)
    } else {
        top_level_word(options, "AS")
    };
    as_at
        .and_then(|at| options.get(at + 1))
        .is_some_and(|next| next.opens_group() || starts_query(next))
}

fn top_level_word(lexemes: &[Lexeme<'_>], word: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, lexeme) in lexemes.iter().enumerate() {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && lexeme.is_word(word) => return Some(at),
            _ => {}
        }
    }
    None
}

// SQLite's table options, `STRICT` among them.
fn is_strict(options: &[Lexeme<'_>]) -> bool {
    let option = |lexeme: &Lexeme<'_>| {
        lexeme.is_punct(",") || ["ROWID", "STRICT", "WITHOUT"].iter().any(|word| lexeme.is_word(word))
    };
    options.iter().all(option) && options.iter().any(|lexeme| lexeme.is_word("STRICT"))
}

// ADD's new column, or a changed one where the engine writes the type after the name. `listed` when the column is in
// the action's parentheses.
fn column_action(name: &Lexeme<'_>, head: &[Lexeme<'_>], grammar: SqlGrammar, listed: bool) -> Option<ColumnSlot> {
    if !listed && is_action_word(name, head, grammar) {
        return None;
    }
    let (verb, column) = action_verb(head, grammar)?;
    let add = verb.is_word("ADD");
    let modify = verb.is_word("MODIFY");
    let alter = verb.is_word("ALTER");
    let written = match grammar {
        SqlGrammar::PostgreSql | SqlGrammar::DuckDb | SqlGrammar::Sqlite => add && !listed,
        SqlGrammar::MySql => add || (modify && !listed),
        SqlGrammar::ClickHouse => (add || modify) && column && !listed,
        // SQL Server writes ADD and ALTER COLUMN, SAP HANA ADD (...) and ALTER (...).
        SqlGrammar::MsSql => (add && !column) || (alter && column != listed),
        SqlGrammar::Cql => add && !column,
        SqlGrammar::Redis | SqlGrammar::Mongo => false,
    };
    // ADD takes a constraint or an index where it takes a column; ADD COLUMN takes only a column.
    if !written || (add && (listed || !column) && starts_table_element(name, grammar)) {
        return None;
    }
    Some(if add { ColumnSlot::NEW } else { ColumnSlot::CHANGED })
}

// MySQL's `CHANGE [COLUMN] [IF EXISTS] old new`: the type follows the new name, never the old one.
fn changed_column(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<ColumnSlot> {
    if grammar != SqlGrammar::MySql {
        return None;
    }
    let (old, head) = rest.split_last()?;
    if !is_column_name(old, grammar) || is_action_word(old, head, grammar) {
        return None;
    }
    let (verb, _) = action_verb(head, grammar)?;
    verb.is_word("CHANGE").then_some(ColumnSlot::CHANGED)
}

// The word of the ALTER TABLE action `head` ends in, past `[COLUMN] [IF [NOT] EXISTS]`, and whether COLUMN was
// written. None unless the word starts an action of the table's own.
fn action_verb<'a, 'b>(head: &'a [Lexeme<'b>], grammar: SqlGrammar) -> Option<(&'a Lexeme<'b>, bool)> {
    let actions = alter_table_actions(head)?;
    let actions = strip_words(actions, &["IF", "NOT", "EXISTS"]);
    let actions = strip_words(actions, &["IF", "EXISTS"]);
    let (actions, column) = match strip_word(actions, "COLUMN") {
        Some(rest) => (rest, true),
        None => (actions, false),
    };
    let (verb, before) = actions.split_last()?;
    starts_an_action(before, grammar).then_some((verb, column))
}

// Right after `[IF EXISTS] [ONLY] name [*] [ON CLUSTER c]`, or after the comma that ends another action where the
// engine takes several.
fn starts_an_action(before: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    if let Some((last, rest)) = before.split_last()
        && last.is_punct(",")
    {
        return matches!(
            grammar,
            SqlGrammar::PostgreSql | SqlGrammar::MySql | SqlGrammar::ClickHouse
        ) && innermost_open(before, rest.len(), grammar).is_none();
    }
    let rest = strip_on_cluster(before, grammar);
    let rest = match rest.split_last() {
        Some((star, name)) if star.is_punct("*") => name,
        _ => rest,
    };
    let Some(rest) = strip_qualified_name(rest) else {
        return false;
    };
    let rest = strip_word(rest, "ONLY").unwrap_or(rest);
    strip_words(rest, &["IF", "EXISTS"]).is_empty()
}

// SQL Server adds more columns after one ADD, each after a comma and none in parentheses. CQL takes several only in
// parentheses (Cassandra 5.0 `Parser.g`, alterTableStatement).
fn added_after_comma(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    if grammar != SqlGrammar::MsSql {
        return false;
    }
    let Some(actions) = alter_table_actions(rest) else {
        return false;
    };
    let Some(add) = last_add(actions) else {
        return false;
    };
    let (Some(before), Some(definitions)) = (actions.get(..add), actions.get(add + 1..)) else {
        return false;
    };
    starts_an_action(before, grammar) && only_definitions(definitions)
}

fn last_add(actions: &[Lexeme<'_>]) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, lexeme) in actions.iter().enumerate().rev() {
        match lexeme.kind {
            ScriptTokenKind::CloseParen => depth += 1,
            ScriptTokenKind::OpenParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && lexeme.is_word("ADD") => return Some(at),
            _ => {}
        }
    }
    None
}

// A SQL Server batch may start its next statement with no `;`, so the definitions an ADD lists end at a word that starts
// one. A CASE's ELSE and END are the definition's own.
fn only_definitions(definitions: &[Lexeme<'_>]) -> bool {
    let mut depth = 0_usize;
    let mut cases = 0_usize;
    for (at, lexeme) in definitions.iter().enumerate() {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => depth = depth.saturating_sub(1),
            ScriptTokenKind::Word if depth == 0 => {
                if lexeme.is_word("CASE") {
                    cases += 1;
                } else if lexeme.is_word("END") && cases > 0 {
                    cases -= 1;
                } else if !(lexeme.is_word("ELSE") && cases > 0) {
                    let before = at.checked_sub(1).and_then(|before| definitions.get(before));
                    if !in_definition(lexeme, before, definitions.get(at + 1)) {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    true
}

// Of the words that start a statement, those a column definition also holds: `ON DELETE SET NULL`, `ON UPDATE`,
// `DEFAULT 0 WITH VALUES`, `MASKED WITH (...)` and an index's `WITH (FILLFACTOR = 80)`.
fn in_definition(word: &Lexeme<'_>, before: Option<&Lexeme<'_>>, next: Option<&Lexeme<'_>>) -> bool {
    const STATEMENT_STARTS: [&str; 52] = [
        "ALTER",
        "BACKUP",
        "BEGIN",
        "BREAK",
        "BULK",
        "CHECKPOINT",
        "CLOSE",
        "COMMIT",
        "CONTINUE",
        "CREATE",
        "DBCC",
        "DEALLOCATE",
        "DECLARE",
        "DELETE",
        "DENY",
        "DISABLE",
        "DROP",
        "ELSE",
        "ENABLE",
        "END",
        "EXEC",
        "EXECUTE",
        "FETCH",
        "GOTO",
        "GRANT",
        "IF",
        "INSERT",
        "KILL",
        "MERGE",
        "OPEN",
        "PRINT",
        "RAISERROR",
        "READTEXT",
        "RECONFIGURE",
        "RESTORE",
        "RETURN",
        "REVERT",
        "REVOKE",
        "ROLLBACK",
        "SAVE",
        "SELECT",
        "SET",
        "SHUTDOWN",
        "THROW",
        "TRUNCATE",
        "UPDATE",
        "UPDATETEXT",
        "USE",
        "WAITFOR",
        "WHILE",
        "WITH",
        "WRITETEXT",
    ];
    let follows = |previous: &str| before.is_some_and(|before| before.is_word(previous));
    if word.is_word("DELETE") || word.is_word("UPDATE") {
        return follows("ON");
    }
    if word.is_word("SET") {
        return follows("DELETE") || follows("UPDATE");
    }
    // A period column's `GENERATED ALWAYS AS ROW END`, and a ledger table's TRANSACTION_ID END and SEQUENCE_NUMBER END.
    if word.is_word("END") {
        return follows("ROW") || follows("TRANSACTION_ID") || follows("SEQUENCE_NUMBER");
    }
    if word.is_word("WITH") {
        return next.is_some_and(|next| next.opens_group() || next.is_word("VALUES") || next.is_word("FILLFACTOR"));
    }
    !STATEMENT_STARTS.iter().any(|start| word.is_word(start))
}

// What follows the last `ALTER TABLE`, which a SQL Server batch may hold with no `;` before it.
fn alter_table_actions<'a, 'b>(lexemes: &'a [Lexeme<'b>]) -> Option<&'a [Lexeme<'b>]> {
    let at = lexemes
        .windows(2)
        .rposition(|pair| matches!(pair, [alter, table] if alter.is_word("ALTER") && table.is_word("TABLE")))?;
    lexemes.get(at + 2..)
}

// ClickHouse's `ON CLUSTER name` after a table's name.
fn strip_on_cluster<'a, 'b>(lexemes: &'a [Lexeme<'b>], grammar: SqlGrammar) -> &'a [Lexeme<'b>] {
    match lexemes {
        [rest @ .., on, cluster, name]
            if grammar == SqlGrammar::ClickHouse
                && on.is_word("ON")
                && cluster.is_word("CLUSTER")
                && (name.identifier().is_some() || name.kind == ScriptTokenKind::StringLiteral) =>
        {
            rest
        }
        _ => lexemes,
    }
}

fn ends_with_word(lexemes: &[Lexeme<'_>], word: &str) -> bool {
    lexemes.last().is_some_and(|last| last.is_word(word))
}

fn strip_word<'a, 'b>(lexemes: &'a [Lexeme<'b>], word: &str) -> Option<&'a [Lexeme<'b>]> {
    let (last, rest) = lexemes.split_last()?;
    last.is_word(word).then_some(rest)
}

fn strip_words<'a, 'b>(lexemes: &'a [Lexeme<'b>], words: &[&str]) -> &'a [Lexeme<'b>] {
    let Some(start) = lexemes.len().checked_sub(words.len()) else {
        return lexemes;
    };
    if words
        .iter()
        .zip(lexemes[start..].iter())
        .all(|(word, lexeme)| lexeme.is_word(word))
    {
        &lexemes[..start]
    } else {
        lexemes
    }
}

// `name` or `schema.name` off the end. A word the grammar reserves can still be a quoted name.
fn strip_qualified_name<'a, 'b>(lexemes: &'a [Lexeme<'b>]) -> Option<&'a [Lexeme<'b>]> {
    let mut rest = lexemes;
    let (name, before) = rest.split_last()?;
    name.identifier()?;
    rest = before;
    while let Some((dot, before_dot)) = rest.split_last() {
        if !dot.is_punct(".") {
            break;
        }
        let (part, before_part) = before_dot.split_last()?;
        part.identifier()?;
        rest = before_part;
    }
    Some(rest)
}

// `name.` names a table's columns when the statement knows the name and a schema's objects otherwise; `a.b.` may be
// either, and `a.b.c.` is table `b.c`. None after a string or a bracket.
fn after_dot(
    rest: &[Lexeme<'_>],
    tables: &TableMap,
    returning: Returning,
    statement: QuerySpan,
    grammar: SqlGrammar,
) -> Option<CompletionScope> {
    let (name, rest) = rest.split_last()?;
    let name = name.identifier()?;
    let open = open_groups(rest);
    // An upsert's `excluded` is the proposed row of the written table, whatever alias the table has, in the
    // statement's own DO UPDATE and not in a query there that names its own `excluded`, nor in RETURNING.
    let top_word = |at: usize, word: &str| {
        rest.get(at)
            .is_some_and(|lexeme| lexeme.is_word(word) && enclosing_group(rest, at).is_none())
    };
    let updates_on_conflict = (1..rest.len()).any(|at| {
        top_word(at - 1, "ON")
            && top_word(at, "CONFLICT")
            && (at + 1..rest.len()).any(|then| top_word(then, "DO") && top_word(then + 1, "UPDATE"))
    });
    let upsert = matches!(grammar, SqlGrammar::PostgreSql | SqlGrammar::Sqlite)
        && name.eq_ignore_ascii_case("excluded")
        && returning == Returning::Outside
        && updates_on_conflict;
    // In a query inside DO UPDATE the proposed row is a correlated name, after that query's own tables.
    let upsert_row = || upsert.then(|| tables.target(&open, &statement)).flatten();
    let first = match (returning, upsert && statement.branches.len() == 1) {
        (_, true) => tables.target(&open, &statement),
        (Returning::Target, false) => tables.lookup(&name, &open, &statement, Reach::Target),
        _ => None,
    };
    if let Some(table) = first.filter(|_| name_before_dot(rest).is_none()) {
        return Some(CompletionScope::Columns {
            tables: vec![table.clone()],
        });
    }
    if returning == Returning::Clause && name_before_dot(rest).is_none() {
        return Some(CompletionScope::Columns {
            tables: tables.written_as(&name).into_iter().collect(),
        });
    }
    Some(match name_before_dot(rest) {
        Some((schema, rest)) if name_before_dot(rest).is_some() => CompletionScope::Columns {
            tables: vec![TableRef::new(Some(schema), name)],
        },
        Some((qualifier, _)) => CompletionScope::Qualified { qualifier, name },
        // Only the subquery's own tables, then the changed table by its own name, reach a name in SQLite's RETURNING.
        None if returning == Returning::Subquery => {
            match tables
                .lookup_inside(&name, &open, &statement)
                .cloned()
                .or_else(|| tables.written_as(&name))
            {
                Some(table) => CompletionScope::Columns { tables: vec![table] },
                // A table of the outer statement, which RETURNING does not reach but under its own name.
                None if tables.lookup(&name, &open, &statement, Reach::Statement).is_some()
                    || tables.hides(&name, &open, &statement) =>
                {
                    CompletionScope::Columns { tables: Vec::new() }
                }
                None => CompletionScope::Objects { schema: Some(name) },
            }
        }
        None => match tables
            .lookup(&name, &open, &statement, Reach::Branch)
            .or_else(upsert_row)
        {
            Some(table) => CompletionScope::Columns {
                tables: vec![table.clone()],
            },
            // The statement reads the table only under its alias, so the name reaches neither it nor a table of that
            // name in the default schema.
            None if tables.hides(&name, &open, &statement) => CompletionScope::Columns { tables: Vec::new() },
            // An INSERT's target before a compound source, as in `INSERT INTO users AS u SELECT 1 UNION ALL SELECT 2
            // WHERE u.`, then a query beside the caret.
            None => match tables
                .lookup(&name, &open, &statement, Reach::Target)
                .or_else(|| tables.lookup_anywhere(&name, &statement))
            {
                Some(table) => CompletionScope::Columns {
                    tables: vec![table.clone()],
                },
                None => CompletionScope::Objects { schema: Some(name) },
            },
        },
    })
}

// How deep the query that names the entry sits among those around the caret, None for a query the caret is not in.
fn depth_of(entry: &TableEntry, open: &[usize]) -> Option<usize> {
    match entry.group {
        None => Some(0),
        Some(group) => open.iter().position(|&at| at == group).map(|at| at + 1),
    }
}

// Where the caret's query reads its tables: the statement between the semicolons around it, as a SQL Server batch
// holds several, and at each query level around the caret the branch of a UNION, INTERSECT or EXCEPT the caret is in.
struct QuerySpan {
    statement: Range<usize>,
    // Each level by the parenthesis that opens its query, None for the statement's top, with its branch.
    branches: Vec<(Option<usize>, Range<usize>)>,
}

// How far a lookup reads: the branch of each query level around the caret, or all of the statement those queries
// reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Branch,
    Statement,
    // The written table alone, wherever it stands in the statement.
    Target,
}

impl QuerySpan {
    fn within(&self, entry: &TableEntry, open: &[usize]) -> bool {
        self.statement.contains(&entry.at) && entry.group.is_none_or(|group| open.contains(&group))
    }

    // An entry in the branch of its own level around the caret, or in a query beside the caret within the top branch.
    fn near(&self, entry: &TableEntry) -> bool {
        match self.branches.iter().find(|(level, _)| *level == entry.group) {
            Some((_, branch)) => branch.contains(&entry.at),
            None => self.branches.first().is_some_and(|(_, top)| top.contains(&entry.at)),
        }
    }

    // An entry in the branch of its query level that holds the caret.
    fn reaches(&self, entry: &TableEntry, open: &[usize]) -> bool {
        match self.branches.iter().find(|(level, _)| *level == entry.group) {
            Some((_, branch)) => branch.contains(&entry.at),
            None => self.within(entry, open),
        }
    }
}

fn statement_span(before: &[Lexeme<'_>], after: &[Lexeme<'_>]) -> QuerySpan {
    let semicolon = |lexeme: &Lexeme<'_>| lexeme.kind == ScriptTokenKind::Semicolon;
    let start = before.iter().rposition(semicolon).map_or(0, |at| at + 1);
    let end = before.len() + after.iter().position(semicolon).unwrap_or(after.len());
    let all: Vec<&Lexeme<'_>> = before.iter().chain(after).collect();
    let mut levels: Vec<Option<usize>> = vec![None];
    levels.extend(
        open_groups(before)
            .into_iter()
            .filter(|&at| at >= start && opens_query(&all, at))
            .map(Some),
    );
    // Each level's branch is read around where the next level opens, the innermost's around the caret.
    let anchors = levels
        .iter()
        .skip(1)
        .map(|level| level.unwrap_or(before.len()))
        .chain([before.len()]);
    let branches = levels
        .iter()
        .zip(anchors)
        .map(|(&level, anchor)| (level, branch_around(&all, anchor, start..end)))
        .collect();
    QuerySpan {
        statement: start..end,
        branches,
    }
}

// A call's or an expression's parenthesis, as in `coalesce(a.|, 0)`, sits inside a branch.
fn opens_query(all: &[&Lexeme<'_>], at: usize) -> bool {
    all.get(at + 1)
        .is_some_and(|next| next.is_word("SELECT") || next.is_word("WITH"))
}

// The branch of the query level at `anchor`, between the set operators or the query's own parentheses around it.
fn branch_around(all: &[&Lexeme<'_>], anchor: usize, statement: Range<usize>) -> Range<usize> {
    // No grammar here reads MINUS as a set operator, and PostgreSQL takes it as a column name.
    const SET_OPERATORS: [&str; 3] = ["UNION", "INTERSECT", "EXCEPT"];
    // `c.union`, `AS union` and `:union` name a column, a label and a parameter, and ClickHouse's `* EXCEPT (id)`
    // leaves columns out.
    let set_operator = |at: usize| {
        let names = at
            .checked_sub(1)
            .and_then(|before| all.get(before))
            .is_some_and(|before| {
                before.is_word("AS")
                    || [".", ":", "@", "$", "#", "*"]
                        .iter()
                        .any(|sigil| before.is_punct(sigil))
            });
        !names && SET_OPERATORS.iter().any(|word| all[at].is_word(word))
    };
    let mut depth = 0_usize;
    let mut inside_expressions = 0_usize;
    let mut branch_start = statement.start;
    for (at, lexeme) in all.iter().enumerate().take(anchor).skip(statement.start).rev() {
        match lexeme.kind {
            ScriptTokenKind::CloseParen => depth += 1,
            ScriptTokenKind::OpenParen if depth == 0 && !opens_query(all, at) => inside_expressions += 1,
            ScriptTokenKind::OpenParen if depth == 0 => {
                branch_start = at + 1;
                break;
            }
            ScriptTokenKind::OpenParen => depth -= 1,
            _ if depth == 0 && set_operator(at) => {
                branch_start = at + 1;
                break;
            }
            _ => {}
        }
    }
    let mut depth = 0_usize;
    let mut branch_end = statement.end;
    for (at, lexeme) in all.iter().enumerate().take(statement.end).skip(anchor) {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen if depth == 0 && inside_expressions > 0 => inside_expressions -= 1,
            ScriptTokenKind::CloseParen if depth == 0 => {
                branch_end = at;
                break;
            }
            ScriptTokenKind::CloseParen => depth -= 1,
            _ if depth == 0 && set_operator(at) => {
                branch_end = at;
                break;
            }
            _ => {}
        }
    }
    branch_start..branch_end
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Returning {
    Outside,
    Clause,
    Subquery,
    // Another engine's RETURNING, which reads the written table by its alias first.
    Target,
}

// SQLite's RETURNING reads the changed table by its own name and not by its alias: on SQLite 3.54
// `UPDATE orders AS o SET total = 3 RETURNING orders.id` runs and `RETURNING o.id` fails.
// A call or a grouped expression in the clause keeps it; a subquery reads its own tables first.
fn returning_scope(before: &[Lexeme<'_>], grammar: SqlGrammar, tables: &TableMap) -> Returning {
    let clause = before.iter().enumerate().any(|(at, lexeme)| {
        // `:returning`, `@returning`, `$returning` and `#returning` name a parameter.
        let parameter = at
            .checked_sub(1)
            .and_then(|sigil| before.get(sigil))
            .is_some_and(|sigil| {
                sigil.end == lexeme.start && [":", "@", "$", "#"].iter().any(|text| sigil.is_punct(text))
            });
        lexeme.is_word("RETURNING") && !parameter && enclosing_group(before, at).is_none()
    });
    if !clause || !tables.writes() {
        return Returning::Outside;
    }
    let opens_query = |open: usize| {
        before
            .get(open + 1)
            .is_some_and(|first| QUERY_WORDS.iter().any(|word| first.is_word(word)))
    };
    match (grammar, open_groups(before).into_iter().any(opens_query)) {
        (SqlGrammar::Sqlite, true) => Returning::Subquery,
        (SqlGrammar::Sqlite, false) => Returning::Clause,
        (_, true) => Returning::Outside,
        (_, false) => Returning::Target,
    }
}

fn name_before_dot<'s, 'a>(lexemes: &'s [Lexeme<'a>]) -> Option<(String, &'s [Lexeme<'a>])> {
    let [rest @ .., name, dot] = lexemes else {
        return None;
    };
    if !dot.is_punct(".") {
        return None;
    }
    Some((name.identifier()?, rest))
}

fn relation_word(lexemes: &[Lexeme<'_>], index: usize, grammar: SqlGrammar) -> Option<&'static str> {
    let lexeme = lexemes.get(index)?;
    let word = RELATION_WORDS.into_iter().find(|word| lexeme.is_word(word))?;
    match word {
        "FROM" => from_names_tables(lexemes, index).then_some(word),
        "STRAIGHT_JOIN" => joins_straight(lexemes, index, grammar).then_some(word),
        _ => Some(word),
    }
}

// MySQL's STRAIGHT_JOIN joins after a FROM of its own SELECT, and among SELECT's modifiers only orders the join.
fn joins_straight(lexemes: &[Lexeme<'_>], index: usize, grammar: SqlGrammar) -> bool {
    let group = enclosing_group(lexemes, index);
    let after_dot = index
        .checked_sub(1)
        .and_then(|before| lexemes.get(before))
        .is_some_and(|before| before.is_punct("."));
    let nearest = (0..index).rev().find_map(|at| {
        let lexeme = lexemes.get(at)?;
        let starts = lexeme.is_word("FROM") || lexeme.is_word("SELECT");
        (starts && enclosing_group(lexemes, at) == group).then_some(lexeme)
    });
    grammar == SqlGrammar::MySql && !after_dot && nearest.is_some_and(|word| word.is_word("FROM"))
}

// A FROM that ends `IS DISTINCT FROM` or sits in a call such as `EXTRACT(YEAR FROM created_at)` names no table.
fn from_names_tables(lexemes: &[Lexeme<'_>], index: usize) -> bool {
    let follows_distinct = index
        .checked_sub(1)
        .and_then(|before| lexemes.get(before))
        .is_some_and(|before| before.is_word("DISTINCT"));
    if follows_distinct {
        return false;
    }
    match enclosing_group(lexemes, index) {
        None => true,
        Some(open) => lexemes
            .get(open + 1)
            .is_some_and(|first| QUERY_WORDS.iter().any(|word| first.is_word(word))),
    }
}

fn enclosing_group(lexemes: &[Lexeme<'_>], index: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, lexeme) in lexemes.get(..index)?.iter().enumerate().rev() {
        match lexeme.kind {
            ScriptTokenKind::CloseParen => depth += 1,
            ScriptTokenKind::OpenParen if depth == 0 => return Some(at),
            ScriptTokenKind::OpenParen => depth -= 1,
            _ => {}
        }
    }
    None
}

// The `(`, `[` or `{` still open before `index`, the innermost, or CQL's `<` around a type's arguments.
fn innermost_open(lexemes: &[Lexeme<'_>], index: usize, grammar: SqlGrammar) -> Option<usize> {
    let angles = grammar == SqlGrammar::Cql;
    let mut depth = 0_usize;
    for (at, lexeme) in lexemes.get(..index)?.iter().enumerate().rev() {
        let (opens, closes) = lexeme.brackets(angles);
        depth += closes;
        if opens > depth {
            return Some(at);
        }
        depth -= opens;
    }
    None
}

// The `(` still open at the end of `lexemes`, outermost first.
fn open_groups(lexemes: &[Lexeme<'_>]) -> Vec<usize> {
    let mut open = Vec::new();
    for (at, lexeme) in lexemes.iter().enumerate() {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => open.push(at),
            ScriptTokenKind::CloseParen => {
                open.pop();
            }
            _ => {}
        }
    }
    open
}

// Whether a comma continues the table list of a FROM clause.
fn in_from_list(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    for (index, lexeme) in rest.iter().enumerate().rev() {
        if lexeme.is_word("FROM") {
            return from_names_tables(rest, index);
        }
        let part_of_list = lexeme.is_punct(",")
            || lexeme.is_punct(".")
            || lexeme.is_word("AS")
            || (lexeme.identifier().is_some() && !lexeme.is_keyword(grammar));
        if !part_of_list {
            return false;
        }
    }
    false
}

// Every table `text` names, in the order its statements name them.
pub fn tables_named(text: &str, grammar: SqlGrammar, settings: LexicalSettings) -> Vec<TableRef> {
    let plan = ScriptPlan::build(text, grammar, settings);
    let mut tables: Vec<TableRef> = Vec::new();
    for statement in plan.statements() {
        let lexemes: Vec<Lexeme<'_>> = plan
            .tokens(statement.range.clone())
            .filter(|token| !token.kind.is_trivia() && token.kind != ScriptTokenKind::ExecutableMarker)
            .filter_map(|token| Lexeme::new(text, token))
            .collect();
        for table in TableMap::collect(&lexemes, grammar).in_order() {
            if !tables.contains(&table) {
                tables.push(table);
            }
        }
    }
    tables
}

// The tables a statement names, each under its alias or, with none, its own name.
#[derive(Debug, Default)]
struct TableMap {
    entries: Vec<TableEntry>,
}

// `group` is the `(` the reference sits in, None at the statement's top, so a subquery's alias shadows an outer one.
#[derive(Debug)]
struct TableEntry {
    key: String,
    table: TableRef,
    group: Option<usize>,
    // The table the statement writes, which SQLite's RETURNING reads.
    target: bool,
    // Where the relation word that names it stands.
    at: usize,
    // Whether the table's own name still reaches it. Every engine hides it behind an alias, but a word read as an
    // alias without AS may be a clause this reading does not know, such as MySQL's `LOCK IN SHARE MODE`, so only an
    // alias after AS hides it.
    name_reaches: bool,
}

impl TableMap {
    // Every relation word starts a reference, those in a subquery too, so a caret in the subquery sees its tables.
    fn collect(lexemes: &[Lexeme<'_>], grammar: SqlGrammar) -> Self {
        let mut map = Self::default();
        for index in 0..lexemes.len() {
            let Some(keyword) = relation_word(lexemes, index, grammar) else {
                continue;
            };
            let mut at = index + 1;
            loop {
                if lexemes.get(at).is_some_and(|next| next.is_word("ONLY")) {
                    at += 1;
                }
                // SQLite's `UPDATE OR IGNORE orders`.
                if keyword == "UPDATE" && lexemes.get(at).is_some_and(|next| next.is_word("OR")) {
                    at += 2;
                }
                let table = if lexemes.get(at).is_some_and(Lexeme::opens_group) {
                    at = after_group(lexemes, at);
                    None
                } else {
                    let Some((table, next)) = table_ref_at(lexemes, at, grammar) else {
                        break;
                    };
                    at = next;
                    // A set-returning call in FROM is not a table, and its arguments are no alias.
                    let called = lexemes.get(at).is_some_and(Lexeme::opens_group);
                    if called && matches!(keyword, "FROM" | "JOIN" | "STRAIGHT_JOIN") {
                        at = after_group(lexemes, at);
                        None
                    } else {
                        Some(table)
                    }
                };
                // MySQL's `orders PARTITION (p0) o` names partitions before the alias. PostgreSQL takes
                // `orders partition (id, total)`, an alias with its column names.
                if grammar == SqlGrammar::MySql
                    && lexemes.get(at).is_some_and(|word| word.is_word("PARTITION"))
                    && lexemes.get(at + 1).is_some_and(Lexeme::opens_group)
                {
                    at = after_group(lexemes, at + 1);
                }
                let explicit = lexemes.get(at).is_some_and(|word| word.is_word("AS"));
                let (alias, next) = alias_at(lexemes, at, grammar);
                at = next;
                if let Some(table) = table {
                    let group = enclosing_group(lexemes, index);
                    let deletes = keyword == "FROM"
                        && index
                            .checked_sub(1)
                            .and_then(|before| lexemes.get(before))
                            .is_some_and(|before| before.is_word("DELETE"));
                    let target = group.is_none() && (matches!(keyword, "UPDATE" | "INTO") || deletes);
                    map.insert(TableEntry {
                        at: index,
                        name_reaches: alias.is_none() || !explicit,
                        key: alias.unwrap_or_else(|| table.name.clone()),
                        table,
                        group,
                        target,
                    });
                }
                if keyword == "FROM" && lexemes.get(at).is_some_and(|next| next.is_punct(",")) {
                    at += 1;
                    continue;
                }
                break;
            }
        }
        map
    }

    // The key is the alias when there is one.
    fn insert(&mut self, entry: TableEntry) {
        self.entries.push(entry);
    }

    // As written first, then ignoring case, the way an unquoted name is read, from the innermost query around the
    // caret that names it. `open` holds the `(` around the caret, outermost first.
    // A name as written before one ignoring case, the way an unquoted name is read; then the innermost query around the
    // caret that names it; there an alias before a table's own name behind an alias without AS.
    fn lookup(&self, name: &str, open: &[usize], span: &QuerySpan, reach: Reach) -> Option<&TableRef> {
        let folded = name.to_lowercase();
        // A quoted `"C"` is not `c`, so a name as written wins at any depth over one that only folds to it.
        let rank = |entry: &TableEntry| {
            if entry.key == name {
                Some(0)
            } else if entry.name_reaches && entry.table.name == name {
                Some(1)
            } else if entry.key.to_lowercase() == folded {
                Some(2)
            } else {
                (entry.name_reaches && entry.table.name.to_lowercase() == folded).then_some(3)
            }
        };
        let mut found: Option<(bool, usize, u8, &TableRef)> = None;
        for entry in &self.entries {
            let (Some(rank), Some(depth)) = (rank(entry), depth_of(entry, open)) else {
                continue;
            };
            let reaches = match reach {
                Reach::Branch => span.reaches(entry, open),
                Reach::Statement => span.within(entry, open),
                Reach::Target => entry.target && span.within(entry, open),
            };
            if !reaches {
                continue;
            }
            let exact = rank < 2;
            let better = found.is_none_or(|(best_exact, best, best_rank, _)| {
                (exact, depth, std::cmp::Reverse(rank)) > (best_exact, best, std::cmp::Reverse(best_rank))
            });
            if better {
                found = Some((exact, depth, rank, &entry.table));
            }
        }
        found.map(|(_, _, _, table)| table)
    }

    // A reference from a query the caret is not in, as in text still being written.
    // It stays in the caret's statement and branch, so another branch's alias never answers.
    fn lookup_anywhere(&self, name: &str, span: &QuerySpan) -> Option<&TableRef> {
        let folded = name.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| span.near(entry))
            .find(|entry| {
                entry.key.to_lowercase() == folded || (entry.name_reaches && entry.table.name.to_lowercase() == folded)
            })
            .map(|entry| &entry.table)
    }

    // A reference from a query around the caret, never the statement's top.
    fn lookup_inside(&self, name: &str, open: &[usize], span: &QuerySpan) -> Option<&TableRef> {
        let folded = name.to_lowercase();
        let inside =
            |entry: &TableEntry| entry.group.is_some_and(|group| open.contains(&group)) && span.reaches(entry, open);
        self.nearest(open, |entry| inside(entry) && entry.key.to_lowercase() == folded)
            .or_else(|| {
                self.nearest(open, |entry| {
                    inside(entry) && entry.name_reaches && entry.table.name.to_lowercase() == folded
                })
            })
    }

    // The statement reads a table of this name only under the alias it gave it after AS, in the query around the caret
    // or one it sits in.
    fn hides(&self, name: &str, open: &[usize], span: &QuerySpan) -> bool {
        let folded = name.to_lowercase();
        self.entries
            .iter()
            .any(|entry| !entry.name_reaches && span.reaches(entry, open) && entry.table.name.to_lowercase() == folded)
    }

    fn target(&self, open: &[usize], span: &QuerySpan) -> Option<&TableRef> {
        self.entries
            .iter()
            .find(|entry| entry.target && span.within(entry, open))
            .map(|entry| &entry.table)
    }

    fn writes(&self) -> bool {
        self.entries.iter().any(|entry| entry.target)
    }

    // The table the statement writes, by its own name whatever its alias.
    fn written_as(&self, name: &str) -> Option<TableRef> {
        let folded = name.to_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.target && entry.table.name.to_lowercase() == folded)
            .map(|entry| entry.table.clone())
    }

    fn nearest(&self, open: &[usize], named: impl Fn(&TableEntry) -> bool) -> Option<&TableRef> {
        let mut found: Option<(usize, &TableRef)> = None;
        for entry in self.entries.iter().filter(|entry| named(entry)) {
            let Some(depth) = depth_of(entry, open) else {
                continue;
            };
            if found.is_none_or(|(best, _)| depth > best) {
                found = Some((depth, &entry.table));
            }
        }
        found.map(|(_, table)| table)
    }

    fn general(&self) -> CompletionScope {
        CompletionScope::General {
            tables_in_statement: self.in_order(),
        }
    }

    fn in_order(&self) -> Vec<TableRef> {
        let mut tables: Vec<TableRef> = Vec::new();
        for entry in &self.entries {
            if !tables.contains(&entry.table) {
                tables.push(entry.table.clone());
            }
        }
        tables
    }
}

// `name`, `schema.name` or `catalog.schema.name` at `index`, and the index after it.
fn table_ref_at(lexemes: &[Lexeme<'_>], index: usize, grammar: SqlGrammar) -> Option<(TableRef, usize)> {
    let mut parts = Vec::new();
    let mut at = index;
    let mut dot: Option<&Lexeme<'_>> = None;
    loop {
        let lexeme = lexemes.get(at)?;
        // A table may take a word the grammar lists for completion, such as `count`, but not a reserved one, unless
        // the engine reads any word after a qualifier as a name.
        let named_after_dot = dot.is_some_and(|dot| names_after_dot(lexeme, dot, grammar));
        if !named_after_dot && !lexeme.names_a_table(grammar) {
            break;
        }
        parts.push(lexeme.identifier()?);
        at += 1;
        match lexemes.get(at) {
            Some(next) if next.is_punct(".") => {
                dot = Some(next);
                at += 1;
            }
            _ => break,
        }
    }
    let name = parts.pop()?;
    Some((TableRef::new(parts.pop(), name), at))
}

// PostgreSQL and DuckDB read any word after a qualifier's dot as a name, `app.order` too (measured on PostgreSQL 18
// and DuckDB 2.0). MySQL does only for a word that starts right at the dot (`MY_LEX_IDENT_SEP` in `sql/sql_lex.cc`), so
// `app. order` is a keyword there. SQLite refuses `main.order`.
fn names_after_dot(word: &Lexeme<'_>, dot: &Lexeme<'_>, grammar: SqlGrammar) -> bool {
    match grammar {
        SqlGrammar::PostgreSql | SqlGrammar::DuckDb => true,
        SqlGrammar::MySql => word.start == dot.end,
        _ => false,
    }
}

fn after_group(lexemes: &[Lexeme<'_>], index: usize) -> usize {
    let mut depth = 0_usize;
    for (at, lexeme) in lexemes.iter().enumerate().skip(index) {
        match lexeme.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    lexemes.len()
}

fn alias_at(lexemes: &[Lexeme<'_>], index: usize, grammar: SqlGrammar) -> (Option<String>, usize) {
    let Some(lexeme) = lexemes.get(index) else {
        return (None, index);
    };
    if lexeme.is_word("AS") {
        let alias = lexemes.get(index + 1).and_then(Lexeme::identifier);
        return (alias, index + 2);
    }
    match lexeme.identifier() {
        Some(_) if starts_a_table_hint(lexemes, index) => (None, index),
        Some(_) if lexeme.is_word("STRAIGHT_JOIN") && grammar == SqlGrammar::MySql => (None, index),
        Some(alias) if !lexeme.is_keyword(grammar) => (Some(alias), index + 1),
        _ => (None, index),
    }
}

// MySQL's `FORCE INDEX (i)`, `USE INDEX` and `IGNORE INDEX`, and SQLite's `INDEXED BY i`, which follow a table where an
// alias could stand.
fn starts_a_table_hint(lexemes: &[Lexeme<'_>], index: usize) -> bool {
    let word_at = |at: usize, word: &str| lexemes.get(at).is_some_and(|lexeme| lexeme.is_word(word));
    ["FORCE", "USE", "IGNORE"]
        .iter()
        .any(|hint| word_at(index, hint) && ["INDEX", "KEY"].iter().any(|key| word_at(index + 1, key)))
        || (word_at(index, "INDEXED") && word_at(index + 1, "BY"))
}

// The statement the caret is in or just after, unless a terminator already ended it.
fn statement_around(plan: &ScriptPlan, cursor: usize) -> Option<Range<usize>> {
    let statement = plan.statement_at(cursor)?;
    if cursor <= statement.range.end {
        return Some(statement.range.clone());
    }
    let ended = plan
        .tokens(statement.range.end..cursor)
        .any(|token| matches!(token.kind, ScriptTokenKind::Semicolon | ScriptTokenKind::Directive));
    (!ended).then_some(statement.range.start..cursor)
}

// A line comment and an unclosed construct run to their end, so the end counts as inside; a closed quote ends before
// its last character; a number holds the caret up to and just after its decimal point. A word holds the caret where the
// word a proposal replaces starts after the token does, as in `@u.2` or `a$b`, where only the end would be replaced.
fn encloses(token: &ScriptToken, text: &str, cursor: usize) -> bool {
    let inside = token.range.start < cursor && cursor < token.range.end;
    let at_open_end = token.range.start < cursor && cursor == token.range.end;
    match token.kind {
        ScriptTokenKind::LineComment | ScriptTokenKind::Unterminated | ScriptTokenKind::Directive => {
            inside || at_open_end
        }
        ScriptTokenKind::Number => {
            inside
                || (at_open_end
                    && text
                        .get(token.range.clone())
                        .is_some_and(|number| number.ends_with('.')))
        }
        ScriptTokenKind::Word => (inside || at_open_end) && word_start(text, cursor) > token.range.start,
        ScriptTokenKind::StringLiteral
        | ScriptTokenKind::QuotedIdentifier
        | ScriptTokenKind::DollarQuoted
        | ScriptTokenKind::BlockComment
        | ScriptTokenKind::ExecutableMarker => inside,
        _ => false,
    }
}

fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

#[derive(Debug)]
struct Lexeme<'a> {
    kind: ScriptTokenKind,
    text: &'a str,
    start: usize,
    end: usize,
}

impl<'a> Lexeme<'a> {
    fn new(source: &'a str, token: ScriptToken) -> Option<Self> {
        Some(Self {
            kind: token.kind,
            text: source.get(token.range.clone())?,
            start: token.range.start,
            end: token.range.end,
        })
    }

    fn is_word(&self, word: &str) -> bool {
        self.kind == ScriptTokenKind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn is_punct(&self, punct: &str) -> bool {
        self.kind == ScriptTokenKind::Punct && self.text == punct
    }

    fn opens_group(&self) -> bool {
        self.kind == ScriptTokenKind::OpenParen
    }

    // How many brackets this opens and closes; `angles` counts `<` and `>`, so `>>` closes two.
    fn brackets(&self, angles: bool) -> (usize, usize) {
        let all = |c: char| self.kind == ScriptTokenKind::Punct && self.text.chars().all(|found| found == c);
        match self.kind {
            ScriptTokenKind::OpenParen => (1, 0),
            ScriptTokenKind::CloseParen => (0, 1),
            _ if self.is_punct("[") || self.is_punct("{") => (1, 0),
            _ if self.is_punct("]") || self.is_punct("}") => (0, 1),
            _ if angles && all('<') => (self.text.len(), 0),
            _ if angles && all('>') => (0, self.text.len()),
            _ => (0, 0),
        }
    }

    fn is_keyword(&self, grammar: SqlGrammar) -> bool {
        self.kind == ScriptTokenKind::Word
            && (grammar.keywords().any(|keyword| self.is_word(keyword))
                || CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
    }

    // SQLite's `FROM window w` names a table, where WINDOW elsewhere starts a clause.
    fn names_a_table(&self, grammar: SqlGrammar) -> bool {
        // MySQL's `INTO @saved` writes a user variable, which the lexer reads as one word.
        let user_variable = grammar == SqlGrammar::MySql && self.text.starts_with('@');
        self.kind != ScriptTokenKind::Word
            || (!user_variable && grammar.takes_keyword_as_name(self.text))
            || (!user_variable
                && !grammar.is_reserved(self.text)
                && !CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
    }

    fn identifier(&self) -> Option<String> {
        match self.kind {
            ScriptTokenKind::Word => Some(self.text.to_owned()),
            ScriptTokenKind::QuotedIdentifier => Some(unquote(self.text)),
            _ => None,
        }
    }
}

fn unquote(text: &str) -> String {
    let close = match text.chars().next() {
        Some('"') => '"',
        Some('`') => '`',
        Some('[') => ']',
        _ => return text.to_owned(),
    };
    let inner = text
        .get(1..text.len().saturating_sub(close.len_utf8()))
        .unwrap_or_default();
    inner.replace(&format!("{close}{close}"), &close.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The scope at the `|` in `marked`.
    fn scope_in(grammar: SqlGrammar, marked: &str) -> Option<CompletionScope> {
        let cursor = marked.find('|').expect("a cursor mark");
        let text = marked.replacen('|', "", 1);
        analyze(&text, cursor, grammar, LexicalSettings::default_for(grammar))
    }

    fn scope(marked: &str) -> Option<CompletionScope> {
        scope_in(SqlGrammar::PostgreSql, marked)
    }

    fn table(schema: Option<&str>, name: &str) -> TableRef {
        TableRef::new(schema.map(str::to_owned), name)
    }

    fn columns(tables: Vec<TableRef>) -> Option<CompletionScope> {
        Some(CompletionScope::Columns { tables })
    }

    fn general(tables: Vec<TableRef>) -> Option<CompletionScope> {
        Some(CompletionScope::General {
            tables_in_statement: tables,
        })
    }

    const OBJECTS: Option<CompletionScope> = Some(CompletionScope::Objects { schema: None });

    #[test]
    fn every_statements_tables_are_named_once_in_order() {
        let text = "SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id;\nUPDATE sales.orders SET x = 1;\nSELECT 1 FROM orders;";

        let tables = tables_named(
            text,
            SqlGrammar::PostgreSql,
            LexicalSettings::default_for(SqlGrammar::PostgreSql),
        );

        assert_eq!(
            tables,
            [
                table(None, "orders"),
                table(None, "customers"),
                table(Some("sales"), "orders")
            ]
        );
    }

    #[test]
    fn after_from_suggests_objects() {
        assert_eq!(scope("SELECT * FROM |"), OBJECTS);
        assert_eq!(scope("SELECT * FROM us|"), OBJECTS);
        assert_eq!(scope("select * from users u join |"), OBJECTS);
        assert_eq!(scope("SELECT * FROM users u, |"), OBJECTS);
        assert_eq!(scope("INSERT INTO |"), OBJECTS);
        assert_eq!(scope("UPDATE |"), OBJECTS);
    }

    #[test]
    fn alias_dot_suggests_that_tables_columns() {
        assert_eq!(scope("SELECT u.| FROM users u"), columns(vec![table(None, "users")]));
        assert_eq!(
            scope("SELECT u.na| FROM public.users AS u"),
            columns(vec![table(Some("public"), "users")])
        );
        assert_eq!(scope("SELECT users.| FROM users"), columns(vec![table(None, "users")]));
        assert_eq!(scope("SELECT t1.| FROM t1"), columns(vec![table(None, "t1")]));
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "SELECT shop.dbo.users.| FROM x"),
            columns(vec![table(Some("dbo"), "users")])
        );
    }

    #[test]
    fn a_two_part_prefix_is_a_table_or_a_databases_schema() {
        assert_eq!(
            scope("SELECT public.users.| FROM x"),
            Some(CompletionScope::Qualified {
                qualifier: "public".to_owned(),
                name: "users".to_owned()
            })
        );
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "SELECT * FROM shop.dbo.|"),
            Some(CompletionScope::Qualified {
                qualifier: "shop".to_owned(),
                name: "dbo".to_owned()
            })
        );
    }

    #[test]
    fn a_dot_after_no_name_proposes_nothing() {
        assert_eq!(scope("SELECT * FROM items WHERE price > 0.|"), None);
        assert_eq!(scope("SELECT * FROM items WHERE price > 0.|5"), None);
        assert_eq!(scope("SELECT * FROM items WHERE price > .|"), None);
        assert_eq!(scope("SELECT 'a'.|"), None);
        assert_eq!(scope("SELECT (1).|"), None);
    }

    #[test]
    fn schema_dot_suggests_schema_objects() {
        assert_eq!(
            scope("SELECT * FROM sales.|"),
            Some(CompletionScope::Objects {
                schema: Some("sales".to_owned())
            })
        );
        assert_eq!(
            scope("SELECT * FROM sales.ord|"),
            Some(CompletionScope::Objects {
                schema: Some("sales".to_owned())
            })
        );
    }

    #[test]
    fn quoted_alias_is_unquoted() {
        assert_eq!(
            scope("SELECT \"Đơn\".| FROM \"Order \"\"Items\"\"\" AS \"Đơn\""),
            columns(vec![table(None, "Order \"Items\"")])
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT o.| FROM `shop`.`order items` o"),
            columns(vec![table(Some("shop"), "order items")])
        );
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "SELECT o.| FROM [dbo].[order]]s] o"),
            columns(vec![table(Some("dbo"), "order]s")])
        );
    }

    #[test]
    fn join_aliases_collected() {
        let text = "SELECT | FROM users u JOIN sales.orders o ON o.user_id = u.id LEFT JOIN items ON true";
        assert_eq!(
            scope(text),
            general(vec![
                table(None, "users"),
                table(Some("sales"), "orders"),
                table(None, "items")
            ])
        );
        assert_eq!(
            scope("SELECT * FROM users u JOIN orders o ON o.| = u.id"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope("SELECT * FROM users U WHERE u.|"),
            columns(vec![table(None, "users")]),
            "an unquoted alias is matched without case"
        );
    }

    #[test]
    fn a_subquerys_alias_shadows_the_outer_one_and_the_outer_stays_visible() {
        assert_eq!(
            scope("SELECT * FROM users u WHERE EXISTS (SELECT 1 FROM orders u WHERE u.|)"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope("SELECT * FROM users u WHERE EXISTS (SELECT 1 FROM orders o WHERE o.user_id = u.|)"),
            columns(vec![table(None, "users")])
        );
        assert_eq!(
            scope("SELECT u.| FROM users u WHERE EXISTS (SELECT 1 FROM orders u)"),
            columns(vec![table(None, "users")])
        );
    }

    #[test]
    fn a_table_may_take_a_word_that_is_not_reserved() {
        assert_eq!(scope("SELECT c.| FROM count c"), columns(vec![table(None, "count")]));
        assert_eq!(
            scope("SELECT * FROM where |"),
            general(Vec::new()),
            "a reserved word was taken for a table"
        );
    }

    #[test]
    fn dollar_quoted_text_is_not_analyzed() {
        assert_eq!(scope("SELECT $$ FROM $$ |"), general(Vec::new()));
        assert_eq!(scope("SELECT $$ FROM |$$"), None);
        assert_eq!(scope("SELECT $$ FROM |"), None);
        assert_eq!(
            scope("CREATE FUNCTION f() RETURNS int AS $body$ SELECT * FROM | $body$ LANGUAGE sql"),
            None
        );
    }

    #[test]
    fn a_mysql_executable_comment_is_code() {
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT * FROM orders /*! AS */ o WHERE o.|"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(scope_in(SqlGrammar::MySql, "SELECT /*!40|1 x */ 1"), None);
    }

    #[test]
    fn strings_and_comments_are_not_completed() {
        assert_eq!(scope("SELECT 'FROM |'"), None);
        assert_eq!(scope("SELECT 1 -- FROM |"), None);
        assert_eq!(scope("SELECT /* FROM | */ 1"), None);
        assert_eq!(scope("SELECT \"us|"), None);
        assert_eq!(scope("SELECT 'a' |"), general(Vec::new()));
    }

    #[test]
    fn a_new_statement_starts_after_the_terminator() {
        assert_eq!(scope("SELECT * FROM users;\n|"), general(Vec::new()));
        assert_eq!(scope("SELECT * FROM users;\nsel|"), general(Vec::new()));
        assert_eq!(
            scope("SELECT * FROM users u WHERE |;\nSELECT 2"),
            general(vec![table(None, "users")])
        );
    }

    #[test]
    fn a_comma_outside_from_is_not_a_table_list() {
        assert_eq!(scope("SELECT a, | FROM users"), general(vec![table(None, "users")]));
        assert_eq!(
            scope("SELECT * FROM users WHERE a IN (1, |)"),
            general(vec![table(None, "users")])
        );
    }

    #[test]
    fn a_from_after_distinct_or_inside_a_call_names_no_table() {
        let orders = || general(vec![table(None, "orders")]);
        assert_eq!(scope("SELECT * FROM orders WHERE a IS DISTINCT FROM |"), orders());
        assert_eq!(scope("SELECT * FROM orders WHERE a IS NOT DISTINCT FROM |"), orders());
        assert_eq!(scope("SELECT EXTRACT(YEAR FROM |) FROM orders"), orders());
        assert_eq!(scope("SELECT SUBSTRING(name FROM |) FROM orders"), orders());
        assert_eq!(scope("SELECT TRIM(BOTH ' ' FROM |) FROM orders"), orders());
        assert_eq!(scope("SELECT TRIM(FROM |) FROM orders"), orders());
        assert_eq!(
            scope("SELECT EXTRACT(YEAR FROM created_at) FROM orders WHERE |"),
            orders(),
            "a call's argument was taken for a table"
        );
        assert_eq!(scope("SELECT * FROM orders WHERE id IN (SELECT id FROM |"), OBJECTS);
        assert_eq!(scope("SELECT EXISTS(SELECT 1 FROM |"), OBJECTS);
        assert_eq!(scope("WITH gone AS (DELETE FROM |"), OBJECTS);
    }

    #[test]
    fn a_call_or_subquery_in_from_is_not_a_table() {
        assert_eq!(
            scope("SELECT | FROM generate_series(1, 3) g, users"),
            general(vec![table(None, "users")])
        );
        assert_eq!(
            scope("SELECT | FROM (SELECT * FROM orders) o, users"),
            general(vec![table(None, "users"), table(None, "orders")])
        );
        assert_eq!(scope("INSERT INTO users (|"), general(vec![table(None, "users")]));
    }

    #[test]
    fn a_multibyte_cursor_does_not_split_a_character() {
        let text = "SELECT * FROM đơn";
        let inside_a_character = text.len() - 2;

        let scope = analyze(
            text,
            inside_a_character,
            SqlGrammar::PostgreSql,
            LexicalSettings::default_for(SqlGrammar::PostgreSql),
        );

        assert_eq!(scope, OBJECTS);
    }

    #[test]
    fn only_a_place_that_takes_a_name_asks_for_one_by_itself() {
        assert!(scope("SELECT * FROM |").is_some_and(|scope| scope.names_a_place()));
        assert!(scope("SELECT u.| FROM users u").is_some_and(|scope| scope.names_a_place()));
        assert!(scope("SELECT * FROM sales.|").is_some_and(|scope| scope.names_a_place()));
        assert!(!scope("SELECT |").is_some_and(|scope| scope.names_a_place()));
        assert!(!scope("SELECT 1;\n|").is_some_and(|scope| scope.names_a_place()));
        assert!(scope("CREATE TABLE users (name |").is_some_and(|scope| scope.names_a_place()));
    }

    #[test]
    fn a_column_definition_suggests_its_type() {
        const NEW: Option<ColumnSlot> = Some(ColumnSlot::NEW);
        const CHANGED: Option<ColumnSlot> = Some(ColumnSlot::CHANGED);
        let slot = |marked: &str| slot_at(SqlGrammar::PostgreSql, marked);

        assert_eq!(slot("CREATE TABLE users (name |"), NEW);
        assert_eq!(slot("CREATE TABLE users (\n    applications TE|"), NEW);
        assert_eq!(slot("CREATE TABLE users (name VARCHAR|"), NEW);
        assert_eq!(slot("CREATE TABLE users (user_id INT, name |"), NEW);
        assert_eq!(slot("CREATE TEMPORARY TABLE IF NOT EXISTS public.users (name |"), NEW);
        assert_eq!(slot("CREATE OR REPLACE TABLE users (name |"), NEW);
        assert_eq!(slot("CREATE UNLOGGED TABLE users (name |"), NEW);
        assert_eq!(slot_at(SqlGrammar::MsSql, "CREATE COLUMN TABLE users (name |"), NEW);
        assert_eq!(slot("ALTER TABLE users ADD COLUMN name |"), NEW);
        assert_eq!(slot("ALTER TABLE users ADD COLUMN IF NOT EXISTS name |"), NEW);
        assert_eq!(slot("ALTER TABLE users ADD name VARC|"), NEW);
        assert_eq!(slot("ALTER TABLE users ALTER COLUMN name TYPE |"), CHANGED);
        assert_eq!(slot("ALTER TABLE users ALTER name TYPE |"), CHANGED);
        assert_eq!(slot("ALTER TABLE users ALTER COLUMN name SET DATA TYPE |"), CHANGED);
        assert_eq!(slot("ALTER TABLE users ALTER COLUMN \"type\" SET DATA TYPE |"), CHANGED);
        assert_eq!(
            slot_at(SqlGrammar::MySql, "ALTER TABLE users MODIFY COLUMN name |"),
            CHANGED
        );
        assert_eq!(
            slot_at(SqlGrammar::MySql, "ALTER TABLE users CHANGE old_name new_name |"),
            CHANGED
        );
        assert_eq!(
            slot_at(SqlGrammar::MsSql, "ALTER TABLE users ALTER COLUMN name |"),
            CHANGED
        );
        assert_eq!(slot_at(SqlGrammar::MsSql, "ALTER TABLE users ALTER (name |"), CHANGED);
        assert_eq!(slot_at(SqlGrammar::MsSql, "ALTER TABLE users ADD (name |"), NEW);

        assert_eq!(scope("CREATE TABLE users (|"), general(vec![table(None, "users")]));
        assert_eq!(
            scope("CREATE TABLE users (name TEXT |"),
            general(vec![table(None, "users")])
        );
        assert_eq!(scope("SELECT TE|"), general(Vec::new()));
        assert_eq!(scope("INSERT INTO users (name |"), general(vec![table(None, "users")]));
        assert_eq!(
            scope("ALTER TABLE users DROP COLUMN name |"),
            general(vec![table(None, "users")])
        );
        assert_eq!(
            scope("ALTER TABLE users DROP COLUMN type |"),
            general(vec![table(None, "users")])
        );
        assert_eq!(
            scope("ALTER TABLE users RENAME TO type |"),
            general(vec![table(None, "users")])
        );
        assert_eq!(
            scope("ALTER TABLE users SET SCHEMA type |"),
            general(vec![table(None, "users")])
        );
        assert_eq!(
            scope("ALTER TABLE users RENAME COLUMN old TO type |"),
            general(vec![table(None, "users")])
        );
    }

    fn takes_type(grammar: SqlGrammar, marked: &str) -> bool {
        matches!(scope_in(grammar, marked), Some(CompletionScope::ColumnType { .. }))
    }

    #[test]
    fn a_column_may_take_a_completed_keyword_as_its_name() {
        assert!(takes_type(SqlGrammar::PostgreSql, "CREATE TABLE metrics (count IN|"));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "CREATE TABLE metrics (id INT, count |"
        ));
        assert!(takes_type(SqlGrammar::PostgreSql, "CREATE TABLE settings (key |"));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE metrics ADD COLUMN count |"
        ));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE metrics ALTER COLUMN count TYPE |"
        ));

        assert!(!takes_type(SqlGrammar::PostgreSql, "CREATE TABLE t (CONSTRAINT |"));
        assert!(!takes_type(SqlGrammar::PostgreSql, "CREATE TABLE t (id INT, PRIMARY |"));
        assert!(!takes_type(SqlGrammar::PostgreSql, "CREATE TABLE t (id INT, EXCLUDE |"));
        assert!(!takes_type(SqlGrammar::MySql, "CREATE TABLE t (id INT, KEY |"));
        assert!(!takes_type(SqlGrammar::MySql, "CREATE TABLE t (id INT, INDEX |"));
        assert!(!takes_type(SqlGrammar::ClickHouse, "CREATE TABLE t (id Int32, INDEX |"));
        assert!(!takes_type(SqlGrammar::PostgreSql, "ALTER TABLE t ADD CONSTRAINT |"));
    }

    #[test]
    fn a_sql_server_batch_finds_the_column_after_an_earlier_statement() {
        assert!(takes_type(SqlGrammar::MsSql, "SELECT 1; CREATE TABLE notes (body NV|"));
        assert!(takes_type(
            SqlGrammar::MsSql,
            "SELECT 1; ALTER TABLE notes ADD body NV|"
        ));
        assert!(takes_type(
            SqlGrammar::MsSql,
            "DROP TABLE IF EXISTS notes\nCREATE TABLE notes (body NV|"
        ));
        assert!(takes_type(
            SqlGrammar::MsSql,
            "UPDATE notes SET body = 1\nALTER TABLE notes ALTER COLUMN body NV|"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "CREATE TABLE notes (body INT); SELECT a, b |"
        ));
    }

    #[test]
    fn a_type_goes_only_where_the_engine_writes_one() {
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ALTER COLUMN name |"
        ));
        assert!(!takes_type(SqlGrammar::PostgreSql, "ALTER TABLE users ALTER name |"));
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ALTER COLUMN type |"
        ));
        assert!(!takes_type(SqlGrammar::PostgreSql, "ALTER TABLE type |"));
        assert!(!takes_type(SqlGrammar::MySql, "ALTER TABLE users ALTER COLUMN name |"));
        assert!(!takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users CHANGE COLUMN old_name |"
        ));
        assert!(!takes_type(SqlGrammar::MySql, "ALTER TABLE users CHANGE old_name |"));
        assert!(!takes_type(SqlGrammar::PostgreSql, "ALTER TABLE users MODIFY name |"));

        assert!(takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users CHANGE COLUMN old_name new_name |"
        ));
        assert!(takes_type(SqlGrammar::MySql, "ALTER TABLE users MODIFY name |"));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE users MODIFY COLUMN IF EXISTS name |"
        ));
        assert!(takes_type(SqlGrammar::MsSql, "ALTER TABLE users ALTER COLUMN type |"));
    }

    #[test]
    fn each_column_an_add_lists_takes_a_type() {
        assert!(takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ADD age INT, nickname NV|"
        ));
        assert!(takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ADD age INT CHECK (age > 0), nickname NV|"
        ));
        assert!(
            !takes_type(SqlGrammar::Cql, "ALTER TABLE users ADD age int, nickname te|"),
            "CQL adds several columns only in parentheses"
        );
        assert!(takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users ADD COLUMN (age INT, nickname VARC|)"
        ));
        assert!(takes_type(SqlGrammar::MySql, "ALTER TABLE users ADD (age |"));
        assert!(takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD (age int, nickname |"
        ));

        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ADD age INT, nickname |"
        ));
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ADD age INT, ADD |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users DROP COLUMN age, nickname |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ADD age INT, CONSTRAINT |"
        ));
        assert!(!takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users ADD INDEX idx (age, nickname |)"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ADD age INT\nSELECT a, b |"
        ));
    }

    fn slot_at(grammar: SqlGrammar, marked: &str) -> Option<ColumnSlot> {
        match scope_in(grammar, marked) {
            Some(CompletionScope::ColumnType { slot, .. }) => Some(slot),
            _ => None,
        }
    }

    #[test]
    fn a_column_action_takes_a_type_only_after_the_columns_name() {
        assert!(!takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE events MODIFY COLUMN st|"
        ));
        assert!(!takes_type(SqlGrammar::ClickHouse, "ALTER TABLE events ADD COLUMN st|"));
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE events ADD COLUMN IF |"
        ));
        assert!(!takes_type(SqlGrammar::ClickHouse, "ALTER TABLE events MODIFY TTL |"));
        assert!(!takes_type(SqlGrammar::ClickHouse, "ALTER TABLE events ADD status |"));
        assert!(!takes_type(SqlGrammar::MsSql, "ALTER TABLE events ALTER status |"));

        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE events MODIFY COLUMN status St|"
        ));
    }

    #[test]
    fn only_an_add_that_starts_a_table_action_adds_a_column() {
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ALTER COLUMN id ADD GENERATED BY|"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ALTER COLUMN email ADD MASKED |"
        ));
        assert!(!takes_type(SqlGrammar::PostgreSql, "ALTER TABLE users ADD (nickname |"));

        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE users ADD COLUMN age INT, ADD COLUMN nickname |"
        ));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE IF EXISTS ONLY public.users ADD nickname |"
        ));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE events ON CLUSTER production ADD COLUMN status |"
        ));
    }

    #[test]
    fn a_column_may_take_a_word_its_engine_reads_as_a_name() {
        assert!(takes_type(SqlGrammar::PostgreSql, "CREATE TABLE metrics (final TE|)"));
        assert!(takes_type(SqlGrammar::PostgreSql, "CREATE TABLE metrics (update TE|)"));
        assert!(takes_type(SqlGrammar::Sqlite, "CREATE TABLE settings (key TE|)"));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE metrics ADD COLUMN update |"
        ));

        assert_eq!(scope("UPDATE |"), OBJECTS);
        assert_eq!(scope_in(SqlGrammar::ClickHouse, "CREATE TABLE |"), OBJECTS);
        assert!(takes_type(SqlGrammar::Sqlite, "ALTER TABLE settings ADD COLUMN if TE|"));
        assert!(takes_type(
            SqlGrammar::DuckDb,
            "ALTER TABLE settings ALTER COLUMN if TYPE |"
        ));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE settings ALTER COLUMN if TYPE |"
        ));
        for (grammar, name) in [
            (SqlGrammar::Sqlite, "filter"),
            (SqlGrammar::Sqlite, "window"),
            (SqlGrammar::Sqlite, "offset"),
            (SqlGrammar::DuckDb, "map"),
            (SqlGrammar::DuckDb, "struct"),
        ] {
            assert_eq!(
                scope_in(grammar, &format!("SELECT x.| FROM {name} x")),
                columns(vec![table(None, name)]),
                "{grammar:?} {name}"
            );
        }

        assert!(!takes_type(SqlGrammar::Sqlite, "CREATE TABLE settings (table |"));
    }

    #[test]
    fn a_sql_server_add_ends_where_the_next_statement_starts() {
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE notes ADD body INT\nUPDATE users SET age = 1, nickname | = 'Sam'"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE notes ADD body INT\nGRANT SELECT, INSERT ON notes TO reader, writer |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ALTER COLUMN email ADD MASKED WITH (FUNCTION = 'email()'), nickname |"
        ));

        assert!(takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ADD age INT NOT NULL DEFAULT 0, nickname NV|"
        ));
    }

    #[test]
    fn a_clickhouse_table_on_a_cluster_lists_its_columns_types() {
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "CREATE TABLE events ON CLUSTER production (id UInt|)"
        ));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "CREATE TABLE IF NOT EXISTS db.events ON CLUSTER '{cluster}' (id UInt64, name Str|)"
        ));
    }

    #[test]
    fn a_mariadb_change_may_ask_if_the_column_exists() {
        assert_eq!(
            slot_at(
                SqlGrammar::MySql,
                "ALTER TABLE users CHANGE COLUMN IF EXISTS old_name new_name VARC|"
            ),
            Some(ColumnSlot::CHANGED)
        );
        assert!(!takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users CHANGE COLUMN IF EXISTS old_name |"
        ));
    }

    #[test]
    fn a_sqlite_strict_table_marks_its_columns_strict() {
        let strict = |marked: &str| slot_at(SqlGrammar::Sqlite, marked).map(|slot| slot.strict);

        assert_eq!(strict("CREATE TABLE notes (body VARC|) STRICT"), Some(true));
        assert_eq!(
            strict("CREATE TABLE notes (body |, tags TEXT CHECK (length(tags) > 0)) WITHOUT ROWID, STRICT"),
            Some(true)
        );
        assert_eq!(strict("CREATE TABLE notes (body VARC|)"), Some(false));
        assert_eq!(strict("CREATE TABLE notes (body VARC|"), Some(false));
        assert_eq!(strict("CREATE TABLE notes (body VARC|) WITHOUT ROWID"), Some(false));
        assert_eq!(strict("CREATE TABLE notes (body VARC|);\nSELECT 'STRICT'"), Some(false));
    }

    #[test]
    fn a_sap_hana_row_table_marks_its_columns_row_store() {
        let row_store = |marked: &str| slot_at(SqlGrammar::MsSql, marked).map(|slot| slot.row_store);

        assert_eq!(row_store("CREATE ROW TABLE places (location ST_|"), Some(true));
        assert_eq!(row_store("CREATE COLUMN TABLE places (location ST_|"), Some(false));
        assert_eq!(row_store("CREATE TABLE places (location ST_|"), Some(false));
    }

    #[test]
    fn a_create_table_as_list_names_columns_without_types_where_the_engine_says_so() {
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "CREATE TABLE report (label |) AS SELECT 'example'"
        ));
        assert!(!takes_type(
            SqlGrammar::PostgreSql,
            "CREATE TABLE report (id, label |) WITH (fillfactor = 70) AS SELECT 1, 'example'"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "CREATE COLUMN TABLE report (label |) AS (SELECT 'example' FROM DUMMY)"
        ));

        assert!(takes_type(SqlGrammar::MsSql, "CREATE TABLE person (name |) AS NODE"));
        assert!(takes_type(
            SqlGrammar::MySql,
            "CREATE TABLE report (label |) AS SELECT 'example'"
        ));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "CREATE TABLE report (label |) ENGINE = Memory AS SELECT 'example'"
        ));
    }

    #[test]
    fn a_keyword_the_engine_reads_as_a_name_names_a_column() {
        for name in ["filter", "window", "over", "column", "like", "if"] {
            let marked = format!("CREATE TABLE settings ({name} TE|)");
            assert!(takes_type(SqlGrammar::Sqlite, &marked), "{name}");
        }
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::DuckDb] {
            assert!(
                takes_type(grammar, "ALTER TABLE rules ALTER COLUMN exclude TYPE BO|"),
                "{grammar:?}"
            );
        }
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE rules ADD COLUMN exclude |"
        ));
        assert!(takes_type(SqlGrammar::PostgreSql, "CREATE TABLE rules (if |"));
        assert!(takes_type(SqlGrammar::DuckDb, "CREATE TABLE shapes (struct |"));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE events ADD COLUMN from |"
        ));
        assert!(takes_type(SqlGrammar::ClickHouse, "CREATE TABLE events (where |"));

        assert!(takes_type(SqlGrammar::Sqlite, "ALTER TABLE settings ADD COLUMN if TE|"));
        assert!(takes_type(
            SqlGrammar::DuckDb,
            "ALTER TABLE settings ALTER COLUMN if TYPE |"
        ));
        assert!(takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE settings ALTER COLUMN if TYPE |"
        ));
        for (grammar, name) in [
            (SqlGrammar::Sqlite, "filter"),
            (SqlGrammar::Sqlite, "window"),
            (SqlGrammar::Sqlite, "offset"),
            (SqlGrammar::DuckDb, "map"),
            (SqlGrammar::DuckDb, "struct"),
        ] {
            assert_eq!(
                scope_in(grammar, &format!("SELECT x.| FROM {name} x")),
                columns(vec![table(None, name)]),
                "{grammar:?} {name}"
            );
        }

        assert!(!takes_type(SqlGrammar::Sqlite, "CREATE TABLE settings (table |"));
        assert!(!takes_type(SqlGrammar::DuckDb, "CREATE TABLE settings (window |"));
        assert!(!takes_type(SqlGrammar::PostgreSql, "CREATE TABLE rules (LIKE |"));
        assert!(!takes_type(SqlGrammar::Sqlite, "CREATE TABLE t (id INT, CONSTRAINT |"));
        assert!(!takes_type(
            SqlGrammar::ClickHouse,
            "CREATE TABLE events (id UInt8, PROJECTION |"
        ));
        assert!(!takes_type(SqlGrammar::Sqlite, "ALTER TABLE settings ADD COLUMN |"));
        assert!(!takes_type(
            SqlGrammar::ClickHouse,
            "ALTER TABLE events ADD COLUMN IF |"
        ));
    }

    #[test]
    fn a_duckdb_create_table_as_reads_its_from_first_query_and_pivots() {
        for query in [
            "FROM range(10)",
            "(FROM range(3))",
            "SELECT 1",
            "VALUES (1)",
            "PIVOT cities ON year USING sum(population)",
            "PIVOT_WIDER cities ON year USING sum(population)",
            "PIVOT_LONGER cities ON (y2000, y2010) INTO NAME year VALUE population",
            "UNPIVOT cities ON (y2000, y2010) INTO NAME year VALUE population",
        ] {
            let marked = format!("CREATE TABLE report (label |) AS {query}");
            assert!(!takes_type(SqlGrammar::DuckDb, &marked), "{query}");
        }

        assert!(takes_type(SqlGrammar::DuckDb, "CREATE TABLE report (label |)"));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "CREATE TABLE report (label |) AS FROM"
        ));
    }

    #[test]
    fn a_cql_add_list_takes_its_columns_in_parentheses_past_a_collection_type() {
        assert!(takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD (tags set<text>, nickname TE|"
        ));
        assert!(takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD IF NOT EXISTS (age int, nickname TE|"
        ));
        assert!(takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD (scores frozen<map<text, int>>, nickname TE|"
        ));
        assert!(takes_type(SqlGrammar::Cql, "ALTER TABLE users ADD IF NOT EXISTS age |"));
        assert!(takes_type(
            SqlGrammar::Cql,
            "CREATE TABLE users (id int, scores map<text, int>, nickname TE|"
        ));

        assert!(!takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD tags set<text>, nickname TE|"
        ));
        assert!(!takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD (scores map<text, int |"
        ));
        assert!(!takes_type(
            SqlGrammar::Cql,
            "CREATE TABLE users (id int, scores map<text, int |"
        ));
    }

    #[test]
    fn a_sql_server_add_list_runs_past_a_definitions_operators_and_clause_words() {
        for definition in [
            "a INT DEFAULT -1",
            "pid INT REFERENCES parents (id) ON DELETE CASCADE ON UPDATE SET NULL",
            "w INT NOT NULL CONSTRAINT df_w DEFAULT 0 WITH VALUES",
            "k AS CASE WHEN a > 0 THEN 1 ELSE 0 END",
            "total AS (price * qty)",
            "valid_from DATETIME2 GENERATED ALWAYS AS ROW START",
            "valid_to DATETIME2 GENERATED ALWAYS AS ROW END",
        ] {
            let marked = format!("ALTER TABLE orders ADD {definition}, note NV|");
            assert!(takes_type(SqlGrammar::MsSql, &marked), "{definition}");
        }

        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE orders ADD a INT\nUPDATE orders SET a = 1, b |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE orders ADD a INT\nWITH x AS (SELECT 1) SELECT a, b |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE orders ADD a INT\nIF 1 = 1 SELECT a, b |"
        ));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "BEGIN\nALTER TABLE orders ADD a INT\nEND\nSELECT a, b |"
        ));
    }

    #[test]
    fn a_comma_in_an_array_or_struct_separates_no_column() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::DuckDb] {
            assert!(
                !takes_type(
                    grammar,
                    "CREATE TABLE events (days DATE[] DEFAULT ARRAY[CURRENT_DATE, DATE |'2027-01-01'])"
                ),
                "{grammar:?}"
            );
            assert!(
                takes_type(
                    grammar,
                    "CREATE TABLE events (days DATE[] DEFAULT ARRAY[CURRENT_DATE, DATE '2027-01-01'], name |"
                ),
                "{grammar:?}"
            );
            assert!(
                !takes_type(
                    grammar,
                    "ALTER TABLE events ADD COLUMN days DATE[] DEFAULT ARRAY[CURRENT_DATE, DATE |"
                ),
                "{grammar:?}"
            );
        }
        assert!(!takes_type(
            SqlGrammar::DuckDb,
            "CREATE TABLE shapes (point STRUCT(a INT, b INT) DEFAULT {a: 1, b |"
        ));
        assert!(takes_type(
            SqlGrammar::PostgreSql,
            "ALTER TABLE events ADD COLUMN days INT[] DEFAULT ARRAY[1, 2], ADD COLUMN name |"
        ));
    }

    #[test]
    fn a_sap_hana_temporary_table_is_stored_by_row_unless_it_says_column() {
        let row_store = |marked: &str| slot_at(SqlGrammar::MsSql, marked).map(|slot| slot.row_store);

        assert_eq!(
            row_store("CREATE LOCAL TEMPORARY TABLE #places (location ST_|"),
            Some(true)
        );
        assert_eq!(
            row_store("CREATE GLOBAL TEMPORARY TABLE places (location ST_|"),
            Some(true)
        );
        assert_eq!(
            row_store("CREATE GLOBAL TEMPORARY COLUMN TABLE places (location ST_|"),
            Some(false)
        );
        assert_eq!(
            row_store("CREATE LOCAL TEMPORARY COLUMN TABLE #places (location ST_|"),
            Some(false)
        );
        assert_eq!(
            row_store("CREATE HISTORY COLUMN TABLE places (location ST_|"),
            Some(false)
        );
    }

    #[test]
    fn a_mysql_name_may_start_with_a_digit() {
        assert!(takes_type(SqlGrammar::MySql, "CREATE TABLE users (2fa_enabled BO|)"));
        assert!(takes_type(SqlGrammar::MySql, "CREATE TABLE users (id INT, 123abc |"));
        assert!(takes_type(
            SqlGrammar::MySql,
            "ALTER TABLE users ADD COLUMN 2fa_enabled |"
        ));
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT u.2fa| FROM users u"),
            columns(vec![table(None, "users")])
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT * FROM 2fa_codes c WHERE c.|"),
            columns(vec![table(None, "2fa_codes")])
        );

        assert!(!takes_type(SqlGrammar::PostgreSql, "CREATE TABLE users (2fa_enabled |"));
    }

    #[test]
    fn a_clickhouse_alter_column_takes_its_new_type() {
        const CHANGED: Option<ColumnSlot> = Some(ColumnSlot::CHANGED);
        let slot = |marked: &str| slot_at(SqlGrammar::ClickHouse, marked);

        assert_eq!(slot("ALTER TABLE events ALTER COLUMN status TYPE |"), CHANGED);
        assert_eq!(slot("ALTER TABLE events ALTER COLUMN IF EXISTS status TYPE |"), CHANGED);
        assert_eq!(
            slot("ALTER TABLE events ALTER COLUMN a TYPE UInt8, ALTER COLUMN status TYPE |"),
            CHANGED
        );
        assert_eq!(
            slot("ALTER TABLE events ON CLUSTER main ALTER COLUMN status TYPE |"),
            CHANGED
        );

        assert_eq!(slot("ALTER TABLE events ALTER status TYPE |"), None);
        assert_eq!(slot("ALTER TABLE events ALTER COLUMN status SET DATA TYPE |"), None);
        assert_eq!(slot("ALTER TABLE events MODIFY COLUMN status TYPE |"), None);
    }

    // Each engine rejects these statements, measured on PostgreSQL 18, DuckDB 1.5, SQLite 3.54, ClickHouse 26.8 and
    // SQL Server 2022.
    #[test]
    fn a_position_the_engine_rejects_takes_no_type() {
        for grammar in [
            SqlGrammar::PostgreSql,
            SqlGrammar::DuckDb,
            SqlGrammar::Sqlite,
            SqlGrammar::ClickHouse,
        ] {
            assert!(!takes_type(grammar, "ALTER TABLE users ADD (age |"), "{grammar:?}");
        }
        assert!(!takes_type(SqlGrammar::ClickHouse, "ALTER TABLE users ADD age |"));
        assert!(!takes_type(SqlGrammar::ClickHouse, "ALTER TABLE users MODIFY age |"));
        assert!(!takes_type(SqlGrammar::MsSql, "ALTER TABLE users ALTER age |"));
        assert!(!takes_type(
            SqlGrammar::MsSql,
            "ALTER TABLE users ALTER COLUMN age TYPE |"
        ));
    }

    fn altered_at(grammar: SqlGrammar, marked: &str) -> Option<TableRef> {
        match scope_in(grammar, marked) {
            Some(CompletionScope::ColumnType { table, .. }) => table,
            _ => None,
        }
    }

    #[test]
    fn an_alter_table_type_names_the_table_it_changes() {
        assert_eq!(
            altered_at(SqlGrammar::Sqlite, "ALTER TABLE notes ADD COLUMN body VARC|"),
            Some(table(None, "notes"))
        );
        assert_eq!(
            altered_at(SqlGrammar::Sqlite, "ALTER TABLE main.notes ADD body |"),
            Some(table(Some("main"), "notes"))
        );
        assert_eq!(
            altered_at(SqlGrammar::Sqlite, "ALTER TABLE only ADD COLUMN body |"),
            Some(table(None, "only")),
            "SQLite writes no ONLY, so it names the table"
        );
        assert_eq!(
            altered_at(
                SqlGrammar::PostgreSql,
                "ALTER TABLE IF EXISTS ONLY app.notes ADD COLUMN body |"
            ),
            Some(table(Some("app"), "notes"))
        );
        assert_eq!(
            altered_at(SqlGrammar::PostgreSql, "ALTER TABLE notes ALTER COLUMN body TYPE |"),
            Some(table(None, "notes"))
        );
        assert_eq!(
            altered_at(SqlGrammar::MsSql, "ALTER TABLE \"places\" ADD (location ST_|"),
            Some(table(None, "places"))
        );
        assert_eq!(
            altered_at(SqlGrammar::MsSql, "ALTER TABLE shop.dbo.places ALTER (location ST_|"),
            Some(table(Some("DBO"), "PLACES")),
            "SAP HANA stores an unquoted name in upper case"
        );
        assert_eq!(
            altered_at(SqlGrammar::MsSql, "ALTER TABLE app.\"places\" ADD (location ST_|"),
            Some(table(Some("APP"), "places"))
        );
        assert_eq!(
            altered_at(SqlGrammar::MySql, "ALTER TABLE users MODIFY COLUMN name |"),
            Some(table(None, "users"))
        );
        assert_eq!(
            altered_at(SqlGrammar::MsSql, "ALTER TABLE a ADD c INT\nCREATE TABLE b (x |"),
            None,
            "a created table is read from its own text"
        );
        assert_eq!(
            altered_at(SqlGrammar::Sqlite, "CREATE TABLE notes (body |) STRICT"),
            None
        );
    }

    // Measured on PostgreSQL 18 and DuckDB 2.0, which read `app.order` and `app. order`; SQLite 3 refuses `main.order`.
    #[test]
    fn a_reserved_table_name_after_a_qualifier_keeps_its_alias_where_the_engine_reads_it() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::DuckDb, SqlGrammar::MySql] {
            assert_eq!(
                scope_in(grammar, "SELECT g.| FROM app.groups AS g"),
                columns(vec![table(Some("app"), "groups")]),
                "{grammar:?}"
            );
            assert_eq!(
                scope_in(grammar, "SELECT o.| FROM app.order o"),
                columns(vec![table(Some("app"), "order")]),
                "{grammar:?}"
            );
        }
        assert_eq!(
            scope_in(SqlGrammar::Sqlite, "SELECT * FROM main. JOIN users ON users.|"),
            columns(vec![table(None, "users")]),
            "SQLite reads JOIN as a keyword after a dot"
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT * FROM app. JOIN users ON users.|"),
            columns(vec![table(None, "users")]),
            "MySQL reads a keyword that does not start at the dot"
        );
        assert_eq!(
            scope_in(SqlGrammar::PostgreSql, "SELECT j.| FROM app. join j"),
            columns(vec![table(Some("app"), "join")]),
            "PostgreSQL reads any word after a dot as a name"
        );
    }

    #[test]
    fn an_alias_after_as_hides_its_tables_own_name() {
        assert_eq!(
            scope("SELECT \"order\".| FROM archive.order AS old_order JOIN public.\"order\" ON true"),
            columns(vec![table(Some("public"), "order")])
        );
        assert_eq!(
            scope("SELECT orders.| FROM archive.orders AS o"),
            columns(Vec::new()),
            "nor a table of that name in the default schema"
        );
        assert_eq!(
            scope("SELECT orders.| FROM archive.orders o"),
            columns(vec![table(Some("archive"), "orders")]),
            "a word read as an alias without AS may be a clause"
        );
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "SELECT * FROM orders AS o; SELECT orders.|"),
            Some(CompletionScope::Objects {
                schema: Some("orders".to_owned())
            }),
            "an alias in an earlier statement of the batch"
        );
    }

    #[test]
    fn a_set_operation_branch_reads_its_own_tables() {
        assert_eq!(
            scope("SELECT o.id FROM orders AS o UNION ALL SELECT orders.|"),
            Some(CompletionScope::Objects {
                schema: Some("orders".to_owned())
            }),
            "an alias in another branch of a UNION"
        );
        assert_eq!(
            scope("SELECT a.id FROM customers AS a UNION ALL SELECT coalesce(a.|, 0) FROM orders AS a"),
            columns(vec![table(None, "orders")]),
            "a call's parenthesis inside a branch"
        );
        assert_eq!(
            scope("SELECT * FROM customers c WHERE EXISTS (SELECT 1 FROM orders c WHERE c.minus > 0 AND c.|)"),
            columns(vec![table(None, "orders")]),
            "a column named like a set operator"
        );
        assert_eq!(
            scope("SELECT * FROM customers c WHERE EXISTS (SELECT 1 FROM orders c WHERE minus > 0 AND c.|)"),
            columns(vec![table(None, "orders")]),
            "a column named MINUS"
        );
        assert_eq!(
            scope("SELECT a.id FROM archive.order AS a UNION ALL SELECT (SELECT a.|) FROM live.orders AS a"),
            columns(vec![table(Some("live"), "orders")]),
            "an outer query's alias from the caret's branch"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT s.id FROM a STRAIGHT_JOIN orders s ON true UNION ALL SELECT * FROM t WHERE s.|"
            ),
            Some(CompletionScope::Objects {
                schema: Some("s".to_owned())
            }),
            "never an alias from another branch"
        );
    }

    #[test]
    fn a_written_table_and_an_upsert_row_reach_their_clauses() {
        assert_eq!(
            scope("INSERT INTO users AS u (id) SELECT 1 UNION ALL SELECT 2 RETURNING u.|"),
            columns(vec![table(None, "users")]),
            "an INSERT's target before a compound source"
        );
        assert_eq!(
            scope("INSERT INTO users AS u (id) SELECT id FROM a UNION ALL SELECT id FROM orders AS u RETURNING u.|"),
            columns(vec![table(None, "users")]),
            "RETURNING reads the written table before a source alias"
        );
        assert_eq!(
            scope(
                "INSERT INTO excluded AS e (id, val) VALUES (1, 'x') ON CONFLICT (id) DO UPDATE SET val = excluded.|"
            ),
            columns(vec![table(None, "excluded")]),
            "an upsert's proposed row"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::Sqlite,
                "INSERT INTO t VALUES (1, 'x') ON CONFLICT (id) DO UPDATE SET val = (SELECT excluded.| FROM src AS excluded)"
            ),
            columns(vec![table(None, "src")]),
            "a query's own excluded"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::Sqlite,
                "INSERT INTO excluded AS e VALUES (1, 'new') ON CONFLICT (id) DO UPDATE SET v = (SELECT excluded.|)"
            ),
            columns(vec![table(None, "excluded")]),
            "the proposed row in a correlated query"
        );
        assert_eq!(
            scope("UPDATE orders SET conflict = excluded.| FROM ledger AS excluded"),
            columns(vec![table(None, "ledger")]),
            "a column named conflict"
        );
    }

    #[test]
    fn a_statement_and_its_branches_bound_what_a_name_reaches() {
        assert_eq!(
            scope_in(SqlGrammar::ClickHouse, "SELECT a.|, * EXCEPT (id) FROM users AS a"),
            columns(vec![table(None, "users")]),
            "a column transformer"
        );
        assert_eq!(
            scope("SELECT u.| AS union FROM users u"),
            columns(vec![table(None, "users")]),
            "a label spelled like a set operator"
        );
        assert_eq!(
            scope_in(SqlGrammar::Sqlite, "SELECT * FROM users u WHERE id = :union AND u.|"),
            columns(vec![table(None, "users")]),
            "a parameter spelled like a set operator"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::Sqlite,
                "UPDATE orders SET total = 0 RETURNING (SELECT a.id FROM customers a UNION ALL SELECT A.| FROM invoices A)"
            ),
            columns(vec![table(None, "invoices")]),
            "a RETURNING subquery's own branch"
        );
        assert_eq!(
            scope("SELECT orders.| FROM archive.orders AS o UNION ALL SELECT id FROM live.orders"),
            columns(Vec::new()),
            "nor a table of another branch"
        );
        assert_eq!(
            scope("SELECT * FROM customers AS c WHERE EXISTS (SELECT 1 FROM orders AS \"C\" WHERE c.|)"),
            columns(vec![table(None, "customers")]),
            "a quoted alias that only folds to the name"
        );
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "SELECT orders.|; SELECT * FROM orders AS o"),
            Some(CompletionScope::Objects {
                schema: Some("orders".to_owned())
            }),
            "or a later one"
        );
    }

    #[test]
    fn a_query_the_caret_is_not_in_reaches_nothing() {
        assert_eq!(
            scope("SELECT orders.| FROM customers WHERE EXISTS (SELECT 1 FROM orders AS o)"),
            Some(CompletionScope::Objects {
                schema: Some("orders".to_owned())
            }),
            "an alias in a query the caret is not in"
        );
        assert_eq!(
            scope("SELECT orders.| FROM archive.orders AS o WHERE EXISTS (SELECT 1 FROM live.orders)"),
            columns(Vec::new()),
            "never a table of a query the caret is not in"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT * FROM customers orders WHERE EXISTS (SELECT orders.| FROM orders LOCK IN SHARE MODE)"
            ),
            columns(vec![table(None, "orders")]),
            "the inner query's table before an outer alias"
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT orders.| FROM orders LOCK IN SHARE MODE"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope("SELECT o.| FROM archive.orders o JOIN o ON true"),
            columns(vec![table(Some("archive"), "orders")]),
            "an alias before a table's own name"
        );
        assert_eq!(
            scope("SELECT audit.| FROM archive.orders AS o"),
            Some(CompletionScope::Objects {
                schema: Some("audit".to_owned())
            })
        );
        assert_eq!(
            scope("SELECT | FROM orders o JOIN orders ON true"),
            general(vec![table(None, "orders")])
        );
    }

    #[test]
    fn sqlites_returning_names_the_changed_table_by_its_own_name() {
        let sqlite = |marked: &str| scope_in(SqlGrammar::Sqlite, marked);
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING orders.|"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING o.|"),
            columns(Vec::new())
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 WHERE o.|"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING coalesce(orders.|, 0)"),
            columns(vec![table(None, "orders")]),
            "a call keeps the clause"
        );
        assert_eq!(
            sqlite(
                "WITH c AS (SELECT id FROM archive.orders) UPDATE main.orders AS o SET total = 3 RETURNING orders.|"
            ),
            columns(vec![table(Some("main"), "orders")]),
            "only the table it writes"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = l.total FROM ledger AS l RETURNING ledger.|"),
            columns(Vec::new())
        );
        assert_eq!(
            sqlite("DELETE FROM orders AS o WHERE true RETURNING orders.|"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            sqlite("UPDATE OR IGNORE orders AS o SET total = 3 RETURNING orders.|"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            sqlite("SELECT * FROM users AS u WHERE u.id = :returning AND u.|"),
            columns(vec![table(None, "users")]),
            "a parameter is no RETURNING"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING (SELECT l.| FROM ledger l)"),
            columns(vec![table(None, "ledger")]),
            "a subquery reads its own tables"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING (SELECT orders.|)"),
            columns(vec![table(None, "orders")]),
            "and the changed table by its own name"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET id = 1 FROM ledger AS orders RETURNING (SELECT orders.|)"),
            columns(vec![table(None, "orders")]),
            "never an outer alias"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = 3 RETURNING (SELECT o.|)"),
            columns(Vec::new())
        );
        assert_eq!(
            sqlite("UPDATE orders SET total = 3 RETURNING (SELECT count(*) FROM main.|)"),
            Some(CompletionScope::Objects {
                schema: Some("main".to_owned())
            })
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = #returning WHERE o.|"),
            columns(vec![table(None, "orders")]),
            "a parameter is no RETURNING"
        );
        assert_eq!(
            sqlite("UPDATE orders AS o SET total = ? RETURNING orders.|"),
            columns(vec![table(None, "orders")]),
            "after a positional parameter"
        );
        assert_eq!(
            scope("UPDATE orders AS o SET total = 3 RETURNING o.|"),
            columns(vec![table(None, "orders")]),
            "PostgreSQL reads the alias there"
        );
    }

    #[test]
    fn a_mysql_partition_list_comes_before_the_alias() {
        assert_eq!(
            scope("SELECT partition.| FROM orders partition (id, total)"),
            columns(vec![table(None, "orders")]),
            "PostgreSQL reads an alias with its column names"
        );
        let mysql = |marked: &str| scope_in(SqlGrammar::MySql, marked);
        assert_eq!(
            mysql("SELECT orders.| FROM orders PARTITION (p0)"),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            mysql("SELECT o.| FROM orders PARTITION (p0, p1) AS o"),
            columns(vec![table(None, "orders")])
        );
    }

    #[test]
    fn a_straight_join_joins_and_is_no_alias() {
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT t.straight_join label, label.| FROM t JOIN products label ON true"
            ),
            columns(vec![table(None, "products")]),
            "a column after a qualifier"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT id FROM customers UNION ALL SELECT STRAIGHT_JOIN o.| FROM orders o"
            ),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT SQL_BIG_RESULT STRAIGHT_JOIN o.| FROM orders o"
            ),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "SELECT STRAIGHT_JOIN o.| FROM orders o"),
            columns(vec![table(None, "orders")]),
            "after SELECT it only orders the join"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::PostgreSql,
                "SELECT straight_join.| FROM orders straight_join"
            ),
            columns(vec![table(None, "orders")]),
            "an alias elsewhere"
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT orders.| FROM orders STRAIGHT_JOIN customers ON orders.customer_id = customers.id"
            ),
            columns(vec![table(None, "orders")])
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT c.| FROM orders STRAIGHT_JOIN customers c ON true"
            ),
            columns(vec![table(None, "customers")])
        );
    }

    #[test]
    fn a_table_hint_is_no_alias() {
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT orders.| FROM archive.orders FORCE INDEX (by_total)"
            ),
            columns(vec![table(Some("archive"), "orders")])
        );
        assert_eq!(
            scope_in(
                SqlGrammar::MySql,
                "SELECT orders.| FROM archive.orders USE KEY (by_total)"
            ),
            columns(vec![table(Some("archive"), "orders")])
        );
        assert_eq!(
            scope_in(
                SqlGrammar::Sqlite,
                "SELECT orders.| FROM main.orders INDEXED BY by_total"
            ),
            columns(vec![table(Some("main"), "orders")])
        );
        assert_eq!(
            scope_in(SqlGrammar::Sqlite, "SELECT indexed.| FROM main.orders indexed"),
            columns(vec![table(Some("main"), "orders")]),
            "INDEXED with no BY is an alias"
        );
    }

    // MySQL reads `@u.2` as one variable, so nothing after its `@` is a name a list completes.
    #[test]
    fn a_mysql_user_variable_is_not_completed() {
        let mysql = |marked: &str| scope_in(SqlGrammar::MySql, marked);

        assert_eq!(mysql("SELECT @u.2| FROM users u"), None);
        assert_eq!(mysql("SELECT @u.| FROM users u"), None);
        assert_eq!(mysql("SELECT @| FROM users u"), None);
        assert_eq!(
            mysql("SELECT @u.2e+2fa| FROM users u"),
            general(vec![table(None, "users")])
        );
        assert_eq!(mysql("SELECT u.2| FROM users u"), columns(vec![table(None, "users")]));
        assert_eq!(
            mysql("SELECT u.| FROM users u WHERE @u.2 = 1"),
            columns(vec![table(None, "users")])
        );
        assert_eq!(
            tables_named(
                "SELECT id INTO @saved FROM users",
                SqlGrammar::MySql,
                LexicalSettings::default_for(SqlGrammar::MySql)
            ),
            [table(None, "users")]
        );
    }
}
