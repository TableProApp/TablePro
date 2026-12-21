use std::ops::Range;

use crate::meta::TableRef;
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptToken, ScriptTokenKind};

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
    // A column's type, a changed one's where `new_column` is false. Types stay off `keywords()` for highlighting.
    ColumnType { new_column: bool },
}

impl CompletionScope {
    // After FROM, a dot, or a column name the place alone asks for a name, so a list is worth showing before anything
    // is typed.
    pub fn names_a_place(&self) -> bool {
        !matches!(self, Self::General { .. })
    }
}

const RELATION_WORDS: [&str; 5] = ["FROM", "JOIN", "INTO", "UPDATE", "TABLE"];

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

// None inside a string, comment, quoted name or dollar-quoted body, where the text is not SQL the editor reads, and
// inside a number or after a dot that follows no name, where nothing has a name.
pub fn analyze(text: &str, cursor: usize, grammar: SqlGrammar, settings: LexicalSettings) -> Option<CompletionScope> {
    let cursor = floor_char_boundary(text, cursor);
    let plan = ScriptPlan::build(text, grammar, settings);
    if plan
        .tokens(cursor.saturating_sub(1)..cursor + 1)
        .any(|token| encloses(&token, text, cursor))
    {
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
    scope_after(lexemes.get(..before).unwrap_or_default(), &tables, grammar)
}

fn scope_after(before: &[Lexeme<'_>], tables: &TableMap, grammar: SqlGrammar) -> Option<CompletionScope> {
    let Some((last, rest)) = before.split_last() else {
        return Some(tables.general());
    };
    if last.is_punct(".") {
        return after_dot(rest, tables);
    }
    let relation = relation_word(before, rest.len()).is_some();
    if relation || (last.is_punct(",") && in_from_list(rest, grammar)) {
        return Some(CompletionScope::Objects { schema: None });
    }
    if let Some(new_column) = column_type_position(before, grammar) {
        return Some(CompletionScope::ColumnType { new_column });
    }
    Some(tables.general())
}

// Whether the column is new, where its type goes; the name itself and the constraints after a type stay general.
fn column_type_position(before: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<bool> {
    // SQL Server keeps a batch's statements together until GO.
    let before = after_last_semicolon(before);
    if alter_type_clause(before, grammar) {
        return Some(false);
    }
    let (name, rest) = before.split_last()?;
    if !is_column_name(name, grammar) {
        return None;
    }
    column_list_entry(rest, grammar)
        .or_else(|| column_action(rest, grammar))
        .or_else(|| changed_column(rest, grammar))
}

fn after_last_semicolon<'a, 'b>(lexemes: &'a [Lexeme<'b>]) -> &'a [Lexeme<'b>] {
    let start = lexemes
        .iter()
        .rposition(|lexeme| lexeme.kind == ScriptTokenKind::Semicolon)
        .map_or(0, |at| at + 1);
    lexemes.get(start..).unwrap_or_default()
}

// Only after ALTER [COLUMN] name, so another clause ending in a column named `type` stays general.
fn alter_type_clause(before: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    let Some(actions) = strip_word(before, "TYPE").and_then(alter_table_actions) else {
        return false;
    };
    let actions = strip_words(actions, &["SET", "DATA"]);
    let Some((column, rest)) = actions.split_last() else {
        return false;
    };
    if !is_column_name(column, grammar) {
        return false;
    }
    let rest = strip_word(rest, "COLUMN").unwrap_or(rest);
    rest.len() > 1 && ends_with_word(rest, "ALTER")
}

// A table constraint or index is no column, though the grammar may not reserve its word.
fn is_column_name(lexeme: &Lexeme<'_>, grammar: SqlGrammar) -> bool {
    const ALL: [&str; 6] = ["CHECK", "CONSTRAINT", "FOREIGN", "LIKE", "PRIMARY", "UNIQUE"];
    let own: &[&str] = match grammar {
        SqlGrammar::PostgreSql => &["EXCLUDE"],
        SqlGrammar::MySql => &["FULLTEXT", "INDEX", "KEY", "SPATIAL"],
        SqlGrammar::MsSql => &["INDEX", "PERIOD"],
        SqlGrammar::ClickHouse => &["INDEX", "PROJECTION"],
        _ => &[],
    };
    lexeme.identifier().is_some()
        && !lexeme.is_reserved(grammar)
        && !ALL.iter().chain(own).any(|word| lexeme.is_word(word))
}

// True in CREATE TABLE's list and ADD's, false in SAP HANA's ALTER (...).
fn column_list_entry(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<bool> {
    let last = rest.last()?;
    let open = if last.opens_group() {
        rest.len() - 1
    } else if last.is_punct(",") {
        let Some(open) = enclosing_group(rest, rest.len()) else {
            return added_after_comma(rest, grammar).then_some(true);
        };
        open
    } else {
        return None;
    };
    let head = rest.get(..open)?;
    if create_table_head(head) {
        return Some(true);
    }
    column_action(head, grammar)
}

// `CREATE [OR REPLACE] [TEMPORARY | UNLOGGED | ...] TABLE [IF NOT EXISTS] name` immediately before the column list.
fn create_table_head(before_paren: &[Lexeme<'_>]) -> bool {
    let Some(rest) = strip_qualified_name(before_paren) else {
        return false;
    };
    let rest = strip_words(rest, &["IF", "NOT", "EXISTS"]);
    let Some(rest) = strip_word(rest, "TABLE") else {
        return false;
    };
    let rest = strip_words(strip_table_modifiers(rest), &["OR", "REPLACE"]);
    ends_with_word(rest, "CREATE")
}

// SAP HANA's COLUMN and ROW among them.
fn strip_table_modifiers<'a, 'b>(mut rest: &'a [Lexeme<'b>]) -> &'a [Lexeme<'b>] {
    const MODIFIERS: [&str; 7] = ["COLUMN", "GLOBAL", "LOCAL", "ROW", "TEMP", "TEMPORARY", "UNLOGGED"];
    while let Some((last, before)) = rest.split_last() {
        if !MODIFIERS.iter().any(|word| last.is_word(word)) {
            break;
        }
        rest = before;
    }
    rest
}

// ADD's new column, or a changed one where the engine writes the type after the name: MODIFY, SQL Server's ALTER.
fn column_action(head: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<bool> {
    let actions = alter_table_actions(head)?;
    let actions = strip_words(actions, &["IF", "NOT", "EXISTS"]);
    let actions = strip_words(actions, &["IF", "EXISTS"]);
    let actions = strip_word(actions, "COLUMN").unwrap_or(actions);
    let (verb, table) = actions.split_last()?;
    if table.is_empty() {
        return None;
    }
    if verb.is_word("ADD") {
        return Some(true);
    }
    let changes = (verb.is_word("MODIFY") && matches!(grammar, SqlGrammar::MySql | SqlGrammar::ClickHouse))
        || (verb.is_word("ALTER") && grammar == SqlGrammar::MsSql);
    changes.then_some(false)
}

// MySQL's `CHANGE [COLUMN] old new`: the type follows the new name, never the old one.
fn changed_column(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> Option<bool> {
    if grammar != SqlGrammar::MySql {
        return None;
    }
    let (old, head) = rest.split_last()?;
    if !is_column_name(old, grammar) {
        return None;
    }
    let head = strip_word(head, "COLUMN").unwrap_or(head);
    let (verb, table) = alter_table_actions(head)?.split_last()?;
    (verb.is_word("CHANGE") && !table.is_empty()).then_some(false)
}

// SQL Server and CQL add more columns after one ADD, each after a comma and none in parentheses.
fn added_after_comma(rest: &[Lexeme<'_>], grammar: SqlGrammar) -> bool {
    // Words that start another statement or action, which a batch may hold with no `;` before it.
    const ENDS_THE_ADD: [&str; 7] = ["ALTER", "CREATE", "DROP", "EXEC", "EXECUTE", "INSERT", "SELECT"];
    if !matches!(grammar, SqlGrammar::MsSql | SqlGrammar::Cql) {
        return false;
    }
    let Some(actions) = alter_table_actions(rest) else {
        return false;
    };
    let mut depth = 0_usize;
    for lexeme in actions.iter().rev() {
        match lexeme.kind {
            ScriptTokenKind::CloseParen => depth += 1,
            ScriptTokenKind::OpenParen => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            _ if lexeme.is_word("ADD") => return true,
            _ if ENDS_THE_ADD.iter().any(|word| lexeme.is_word(word)) => return false,
            _ => {}
        }
    }
    false
}

// What follows the last `ALTER TABLE`, which a SQL Server batch may hold with no `;` before it.
fn alter_table_actions<'a, 'b>(lexemes: &'a [Lexeme<'b>]) -> Option<&'a [Lexeme<'b>]> {
    let at = lexemes
        .windows(2)
        .rposition(|pair| matches!(pair, [alter, table] if alter.is_word("ALTER") && table.is_word("TABLE")))?;
    lexemes.get(at + 2..)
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
fn after_dot(rest: &[Lexeme<'_>], tables: &TableMap) -> Option<CompletionScope> {
    let (name, rest) = rest.split_last()?;
    let name = name.identifier()?;
    Some(match name_before_dot(rest) {
        Some((schema, rest)) if name_before_dot(rest).is_some() => CompletionScope::Columns {
            tables: vec![TableRef::new(Some(schema), name)],
        },
        Some((qualifier, _)) => CompletionScope::Qualified { qualifier, name },
        None => match tables.lookup(&name, &open_groups(rest)) {
            Some(table) => CompletionScope::Columns {
                tables: vec![table.clone()],
            },
            None => CompletionScope::Objects { schema: Some(name) },
        },
    })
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

fn relation_word(lexemes: &[Lexeme<'_>], index: usize) -> Option<&'static str> {
    let lexeme = lexemes.get(index)?;
    let word = RELATION_WORDS.into_iter().find(|word| lexeme.is_word(word))?;
    (word != "FROM" || from_names_tables(lexemes, index)).then_some(word)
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

// The tables a statement names, under their aliases and their own names.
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
}

impl TableMap {
    // Every relation word starts a reference, those in a subquery too, so a caret in the subquery sees its tables.
    fn collect(lexemes: &[Lexeme<'_>], grammar: SqlGrammar) -> Self {
        let mut map = Self::default();
        for index in 0..lexemes.len() {
            let Some(keyword) = relation_word(lexemes, index) else {
                continue;
            };
            let mut at = index + 1;
            loop {
                if lexemes.get(at).is_some_and(|next| next.is_word("ONLY")) {
                    at += 1;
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
                    if called && matches!(keyword, "FROM" | "JOIN") {
                        at = after_group(lexemes, at);
                        None
                    } else {
                        Some(table)
                    }
                };
                let (alias, next) = alias_at(lexemes, at, grammar);
                at = next;
                if let Some(table) = table {
                    map.insert(table, alias, enclosing_group(lexemes, index));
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

    fn insert(&mut self, table: TableRef, alias: Option<String>, group: Option<usize>) {
        if let Some(alias) = alias {
            self.entries.push(TableEntry {
                key: alias,
                table: table.clone(),
                group,
            });
        }
        self.entries.push(TableEntry {
            key: table.name.clone(),
            table,
            group,
        });
    }

    // As written first, then ignoring case, the way an unquoted name is read, from the innermost query around the
    // caret that names it. `open` holds the `(` around the caret, outermost first.
    fn lookup(&self, name: &str, open: &[usize]) -> Option<&TableRef> {
        let folded = name.to_lowercase();
        self.nearest(open, |key| key == name)
            .or_else(|| self.nearest(open, |key| key.to_lowercase() == folded))
            // A reference from a query the caret is not in, as in text still being written.
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|entry| entry.key.to_lowercase() == folded)
                    .map(|entry| &entry.table)
            })
    }

    fn nearest(&self, open: &[usize], named: impl Fn(&str) -> bool) -> Option<&TableRef> {
        let mut found: Option<(usize, &TableRef)> = None;
        for entry in self.entries.iter().filter(|entry| named(&entry.key)) {
            let depth = match entry.group {
                None => 0,
                Some(group) => match open.iter().position(|&at| at == group) {
                    Some(at) => at + 1,
                    None => continue,
                },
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
    loop {
        let lexeme = lexemes.get(at)?;
        // A table may take a word the grammar lists for completion, such as `count`, but not a reserved one.
        if lexeme.is_reserved(grammar) {
            break;
        }
        parts.push(lexeme.identifier()?);
        at += 1;
        match lexemes.get(at) {
            Some(dot) if dot.is_punct(".") => at += 1,
            _ => break,
        }
    }
    let name = parts.pop()?;
    Some((TableRef::new(parts.pop(), name), at))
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
        Some(alias) if !lexeme.is_keyword(grammar) => (Some(alias), index + 1),
        _ => (None, index),
    }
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
// its last character; a number holds the caret up to and just after its decimal point.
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
    end: usize,
}

impl<'a> Lexeme<'a> {
    fn new(source: &'a str, token: ScriptToken) -> Option<Self> {
        Some(Self {
            kind: token.kind,
            text: source.get(token.range.clone())?,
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

    fn is_keyword(&self, grammar: SqlGrammar) -> bool {
        self.kind == ScriptTokenKind::Word
            && (grammar.keywords().any(|keyword| self.is_word(keyword))
                || CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
    }

    fn is_reserved(&self, grammar: SqlGrammar) -> bool {
        self.kind == ScriptTokenKind::Word
            && (grammar.is_reserved(self.text) || CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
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
        const NEW: Option<CompletionScope> = Some(CompletionScope::ColumnType { new_column: true });
        const CHANGED: Option<CompletionScope> = Some(CompletionScope::ColumnType { new_column: false });

        assert_eq!(scope("CREATE TABLE users (name |"), NEW);
        assert_eq!(scope("CREATE TABLE users (\n    applications TE|"), NEW);
        assert_eq!(scope("CREATE TABLE users (name VARCHAR|"), NEW);
        assert_eq!(scope("CREATE TABLE users (user_id INT, name |"), NEW);
        assert_eq!(scope("CREATE TEMPORARY TABLE IF NOT EXISTS public.users (name |"), NEW);
        assert_eq!(scope("CREATE OR REPLACE TABLE users (name |"), NEW);
        assert_eq!(scope("CREATE UNLOGGED TABLE users (name |"), NEW);
        assert_eq!(scope_in(SqlGrammar::MsSql, "CREATE COLUMN TABLE users (name |"), NEW);
        assert_eq!(scope("ALTER TABLE users ADD COLUMN name |"), NEW);
        assert_eq!(scope("ALTER TABLE users ADD COLUMN IF NOT EXISTS name |"), NEW);
        assert_eq!(scope("ALTER TABLE users ADD name VARC|"), NEW);
        assert_eq!(scope("ALTER TABLE users ALTER COLUMN name TYPE |"), CHANGED);
        assert_eq!(scope("ALTER TABLE users ALTER name TYPE |"), CHANGED);
        assert_eq!(scope("ALTER TABLE users ALTER COLUMN name SET DATA TYPE |"), CHANGED);
        assert_eq!(
            scope("ALTER TABLE users ALTER COLUMN \"type\" SET DATA TYPE |"),
            CHANGED
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "ALTER TABLE users MODIFY COLUMN name |"),
            CHANGED
        );
        assert_eq!(
            scope_in(SqlGrammar::MySql, "ALTER TABLE users CHANGE old_name new_name |"),
            CHANGED
        );
        assert_eq!(
            scope_in(SqlGrammar::MsSql, "ALTER TABLE users ALTER COLUMN name |"),
            CHANGED
        );
        assert_eq!(scope_in(SqlGrammar::MsSql, "ALTER TABLE users ALTER (name |"), CHANGED);
        assert_eq!(scope_in(SqlGrammar::MsSql, "ALTER TABLE users ADD (name |"), NEW);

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
        assert!(takes_type(
            SqlGrammar::Cql,
            "ALTER TABLE users ADD age int, nickname te|"
        ));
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
}
