use super::lexeme::Lexeme;
use super::{CompletionScope, innermost_open};
use crate::meta::TableRef;
use crate::sql_syntax::script::ScriptTokenKind;
use crate::sql_syntax::{ColumnSlot, SqlGrammar};

// Never an alias, though the grammar's keyword list leaves them out.
pub(super) const CLAUSE_WORDS: [&str; 12] = [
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

// Where a column's type goes; the name itself and the constraints after a type stay general.
pub(super) fn column_type_position(
    before: &[Lexeme<'_>],
    after: &[Lexeme<'_>],
    grammar: SqlGrammar,
) -> Option<CompletionScope> {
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
    if grammar.lexes_like() == SqlGrammar::PostgreSql && word_at(at, "ONLY") {
        at += 1;
    }
    let stored = |lexeme: &Lexeme<'_>| {
        let name = lexeme.identifier()?;
        // SAP HANA reads SQL Server's grammar and stores an unquoted name in upper case. Only an engine whose storage
        // limits the types is asked for it, and SQL Server is not one.
        Some(
            match grammar.lexes_like() == SqlGrammar::MsSql && lexeme.kind == ScriptTokenKind::Word {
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
    let head = match grammar.lexes_like() {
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
    let own: &[&str] = match grammar.lexes_like() {
        SqlGrammar::PostgreSql => &["EXCLUDE"],
        SqlGrammar::MySql => &["FULLTEXT", "INDEX", "KEY", "PERIOD", "SPATIAL"],
        SqlGrammar::MsSql => &["INDEX", "PERIOD"],
        SqlGrammar::ClickHouse => &["INDEX", "PROJECTION"],
        SqlGrammar::Oracle => &["PERIOD", "SUPPLEMENTAL"],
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
    ends_with_word(rest, "CREATE").then_some(row_store && grammar.lexes_like() == SqlGrammar::MsSql)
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
    if fills_from_query(options, grammar) && !matches!(grammar.lexes_like(), SqlGrammar::MySql | SqlGrammar::ClickHouse)
    {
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
    let as_at = if grammar.lexes_like() == SqlGrammar::MsSql {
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
        SqlGrammar::PostgreSql
        | SqlGrammar::CockroachDb
        | SqlGrammar::KingbaseEs
        | SqlGrammar::Trino
        | SqlGrammar::Snowflake
        | SqlGrammar::CloudflareR2Sql
        | SqlGrammar::DuckDb
        | SqlGrammar::Sqlite => add && !listed,
        SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::BigQuery => add || (modify && !listed),
        SqlGrammar::ClickHouse => (add || modify) && column && !listed,
        // SQL Server writes ADD and ALTER COLUMN, SAP HANA ADD (...) and ALTER (...).
        SqlGrammar::MsSql | SqlGrammar::Hana => (add && !column) || (alter && column != listed),
        SqlGrammar::Cql => add && !column,
        SqlGrammar::Oracle => (add || modify) && !column,
        SqlGrammar::Redis
        | SqlGrammar::Mongo
        | SqlGrammar::Surreal
        | SqlGrammar::Cypher
        | SqlGrammar::Etcd
        | SqlGrammar::Elasticsearch
        | SqlGrammar::Influx
        | SqlGrammar::Typesense => false,
    };
    // ADD takes a constraint or an index where it takes a column; ADD COLUMN takes only a column.
    if !written || (add && (listed || !column) && starts_table_element(name, grammar)) {
        return None;
    }
    Some(if add { ColumnSlot::NEW } else { ColumnSlot::CHANGED })
}

// MySQL's `CHANGE [COLUMN] [IF EXISTS] old new`: the type follows the new name, never the old one.
fn changed_column(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<ColumnSlot> {
    if grammar.lexes_like() != SqlGrammar::MySql {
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
            grammar.lexes_like(),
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
    if grammar.lexes_like() != SqlGrammar::MsSql {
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
