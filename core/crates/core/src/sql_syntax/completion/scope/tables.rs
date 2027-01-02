use std::ops::Range;

use super::lexeme::Lexeme;
use super::{CompletionScope, enclosing_group, open_groups, relation_word};
use crate::meta::TableRef;
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::ScriptTokenKind;

// How deep the query that names the entry sits among those around the caret, None for a query the caret is not in.
fn depth_of(entry: &TableEntry, open: &[usize]) -> Option<usize> {
    match entry.group {
        None => Some(0),
        Some(group) => open.iter().position(|&at| at == group).map(|at| at + 1),
    }
}

// Where the caret's query reads its tables: the statement between the semicolons around it, as a SQL Server batch
// holds several, and at each query level around the caret the branch of a UNION, INTERSECT or EXCEPT the caret is in.
pub(super) struct QuerySpan {
    statement: Range<usize>,
    // Each level by the parenthesis that opens its query, None for the statement's top, with its branch.
    pub(super) branches: Vec<(Option<usize>, Range<usize>)>,
}

// How far a lookup reads: the branch of each query level around the caret, or all of the statement those queries
// reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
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

pub(super) fn statement_span(before: &[Lexeme<'_>], after: &[Lexeme<'_>], grammar: SqlGrammar) -> QuerySpan {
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
        .map(|(&level, anchor)| (level, branch_around(&all, anchor, start..end, grammar)))
        .collect();
    QuerySpan {
        statement: start..end,
        branches,
    }
}

// A call's or an expression's parenthesis, as in `coalesce(a.|, 0)`, sits inside a branch.
pub(super) fn opens_query(all: &[&Lexeme<'_>], at: usize) -> bool {
    all.get(at + 1)
        .is_some_and(|next| next.is_word("SELECT") || next.is_word("WITH"))
}

// The branch of the query level at `anchor`, between the set operators or the query's own parentheses around it.
fn branch_around(all: &[&Lexeme<'_>], anchor: usize, statement: Range<usize>, grammar: SqlGrammar) -> Range<usize> {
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
        // PostgreSQL takes MINUS as a column name.
        let minus = grammar == SqlGrammar::Oracle && all[at].is_word("MINUS");
        !names && (minus || SET_OPERATORS.iter().any(|word| all[at].is_word(word)))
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

// The tables a statement names, each under its alias or, with none, its own name.
#[derive(Debug, Default)]
pub(super) struct TableMap {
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
    pub(super) fn collect(lexemes: &[Lexeme<'_>], grammar: SqlGrammar) -> Self {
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
                // MySQL's and Oracle's `orders PARTITION (p0) o` names partitions before the alias. PostgreSQL takes
                // `orders partition (id, total)`, an alias with its column names.
                if matches!(grammar.lexes_like(), SqlGrammar::MySql | SqlGrammar::Oracle)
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
    pub(super) fn lookup(&self, name: &str, open: &[usize], span: &QuerySpan, reach: Reach) -> Option<&TableRef> {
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
    pub(super) fn lookup_anywhere(&self, name: &str, span: &QuerySpan) -> Option<&TableRef> {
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
    pub(super) fn lookup_inside(&self, name: &str, open: &[usize], span: &QuerySpan) -> Option<&TableRef> {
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
    pub(super) fn hides(&self, name: &str, open: &[usize], span: &QuerySpan) -> bool {
        let folded = name.to_lowercase();
        self.entries
            .iter()
            .any(|entry| !entry.name_reaches && span.reaches(entry, open) && entry.table.name.to_lowercase() == folded)
    }

    pub(super) fn target(&self, open: &[usize], span: &QuerySpan) -> Option<&TableRef> {
        self.entries
            .iter()
            .find(|entry| entry.target && span.within(entry, open))
            .map(|entry| &entry.table)
    }

    pub(super) fn writes(&self) -> bool {
        self.entries.iter().any(|entry| entry.target)
    }

    // The table the statement writes, by its own name whatever its alias.
    pub(super) fn written_as(&self, name: &str) -> Option<TableRef> {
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

    pub(super) fn general(&self) -> CompletionScope {
        CompletionScope::General {
            tables_in_statement: self.in_order(),
        }
    }

    pub(super) fn in_order(&self) -> Vec<TableRef> {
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
    match grammar.lexes_like() {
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
        Some(_) if lexeme.is_word("STRAIGHT_JOIN") && grammar.lexes_like() == SqlGrammar::MySql => (None, index),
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
