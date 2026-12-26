use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign, Sub, SubAssign};

use super::SqlGrammar;
use super::script::lexer::unquoted_name;
use super::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

/// The kinds of session state a statement can create or clear on a
/// connection. Only kinds are tracked; values, object names, and SQL text
/// are never kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SessionStateKinds(u16);

impl SessionStateKinds {
    pub const NONE: Self = Self(0);
    pub const TEMPORARY_OBJECTS: Self = Self(1 << 0);
    pub const SESSION_SETTINGS: Self = Self(1 << 1);
    pub const USER_VARIABLES: Self = Self(1 << 2);
    pub const PREPARED_STATEMENTS: Self = Self(1 << 3);
    pub const HELD_CURSORS: Self = Self(1 << 4);
    pub const SESSION_LOCKS: Self = Self(1 << 5);
    pub const LISTENERS: Self = Self(1 << 6);

    pub const ALL: Self = Self(
        Self::TEMPORARY_OBJECTS.0
            | Self::SESSION_SETTINGS.0
            | Self::USER_VARIABLES.0
            | Self::PREPARED_STATEMENTS.0
            | Self::HELD_CURSORS.0
            | Self::SESSION_LOCKS.0
            | Self::LISTENERS.0,
    );

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitOr for SessionStateKinds {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl BitOrAssign for SessionStateKinds {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for SessionStateKinds {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self {
        self.intersection(rhs)
    }
}

impl BitAndAssign for SessionStateKinds {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

impl Sub for SessionStateKinds {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        self.difference(rhs)
    }
}

impl SubAssign for SessionStateKinds {
    fn sub_assign(&mut self, rhs: Self) {
        self.0 &= !rhs.0;
    }
}

/// What a statement or batch creates and clears on its session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SessionStateEffect {
    pub creates: SessionStateKinds,
    pub clears: SessionStateKinds,
}

impl SessionStateEffect {
    pub const NONE: Self = Self {
        creates: SessionStateKinds::NONE,
        clears: SessionStateKinds::NONE,
    };

    pub const fn is_empty(self) -> bool {
        self.creates.is_empty() && self.clears.is_empty()
    }

    /// Combine this effect with `next` running after it.
    pub const fn followed_by(self, next: Self) -> Self {
        Self {
            creates: self.creates.difference(next.clears).union(next.creates),
            clears: self.clears.union(next.clears),
        }
    }

    /// Apply this effect to the session state currently held.
    pub const fn apply(self, kinds: SessionStateKinds) -> SessionStateKinds {
        kinds.difference(self.clears).union(self.creates)
    }
}

// Past this length a text is usually data such as an INSERT's VALUES list.
const CLASSIFIED_PREFIX_BYTES: usize = 65_536;
const MODIFIER_LOOKAHEAD: usize = 5;

const PG_OBJECT_KINDS: &[&str] = &["TABLE", "VIEW", "SEQUENCE", "FUNCTION", "PROCEDURE", "TYPE"];
const PG_TX_SCOPED_SETS: &[&str] = &["LOCAL", "TRANSACTION", "CONSTRAINTS"];
const PG_SESSION_LOCK_FNS: &[&str] = &[
    "PG_ADVISORY_LOCK",
    "PG_ADVISORY_LOCK_SHARED",
    "PG_TRY_ADVISORY_LOCK",
    "PG_TRY_ADVISORY_LOCK_SHARED",
    "SYS_ADVISORY_LOCK",
    "SYS_ADVISORY_LOCK_SHARED",
    "SYS_TRY_ADVISORY_LOCK",
    "SYS_TRY_ADVISORY_LOCK_SHARED",
];
const MYSQL_GLOBAL_SCOPES: &[&str] = &["GLOBAL", "PERSIST", "PERSIST_ONLY"];
const MYSQL_SESSION_SCOPES: &[&str] = &["SESSION", "LOCAL"];
const MSSQL_TEMP_KINDS: &[&str] = &["TABLE", "PROC", "PROCEDURE"];
const MSSQL_STATEMENT_WORDS: &[&str] = &[
    "SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE", "DROP", "TRUNCATE", "ALTER", "CREATE", "EXEC", "EXECUTE",
    "DECLARE", "IF", "WHILE", "BEGIN", "PRINT", "RETURN", "WAITFOR",
];
const ORACLE_SESSION_VERBS: &[&str] = &["SET", "ENABLE", "DISABLE", "FORCE"];
const SQLITE_OBJECT_KINDS: &[&str] = &["TABLE", "VIEW", "TRIGGER", "INDEX"];
const DUCKDB_OBJECT_KINDS: &[&str] = &["TABLE", "VIEW", "SEQUENCE", "MACRO", "FUNCTION", "TYPE"];

/// Classify what session state `sql` can create or clear under `grammar`.
///
/// Reads at most the first 64 KiB of `sql` across every server reading
/// (including MySQL executable comments). Creates are unioned and clears
/// are intersected across readings so an uncertain executable comment
/// never hides state that a server version could set up.
///
/// `USE` is intentionally not classified; callers track the current
/// database separately.
pub fn session_state_effect(sql: &str, grammar: SqlGrammar) -> SessionStateEffect {
    if !matches!(
        grammar,
        SqlGrammar::PostgreSql
            | SqlGrammar::MySql
            | SqlGrammar::MsSql
            | SqlGrammar::Oracle
            | SqlGrammar::Sqlite
            | SqlGrammar::DuckDb
    ) {
        return SessionStateEffect::NONE;
    }
    let head = classified_prefix(sql);
    let mut creates = SessionStateKinds::NONE;
    let mut clears: Option<SessionStateKinds> = None;

    match ScriptPlan::server_readings(head, grammar) {
        Some(plans) => {
            for plan in plans {
                let reading = plan_effect(head, &plan, grammar);
                creates |= reading.creates;
                clears = Some(match clears {
                    Some(prev) => prev & reading.clears,
                    None => reading.clears,
                });
            }
        }
        None => {
            // Too many executable-comment versions to expand; read as written.
            let plan = ScriptPlan::build(head, grammar, LexicalSettings::default_for(grammar));
            let reading = plan_effect(head, &plan, grammar);
            creates |= reading.creates;
            clears = Some(reading.clears);
        }
    }

    SessionStateEffect {
        creates,
        clears: clears.unwrap_or(SessionStateKinds::NONE),
    }
}

fn classified_prefix(sql: &str) -> &str {
    if sql.len() <= CLASSIFIED_PREFIX_BYTES {
        return sql;
    }
    let mut end = CLASSIFIED_PREFIX_BYTES;
    while end > 0 && !sql.is_char_boundary(end) {
        end -= 1;
    }
    &sql[..end]
}

fn plan_effect(sql: &str, plan: &ScriptPlan, grammar: SqlGrammar) -> SessionStateEffect {
    let mut effect = SessionStateEffect::NONE;
    let mut current: Vec<Tok<'_>> = Vec::new();
    let mut depth: usize = 0;

    for token in plan.tokens(0..sql.len()) {
        let statement = plan.statement_at(token.range.start).map(|stmt| &stmt.range);
        let ends_statement = match token.kind {
            ScriptTokenKind::Directive => true,
            ScriptTokenKind::Semicolon => !statement.is_some_and(|range| range.contains(&token.range.start)),
            _ => false,
        };
        if ends_statement {
            if !current.is_empty() {
                effect = effect.followed_by(statement_effect(&current, grammar));
                current.clear();
                depth = 0;
            }
            continue;
        }
        push_tok(sql, token.kind, token.range, &mut depth, &mut current);
    }
    if !current.is_empty() {
        effect = effect.followed_by(statement_effect(&current, grammar));
    }
    effect
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokKind<'a> {
    Word(&'a str),
    QuotedName(&'a str),
    OpenParen,
    CloseParen,
    Punct(char),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tok<'a> {
    kind: TokKind<'a>,
    depth: usize,
}

impl<'a> Tok<'a> {
    fn word(self) -> Option<&'a str> {
        match self.kind {
            TokKind::Word(text) => Some(text),
            _ => None,
        }
    }

    fn name(self) -> Option<&'a str> {
        match self.kind {
            TokKind::Word(text) | TokKind::QuotedName(text) => Some(text),
            _ => None,
        }
    }

    fn is_word(self, expected: &str) -> bool {
        self.word().is_some_and(|text| text.eq_ignore_ascii_case(expected))
    }

    fn is_any_word(self, expected: &[&str]) -> bool {
        self.word()
            .is_some_and(|text| expected.iter().any(|item| text.eq_ignore_ascii_case(item)))
    }

    fn is_punct(self, ch: char) -> bool {
        self.kind == TokKind::Punct(ch)
    }
}

fn push_tok<'a>(
    sql: &'a str,
    kind: ScriptTokenKind,
    range: std::ops::Range<usize>,
    depth: &mut usize,
    out: &mut Vec<Tok<'a>>,
) {
    let text = sql.get(range).unwrap_or_default();
    match kind {
        ScriptTokenKind::Whitespace
        | ScriptTokenKind::LineComment
        | ScriptTokenKind::BlockComment
        | ScriptTokenKind::Directive
        | ScriptTokenKind::ExecutableMarker => {}
        ScriptTokenKind::Word => out.push(Tok {
            kind: TokKind::Word(text),
            depth: *depth,
        }),
        ScriptTokenKind::QuotedIdentifier => out.push(Tok {
            kind: TokKind::QuotedName(unquoted_name(text)),
            depth: *depth,
        }),
        ScriptTokenKind::OpenParen => {
            out.push(Tok {
                kind: TokKind::OpenParen,
                depth: *depth,
            });
            *depth += 1;
        }
        ScriptTokenKind::CloseParen => {
            *depth = depth.saturating_sub(1);
            out.push(Tok {
                kind: TokKind::CloseParen,
                depth: *depth,
            });
        }
        ScriptTokenKind::Semicolon => out.push(Tok {
            kind: TokKind::Punct(';'),
            depth: *depth,
        }),
        ScriptTokenKind::Punct => {
            let tok_kind = text.chars().next().map_or(TokKind::Other, TokKind::Punct);
            out.push(Tok {
                kind: tok_kind,
                depth: *depth,
            });
        }
        ScriptTokenKind::StringLiteral
        | ScriptTokenKind::DollarQuoted
        | ScriptTokenKind::Number
        | ScriptTokenKind::Unterminated => out.push(Tok {
            kind: TokKind::Other,
            depth: *depth,
        }),
    }
}

fn statement_effect(tokens: &[Tok<'_>], grammar: SqlGrammar) -> SessionStateEffect {
    let Some(start) = tokens.iter().position(|tok| tok.kind != TokKind::OpenParen) else {
        return SessionStateEffect::NONE;
    };
    if tokens.get(start).and_then(|tok| tok.word()).is_none() {
        return SessionStateEffect::NONE;
    }
    match grammar {
        SqlGrammar::PostgreSql => postgres_effect(tokens, start),
        SqlGrammar::MySql => SessionStateEffect {
            creates: mysql_kinds(tokens, start),
            clears: SessionStateKinds::NONE,
        },
        SqlGrammar::MsSql => SessionStateEffect {
            creates: mssql_batch_kinds(tokens),
            clears: SessionStateKinds::NONE,
        },
        SqlGrammar::Oracle => SessionStateEffect {
            creates: oracle_kinds(tokens, start),
            clears: SessionStateKinds::NONE,
        },
        SqlGrammar::Sqlite => SessionStateEffect {
            creates: sqlite_kinds(tokens, start),
            clears: SessionStateKinds::NONE,
        },
        SqlGrammar::DuckDb => SessionStateEffect {
            creates: duckdb_kinds(tokens, start),
            clears: SessionStateKinds::NONE,
        },
        SqlGrammar::ClickHouse | SqlGrammar::Cql | SqlGrammar::Redis | SqlGrammar::Mongo => SessionStateEffect::NONE,
    }
}

fn word_at<'a>(tokens: &[Tok<'a>], index: usize) -> Option<&'a str> {
    tokens.get(index).and_then(|tok| tok.word())
}

fn name_at<'a>(tokens: &[Tok<'a>], index: usize) -> Option<&'a str> {
    tokens.get(index).and_then(|tok| tok.name())
}

fn is_word_at(tokens: &[Tok<'_>], index: usize, expected: &str) -> bool {
    tokens.get(index).is_some_and(|tok| tok.is_word(expected))
}

fn is_punct_at(tokens: &[Tok<'_>], index: usize, ch: char) -> bool {
    tokens.get(index).is_some_and(|tok| tok.is_punct(ch))
}

fn spells(tokens: &[Tok<'_>], start: usize, words: &[&str]) -> bool {
    let Some(end) = start.checked_add(words.len()) else {
        return false;
    };
    let Some(slice) = tokens.get(start..end) else {
        return false;
    };
    slice.iter().zip(words).all(|(tok, word)| tok.is_word(word))
}

fn opens_call(tokens: &[Tok<'_>], index: usize) -> bool {
    tokens.get(index).and_then(|tok| tok.word()).is_some()
        && tokens.get(index + 1).is_some_and(|tok| tok.kind == TokKind::OpenParen)
}

fn creates_temporary(tokens: &[Tok<'_>], start: usize, kinds: &[&str]) -> bool {
    let end = (start + 1 + MODIFIER_LOOKAHEAD).min(tokens.len());
    for index in (start + 1)..end {
        let Some(tok) = tokens.get(index) else {
            return false;
        };
        if tok.word().is_none() {
            return false;
        }
        if tok.is_any_word(&["TEMP", "TEMPORARY"]) {
            return true;
        }
        if tok.is_any_word(kinds) {
            return false;
        }
    }
    false
}

fn creates_in_schema(tokens: &[Tok<'_>], start: usize, kinds: &[&str], is_temp_schema: impl Fn(&str) -> bool) -> bool {
    let end = (start + 1 + MODIFIER_LOOKAHEAD).min(tokens.len());
    let Some(kind_at) = ((start + 1)..end).find(|&index| tokens.get(index).is_some_and(|tok| tok.is_any_word(kinds)))
    else {
        return false;
    };
    let mut name_at = kind_at + 1;
    if spells(tokens, name_at, &["IF", "NOT", "EXISTS"]) {
        name_at += 3;
    }
    let Some(schema) = tokens.get(name_at).and_then(|tok| tok.name()) else {
        return false;
    };
    is_temp_schema(schema) && is_punct_at(tokens, name_at + 1, '.')
}

// --- PostgreSQL ---

fn is_pg_temp_schema(name: &str) -> bool {
    name.len() >= 7 && name.as_bytes()[..7].eq_ignore_ascii_case(b"pg_temp")
}

fn postgres_effect(tokens: &[Tok<'_>], start: usize) -> SessionStateEffect {
    let Some(keyword) = word_at(tokens, start) else {
        return SessionStateEffect::NONE;
    };
    let next = word_at(tokens, start + 1);
    // A prepared statement runs what it holds only when executed.
    let mut creates = if keyword.eq_ignore_ascii_case("PREPARE") {
        SessionStateKinds::NONE
    } else {
        postgres_call_kinds(tokens)
    };
    let mut clears = SessionStateKinds::NONE;

    if keyword.eq_ignore_ascii_case("CREATE") {
        let temporary = creates_temporary(tokens, start, PG_OBJECT_KINDS)
            || creates_in_schema(tokens, start, PG_OBJECT_KINDS, is_pg_temp_schema);
        let drops_on_commit = (0..tokens.len()).any(|i| spells(tokens, i, &["ON", "COMMIT", "DROP"]));
        if temporary && !drops_on_commit {
            creates.insert(SessionStateKinds::TEMPORARY_OBJECTS);
        }
    } else if keyword.eq_ignore_ascii_case("SELECT") || keyword.eq_ignore_ascii_case("WITH") {
        if selects_into_pg_temp(tokens) {
            creates.insert(SessionStateKinds::TEMPORARY_OBJECTS);
        }
    } else if keyword.eq_ignore_ascii_case("SET") {
        if let Some(next_word) = next
            && !PG_TX_SCOPED_SETS
                .iter()
                .any(|scoped| next_word.eq_ignore_ascii_case(scoped))
        {
            creates.insert(SessionStateKinds::SESSION_SETTINGS);
        }
    } else if keyword.eq_ignore_ascii_case("PREPARE") {
        let is_tx = next.is_some_and(|w| w.eq_ignore_ascii_case("TRANSACTION"));
        if !is_tx && name_at(tokens, start + 1).is_some() {
            creates.insert(SessionStateKinds::PREPARED_STATEMENTS);
        }
    } else if keyword.eq_ignore_ascii_case("DECLARE") {
        if declares_held_cursor(tokens, start) {
            creates.insert(SessionStateKinds::HELD_CURSORS);
        }
    } else if keyword.eq_ignore_ascii_case("LISTEN") {
        creates.insert(SessionStateKinds::LISTENERS);
    } else if keyword.eq_ignore_ascii_case("DISCARD") {
        // `RESET ALL` leaves `role` and `session_authorization` alone; only `DISCARD ALL` clears everything.
        match next {
            Some(w) if w.eq_ignore_ascii_case("ALL") => clears = SessionStateKinds::ALL,
            Some(w) if w.eq_ignore_ascii_case("TEMP") || w.eq_ignore_ascii_case("TEMPORARY") => {
                clears = SessionStateKinds::TEMPORARY_OBJECTS;
            }
            _ => {}
        }
    } else if keyword.eq_ignore_ascii_case("DEALLOCATE") {
        let target = if next.is_some_and(|w| w.eq_ignore_ascii_case("PREPARE")) {
            word_at(tokens, start + 2)
        } else {
            next
        };
        if target.is_some_and(|w| w.eq_ignore_ascii_case("ALL")) {
            clears = SessionStateKinds::PREPARED_STATEMENTS;
        }
    } else if keyword.eq_ignore_ascii_case("UNLISTEN") && is_punct_at(tokens, start + 1, '*') {
        clears = SessionStateKinds::LISTENERS;
    }

    SessionStateEffect { creates, clears }
}

fn postgres_call_kinds(tokens: &[Tok<'_>]) -> SessionStateKinds {
    let mut kinds = SessionStateKinds::NONE;
    for index in 0..tokens.len() {
        if !opens_call(tokens, index) {
            continue;
        }
        let Some(name) = word_at(tokens, index) else {
            continue;
        };
        if PG_SESSION_LOCK_FNS
            .iter()
            .any(|fn_name| name.eq_ignore_ascii_case(fn_name))
        {
            kinds.insert(SessionStateKinds::SESSION_LOCKS);
        } else if name.eq_ignore_ascii_case("SET_CONFIG") && !is_tx_local_set_config(tokens, index + 1) {
            kinds.insert(SessionStateKinds::SESSION_SETTINGS);
        }
    }
    kinds
}

// `set_config(name, value, true)` lasts only until the transaction ends.
fn is_tx_local_set_config(tokens: &[Tok<'_>], open_index: usize) -> bool {
    let Some(outside_depth) = tokens.get(open_index).map(|tok| tok.depth) else {
        return false;
    };
    let mut argument = 0usize;
    let mut third_count = 0usize;
    let mut third_is_true = false;
    for tok in tokens.iter().skip(open_index + 1) {
        if tok.kind == TokKind::CloseParen && tok.depth == outside_depth {
            break;
        }
        if tok.is_punct(',') && tok.depth == outside_depth + 1 {
            argument += 1;
        } else if argument == 2 {
            third_count += 1;
            third_is_true = third_count == 1 && tok.is_word("TRUE");
        }
    }
    third_count == 1 && third_is_true
}

fn selects_into_pg_temp(tokens: &[Tok<'_>]) -> bool {
    for index in 0..tokens.len() {
        if !is_word_at(tokens, index, "INTO") {
            continue;
        }
        let Some(target) = name_at(tokens, index + 1) else {
            continue;
        };
        let is_temp_kw = tokens
            .get(index + 1)
            .is_some_and(|tok| tok.is_word("TEMP") || tok.is_word("TEMPORARY"));
        if is_temp_kw || (is_pg_temp_schema(target) && is_punct_at(tokens, index + 2, '.')) {
            return true;
        }
    }
    false
}

fn declares_held_cursor(tokens: &[Tok<'_>], start: usize) -> bool {
    let end = tokens
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, tok)| tok.is_word("FOR"))
        .map_or(tokens.len(), |(index, _)| index);
    ((start + 1)..end).any(|index| spells(tokens, index, &["WITH", "HOLD"]))
}

// --- MySQL and MariaDB ---

fn mysql_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    let Some(keyword) = word_at(tokens, start) else {
        return SessionStateKinds::NONE;
    };
    let next = word_at(tokens, start + 1);
    let mut kinds = SessionStateKinds::NONE;

    if keyword.eq_ignore_ascii_case("CREATE") {
        if creates_temporary(tokens, start, &["TABLE"]) {
            kinds.insert(SessionStateKinds::TEMPORARY_OBJECTS);
        } else if is_mysql_routine_definition(tokens, start) {
            return SessionStateKinds::NONE;
        }
    } else if keyword.eq_ignore_ascii_case("SET") {
        kinds.insert(mysql_set_kinds(tokens, start + 1));
    } else if keyword.eq_ignore_ascii_case("PREPARE") {
        return if name_at(tokens, start + 1).is_some() {
            SessionStateKinds::PREPARED_STATEMENTS
        } else {
            SessionStateKinds::NONE
        };
    } else if keyword.eq_ignore_ascii_case("LOCK")
        && next.is_some_and(|w| w.eq_ignore_ascii_case("TABLE") || w.eq_ignore_ascii_case("TABLES"))
    {
        kinds.insert(SessionStateKinds::SESSION_LOCKS);
    }

    if (0..tokens.len()).any(|i| opens_call(tokens, i) && is_word_at(tokens, i, "GET_LOCK")) {
        kinds.insert(SessionStateKinds::SESSION_LOCKS);
    }
    if assigns_mysql_user_variable(tokens) {
        kinds.insert(SessionStateKinds::USER_VARIABLES);
    }
    kinds
}

fn is_mysql_routine_definition(tokens: &[Tok<'_>], start: usize) -> bool {
    let end = (start + 1 + MODIFIER_LOOKAHEAD).min(tokens.len());
    ((start + 1)..end).any(|i| {
        tokens
            .get(i)
            .is_some_and(|tok| tok.is_any_word(&["PROCEDURE", "FUNCTION", "TRIGGER", "EVENT"]))
    })
}

fn mysql_set_kinds(tokens: &[Tok<'_>], first: usize) -> SessionStateKinds {
    if first >= tokens.len() {
        return SessionStateKinds::NONE;
    }
    let next = word_at(tokens, first);
    let after = word_at(tokens, first + 1);
    if after.is_some_and(|w| w.eq_ignore_ascii_case("TRANSACTION")) {
        return match next {
            Some(w) if MYSQL_SESSION_SCOPES.iter().any(|s| w.eq_ignore_ascii_case(s)) => {
                SessionStateKinds::SESSION_SETTINGS
            }
            _ => SessionStateKinds::NONE,
        };
    }
    if let Some(w) = next {
        if w.eq_ignore_ascii_case("PASSWORD")
            || w.eq_ignore_ascii_case("STATEMENT")
            || w.eq_ignore_ascii_case("TRANSACTION")
            || w.eq_ignore_ascii_case("RESOURCE")
            || (w.eq_ignore_ascii_case("DEFAULT") && after.is_some_and(|a| a.eq_ignore_ascii_case("ROLE")))
        {
            return SessionStateKinds::NONE;
        }
        if w.eq_ignore_ascii_case("NAMES")
            || w.eq_ignore_ascii_case("CHARACTER")
            || w.eq_ignore_ascii_case("CHARSET")
            || w.eq_ignore_ascii_case("ROLE")
        {
            return SessionStateKinds::SESSION_SETTINGS;
        }
    }
    mysql_assignment_kinds(tokens, first)
}

fn mysql_assignment_kinds(tokens: &[Tok<'_>], first: usize) -> SessionStateKinds {
    let Some(base_depth) = tokens.get(first).map(|tok| tok.depth) else {
        return SessionStateKinds::NONE;
    };
    let mut kinds = SessionStateKinds::NONE;
    let mut session_scope = true;
    let mut starts_assignment = true;

    for index in first..tokens.len() {
        let Some(tok) = tokens.get(index) else {
            break;
        };
        if tok.is_punct(',') && tok.depth == base_depth {
            starts_assignment = true;
            continue;
        }
        if !starts_assignment {
            continue;
        }
        starts_assignment = false;

        if is_mysql_user_var_at(tokens, index) {
            kinds.insert(SessionStateKinds::USER_VARIABLES);
        } else if is_punct_at(tokens, index, '@') && is_punct_at(tokens, index + 1, '@') {
            let scope = word_at(tokens, index + 2);
            let is_global = scope.is_some_and(|s| MYSQL_GLOBAL_SCOPES.iter().any(|g| s.eq_ignore_ascii_case(g)))
                && is_punct_at(tokens, index + 3, '.');
            if !is_global {
                kinds.insert(SessionStateKinds::SESSION_SETTINGS);
            }
        } else if let Some(word) = tok.word() {
            if MYSQL_GLOBAL_SCOPES.iter().any(|g| word.eq_ignore_ascii_case(g)) {
                session_scope = false;
            } else if MYSQL_SESSION_SCOPES.iter().any(|s| word.eq_ignore_ascii_case(s)) {
                session_scope = true;
                kinds.insert(SessionStateKinds::SESSION_SETTINGS);
            } else if session_scope {
                kinds.insert(SessionStateKinds::SESSION_SETTINGS);
            }
        }
    }
    kinds
}

// MySQL's lexer emits `@foo` as one Word token, and `@'foo'` / `` @`foo` `` as Punct('@') followed by a name/string.
// `@@foo` is emitted as two Punct('@') tokens.
fn is_mysql_user_var_at(tokens: &[Tok<'_>], index: usize) -> bool {
    let Some(tok) = tokens.get(index) else {
        return false;
    };
    if tok.word().is_some_and(|w| w.starts_with('@') && !w.starts_with("@@")) {
        return true;
    }
    let prev_at = index.checked_sub(1).is_some_and(|prev| is_punct_at(tokens, prev, '@'));
    tok.is_punct('@') && !prev_at && !is_punct_at(tokens, index + 1, '@')
}

fn assigns_mysql_user_variable(tokens: &[Tok<'_>]) -> bool {
    for index in 0..tokens.len() {
        if !is_mysql_user_var_at(tokens, index) {
            continue;
        }
        if index
            .checked_sub(1)
            .is_some_and(|prev| is_word_at(tokens, prev, "INTO"))
        {
            return true;
        }
        let colon_at = if tokens.get(index).is_some_and(|tok| tok.word().is_some()) {
            index + 1
        } else {
            index + 2
        };
        if is_punct_at(tokens, colon_at, ':') && is_punct_at(tokens, colon_at + 1, '=') {
            return true;
        }
    }
    false
}

// --- SQL Server ---

// A T-SQL batch keeps its semicolons and can also hold multiple statements separated only by newlines.
fn mssql_batch_kinds(tokens: &[Tok<'_>]) -> SessionStateKinds {
    let mut kinds = SessionStateKinds::NONE;
    for piece in tokens.split(|tok| tok.is_punct(';')) {
        if !piece.is_empty() {
            kinds.insert(mssql_piece_kinds(piece));
        }
    }
    kinds
}

fn mssql_piece_kinds(tokens: &[Tok<'_>]) -> SessionStateKinds {
    let Some(start) = tokens.iter().position(|tok| tok.kind != TokKind::OpenParen) else {
        return SessionStateKinds::NONE;
    };
    let mut kinds = mssql_head_kinds(tokens, start);
    let mut update_awaits_set = false;

    for (index, tok) in tokens.iter().enumerate() {
        if tok.depth != 0 {
            continue;
        }
        let prev_is = |expected: &[&str]| {
            index
                .checked_sub(1)
                .and_then(|p| tokens.get(p))
                .is_some_and(|t| t.is_any_word(expected))
        };
        if tok.is_word("CREATE") {
            if creates_mssql_temporary(tokens, index) {
                kinds.insert(SessionStateKinds::TEMPORARY_OBJECTS);
            }
            update_awaits_set = false;
        } else if tok.is_word("INTO") && names_mssql_temporary(tokens, index + 1) && selects_before(tokens, index) {
            kinds.insert(SessionStateKinds::TEMPORARY_OBJECTS);
        } else if tok.is_word("UPDATE") && !prev_is(&["ON", "FOR"]) {
            update_awaits_set = !is_word_at(tokens, index + 1, "STATISTICS")
                && tokens.get(index + 1).is_none_or(|n| n.kind != TokKind::OpenParen);
        } else if tok.is_word("SET") {
            let fk_action =
                prev_is(&["DELETE", "UPDATE"]) && index.checked_sub(2).is_some_and(|p| is_word_at(tokens, p, "ON"));
            if !fk_action
                && !std::mem::take(&mut update_awaits_set)
                && let Some(next) = word_at(tokens, index + 1)
                && !next.starts_with('@')
            {
                kinds.insert(SessionStateKinds::SESSION_SETTINGS);
            }
        } else if tok.is_any_word(&["EXEC", "EXECUTE"]) {
            kinds.insert(if is_word_at(tokens, index + 1, "AS") {
                SessionStateKinds::SESSION_SETTINGS
            } else {
                mssql_procedure_kinds(tokens, index + 1)
            });
            update_awaits_set = false;
        } else if tok.is_word("DECLARE") {
            if declares_global_cursor(tokens, index) {
                kinds.insert(SessionStateKinds::HELD_CURSORS);
            }
            update_awaits_set = false;
        } else if tok.is_any_word(MSSQL_STATEMENT_WORDS) {
            update_awaits_set = false;
        }
    }
    kinds
}

fn mssql_head_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    if is_word_at(tokens, start, "EXEC") || is_word_at(tokens, start, "EXECUTE") {
        return if is_word_at(tokens, start + 1, "AS") {
            SessionStateKinds::SESSION_SETTINGS
        } else {
            mssql_procedure_kinds(tokens, start + 1)
        };
    }
    mssql_procedure_kinds(tokens, start)
}

fn selects_before(tokens: &[Tok<'_>], into_index: usize) -> bool {
    tokens[..into_index]
        .iter()
        .rev()
        .find(|tok| tok.depth == 0 && tok.is_any_word(&["SELECT", "WITH", "INSERT", "MERGE", "DELETE"]))
        .is_some_and(|tok| tok.is_any_word(&["SELECT", "WITH"]))
}

fn creates_mssql_temporary(tokens: &[Tok<'_>], start: usize) -> bool {
    let end = (start + 1 + MODIFIER_LOOKAHEAD).min(tokens.len());
    let Some(kind_at) =
        ((start + 1)..end).find(|&i| tokens.get(i).is_some_and(|tok| tok.is_any_word(MSSQL_TEMP_KINDS)))
    else {
        return false;
    };
    names_mssql_temporary(tokens, kind_at + 1)
}

fn names_mssql_temporary(tokens: &[Tok<'_>], index: usize) -> bool {
    tokens
        .get(index)
        .and_then(|tok| tok.name())
        .is_some_and(|name| name.starts_with('#'))
}

fn mssql_procedure_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    let mut index = start;
    if word_at(tokens, index).is_some_and(|w| w.starts_with('@')) && is_punct_at(tokens, index + 1, '=') {
        index += 2;
    }
    while is_punct_at(tokens, index + 1, '.') && tokens.get(index + 2).and_then(|tok| tok.name()).is_some() {
        index += 2;
    }
    let Some(name) = tokens.get(index).and_then(|tok| tok.name()) else {
        return SessionStateKinds::NONE;
    };
    if name.eq_ignore_ascii_case("SP_SET_SESSION_CONTEXT") || name.eq_ignore_ascii_case("SP_SETAPPROLE") {
        SessionStateKinds::SESSION_SETTINGS
    } else if name.eq_ignore_ascii_case("SP_GETAPPLOCK") {
        SessionStateKinds::SESSION_LOCKS
    } else {
        SessionStateKinds::NONE
    }
}

fn declares_global_cursor(tokens: &[Tok<'_>], start: usize) -> bool {
    if name_at(tokens, start + 1).is_none_or(|name| name.starts_with('@')) {
        return false;
    }
    let end = tokens
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, tok)| tok.is_word("FOR"))
        .map_or(tokens.len(), |(index, _)| index);
    let slice = &tokens[start + 1..end];
    slice.iter().any(|tok| tok.is_word("CURSOR")) && !slice.iter().any(|tok| tok.is_word("LOCAL"))
}

// --- Oracle, SQLite, and DuckDB ---

fn oracle_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    let Some(keyword) = word_at(tokens, start) else {
        return SessionStateKinds::NONE;
    };
    if keyword.eq_ignore_ascii_case("ALTER") {
        let is_session = is_word_at(tokens, start + 1, "SESSION");
        let has_verb = tokens
            .get(start + 2)
            .is_some_and(|tok| tok.is_any_word(ORACLE_SESSION_VERBS));
        return if is_session && has_verb {
            SessionStateKinds::SESSION_SETTINGS
        } else {
            SessionStateKinds::NONE
        };
    }
    if keyword.eq_ignore_ascii_case("SET") && is_word_at(tokens, start + 1, "ROLE") {
        return SessionStateKinds::SESSION_SETTINGS;
    }
    if keyword.eq_ignore_ascii_case("CREATE") {
        let is_private = spells(tokens, start + 1, &["PRIVATE", "TEMPORARY", "TABLE"]);
        let preserved = (0..tokens.len()).any(|i| spells(tokens, i, &["PRESERVE", "DEFINITION"]));
        if is_private && preserved {
            return SessionStateKinds::TEMPORARY_OBJECTS;
        }
    }
    SessionStateKinds::NONE
}

fn sqlite_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    if !is_word_at(tokens, start, "CREATE") {
        return SessionStateKinds::NONE;
    }
    let temporary = creates_temporary(tokens, start, SQLITE_OBJECT_KINDS)
        || creates_in_schema(tokens, start, SQLITE_OBJECT_KINDS, |s| s.eq_ignore_ascii_case("TEMP"));
    if temporary {
        SessionStateKinds::TEMPORARY_OBJECTS
    } else {
        SessionStateKinds::NONE
    }
}

fn duckdb_kinds(tokens: &[Tok<'_>], start: usize) -> SessionStateKinds {
    let Some(keyword) = word_at(tokens, start) else {
        return SessionStateKinds::NONE;
    };
    if keyword.eq_ignore_ascii_case("CREATE") {
        let temporary = creates_temporary(tokens, start, DUCKDB_OBJECT_KINDS)
            || creates_in_schema(tokens, start, DUCKDB_OBJECT_KINDS, |s| s.eq_ignore_ascii_case("TEMP"));
        return if temporary {
            SessionStateKinds::TEMPORARY_OBJECTS
        } else {
            SessionStateKinds::NONE
        };
    }
    if keyword.eq_ignore_ascii_case("SET") {
        let Some(next) = word_at(tokens, start + 1) else {
            return SessionStateKinds::NONE;
        };
        if next.eq_ignore_ascii_case("GLOBAL") || next.eq_ignore_ascii_case("LOCAL") {
            return SessionStateKinds::NONE;
        }
        return if next.eq_ignore_ascii_case("VARIABLE") {
            SessionStateKinds::USER_VARIABLES
        } else {
            SessionStateKinds::SESSION_SETTINGS
        };
    }
    SessionStateKinds::NONE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(sql: &str, grammar: SqlGrammar) -> SessionStateEffect {
        session_state_effect(sql, grammar)
    }

    fn creates(sql: &str, grammar: SqlGrammar) -> SessionStateKinds {
        effect(sql, grammar).creates
    }

    fn clears(sql: &str, grammar: SqlGrammar) -> SessionStateKinds {
        effect(sql, grammar).clears
    }

    #[test]
    fn effect_algebra_applies_clears_and_creates_in_order() {
        let create_temp = SessionStateEffect {
            creates: SessionStateKinds::TEMPORARY_OBJECTS,
            clears: SessionStateKinds::NONE,
        };
        let create_set = SessionStateEffect {
            creates: SessionStateKinds::SESSION_SETTINGS,
            clears: SessionStateKinds::NONE,
        };
        let discard_all = SessionStateEffect {
            creates: SessionStateKinds::NONE,
            clears: SessionStateKinds::ALL,
        };
        assert_eq!(
            create_temp.followed_by(discard_all),
            SessionStateEffect {
                creates: SessionStateKinds::NONE,
                clears: SessionStateKinds::ALL,
            }
        );
        assert_eq!(
            discard_all
                .followed_by(create_set)
                .apply(SessionStateKinds::TEMPORARY_OBJECTS),
            SessionStateKinds::SESSION_SETTINGS
        );
    }

    #[test]
    fn postgres_session_state_and_exclusions() {
        let pg = SqlGrammar::PostgreSql;
        assert_eq!(
            creates("CREATE TEMP TABLE t (id int)", pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TEMPORARY VIEW v AS SELECT 1", pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TABLE pg_temp.t (id int)", pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TABLE IF NOT EXISTS pg_temp_3.t (id int)", pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TEMP TABLE t (id int) ON COMMIT DROP", pg),
            SessionStateKinds::NONE
        );
        assert_eq!(
            creates("SELECT id INTO TEMP t FROM orders", pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates(r#"SELECT id INTO "pg_temp".t FROM orders"#, pg),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates(r#"SELECT id INTO "temp" FROM orders"#, pg),
            SessionStateKinds::NONE
        );
        assert_eq!(
            creates("SET search_path = staging", pg),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(creates("SET LOCAL search_path = staging", pg), SessionStateKinds::NONE);
        assert_eq!(
            creates("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE", pg),
            SessionStateKinds::NONE
        );
        assert_eq!(creates("SET CONSTRAINTS ALL DEFERRED", pg), SessionStateKinds::NONE);
        assert_eq!(
            creates("SELECT set_config('search_path', 'staging', false)", pg),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("SELECT set_config('search_path', 'staging', true)", pg),
            SessionStateKinds::NONE
        );
        assert_eq!(
            creates("PREPARE p AS SELECT $1", pg),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(
            creates(r#"PREPARE "p" AS SELECT $1"#, pg),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(
            creates(r#"PREPARE "TRANSACTION" AS SELECT $1"#, pg),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(creates("PREPARE TRANSACTION 'tx1'", pg), SessionStateKinds::NONE);
        assert_eq!(
            creates("DECLARE c CURSOR WITH HOLD FOR SELECT 1", pg),
            SessionStateKinds::HELD_CURSORS
        );
        assert_eq!(creates("DECLARE c CURSOR FOR SELECT 1", pg), SessionStateKinds::NONE);
        assert_eq!(
            creates("SELECT pg_advisory_lock(42)", pg),
            SessionStateKinds::SESSION_LOCKS
        );
        assert_eq!(creates("SELECT pg_advisory_xact_lock(42)", pg), SessionStateKinds::NONE);
        assert_eq!(creates("LISTEN orders_changed", pg), SessionStateKinds::LISTENERS);
    }

    #[test]
    fn postgres_clear_rules_and_reset_all() {
        let pg = SqlGrammar::PostgreSql;
        assert_eq!(clears("RESET ALL", pg), SessionStateKinds::NONE);
        assert_eq!(clears("RESET search_path", pg), SessionStateKinds::NONE);
        assert_eq!(clears("DISCARD ALL", pg), SessionStateKinds::ALL);
        assert_eq!(clears("DISCARD TEMP", pg), SessionStateKinds::TEMPORARY_OBJECTS);
        assert_eq!(clears("DISCARD TEMPORARY", pg), SessionStateKinds::TEMPORARY_OBJECTS);
        assert_eq!(clears("DEALLOCATE ALL", pg), SessionStateKinds::PREPARED_STATEMENTS);
        assert_eq!(
            clears("DEALLOCATE PREPARE ALL", pg),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(clears("UNLISTEN *", pg), SessionStateKinds::LISTENERS);
        assert_eq!(clears("UNLISTEN orders_changed", pg), SessionStateKinds::NONE);
        assert_eq!(
            effect("CREATE TEMP TABLE t (id int); DISCARD TEMP", pg),
            SessionStateEffect {
                creates: SessionStateKinds::NONE,
                clears: SessionStateKinds::TEMPORARY_OBJECTS,
            }
        );
    }

    #[test]
    fn mysql_session_state_and_executable_comments() {
        let my = SqlGrammar::MySql;
        assert_eq!(creates("SET GLOBAL max_connections = 100", my), SessionStateKinds::NONE);
        assert_eq!(
            creates("SET PERSIST sort_buffer_size = 1024", my),
            SessionStateKinds::NONE
        );
        assert_eq!(
            creates("SET PERSIST_ONLY sort_buffer_size = 1024", my),
            SessionStateKinds::NONE
        );
        assert_eq!(creates("SET @@global.sql_mode = ''", my), SessionStateKinds::NONE);
        assert_eq!(
            creates("SET SESSION sql_mode = ''", my),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("SET LOCAL sql_mode = ''", my),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(creates("SET NAMES utf8mb4", my), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(creates("SET CHARSET utf8mb4", my), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(
            creates("SET CHARACTER SET utf8mb4", my),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(creates("SET ROLE analyst", my), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(creates("SET @v = 1", my), SessionStateKinds::USER_VARIABLES);
        assert_eq!(creates("SELECT @v := 1", my), SessionStateKinds::USER_VARIABLES);
        assert_eq!(creates("SELECT 1 INTO @v", my), SessionStateKinds::USER_VARIABLES);
        assert_eq!(creates("SELECT @'v' := 1", my), SessionStateKinds::USER_VARIABLES);
        assert_eq!(creates("SELECT @v = 1", my), SessionStateKinds::NONE);
        assert_eq!(
            creates("SET GLOBAL max_connections = 100, @u = 2", my),
            SessionStateKinds::USER_VARIABLES
        );
        assert_eq!(
            creates("CREATE TEMPORARY TABLE t (id int)", my),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("PREPARE s FROM 'SELECT 1'", my),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(
            creates("PREPARE `s` FROM 'SELECT 1'", my),
            SessionStateKinds::PREPARED_STATEMENTS
        );
        assert_eq!(creates("LOCK TABLES t WRITE", my), SessionStateKinds::SESSION_LOCKS);
        assert_eq!(creates("SELECT GET_LOCK('k', 5)", my), SessionStateKinds::SESSION_LOCKS);
        // Executable comment counts because some MySQL versions run it.
        assert_eq!(
            creates("SELECT 1; /*!50100 SET NAMES utf8mb4 */", my),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("CREATE /*!50100 TEMPORARY */ TABLE t (id int)", my),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        // A regular block comment does not count.
        assert_eq!(creates("SELECT 1 /* SET NAMES utf8mb4 */", my), SessionStateKinds::NONE);
    }

    #[test]
    fn mssql_session_state_and_exclusions() {
        let ms = SqlGrammar::MsSql;
        assert_eq!(
            creates("CREATE TABLE #t (id int)", ms),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE PROC #p AS SELECT 1", ms),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE PROCEDURE [#p] AS SELECT 1", ms),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("SELECT * INTO #t FROM orders", ms),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(creates("SET NOCOUNT ON", ms), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(creates("SET @x = 1", ms), SessionStateKinds::NONE);
        assert_eq!(creates("UPDATE t SET a = 1 WHERE id = 2", ms), SessionStateKinds::NONE);
        assert_eq!(
            creates("EXECUTE AS USER = 'reader'", ms),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("EXEC sp_set_session_context @key = N'k', @value = 1", ms),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("EXEC sp_setapprole 'app', 'pw'", ms),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("EXEC @rc = dbo.sp_getapplock @Resource = 'r'", ms),
            SessionStateKinds::SESSION_LOCKS
        );
        assert_eq!(
            creates("DECLARE c CURSOR FOR SELECT 1", ms),
            SessionStateKinds::HELD_CURSORS
        );
        assert_eq!(
            creates("DECLARE [c] CURSOR FOR SELECT 1", ms),
            SessionStateKinds::HELD_CURSORS
        );
        assert_eq!(
            creates("DECLARE [c] CURSOR LOCAL FOR SELECT 1", ms),
            SessionStateKinds::NONE
        );
        assert_eq!(
            creates("DECLARE c CURSOR LOCAL FOR SELECT 1", ms),
            SessionStateKinds::NONE
        );
        assert_eq!(creates("DECLARE @c CURSOR", ms), SessionStateKinds::NONE);
        // Multi-statement batch without semicolons.
        assert_eq!(
            creates("SELECT 1\nSET NOCOUNT ON", ms),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("SELECT 1\nCREATE TABLE #t (id int)", ms),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
    }

    #[test]
    fn oracle_sqlite_and_duckdb_rules() {
        let ora = SqlGrammar::Oracle;
        assert_eq!(
            creates("ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'", ora),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(
            creates("ALTER SESSION ENABLE PARALLEL DML", ora),
            SessionStateKinds::SESSION_SETTINGS
        );
        assert_eq!(creates("SET ROLE analyst", ora), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(
            creates(
                "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id number) ON COMMIT PRESERVE DEFINITION",
                ora
            ),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates(
                "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id number) ON COMMIT DROP DEFINITION",
                ora
            ),
            SessionStateKinds::NONE
        );

        let sq = SqlGrammar::Sqlite;
        assert_eq!(
            creates("CREATE TEMP TABLE t (id int)", sq),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TABLE temp.t (id int)", sq),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(creates("CREATE TABLE t (id int)", sq), SessionStateKinds::NONE);

        let dd = SqlGrammar::DuckDb;
        assert_eq!(
            creates("CREATE TEMP TABLE t (id int)", dd),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(
            creates("CREATE TABLE temp.t (id int)", dd),
            SessionStateKinds::TEMPORARY_OBJECTS
        );
        assert_eq!(creates("SET VARIABLE x = 1", dd), SessionStateKinds::USER_VARIABLES);
        assert_eq!(creates("SET threads = 4", dd), SessionStateKinds::SESSION_SETTINGS);
        assert_eq!(creates("SET GLOBAL threads = 4", dd), SessionStateKinds::NONE);
        assert_eq!(creates("SET LOCAL threads = 4", dd), SessionStateKinds::NONE);
    }

    #[test]
    fn use_and_unsupported_grammars_return_empty() {
        for grammar in SqlGrammar::SQL {
            assert_eq!(
                effect("USE analytics", grammar),
                SessionStateEffect::NONE,
                "{grammar:?}"
            );
        }
        for grammar in [
            SqlGrammar::ClickHouse,
            SqlGrammar::Cql,
            SqlGrammar::Redis,
            SqlGrammar::Mongo,
        ] {
            assert_eq!(effect("SET x = 1", grammar), SessionStateEffect::NONE, "{grammar:?}");
        }
    }

    #[test]
    fn prefix_cap_ignores_statements_past_64k() {
        let padding = "SELECT 1; ".repeat(7_000);
        assert!(padding.len() > CLASSIFIED_PREFIX_BYTES);
        let sql = format!("{padding}SET search_path = staging");
        assert_eq!(creates(&sql, SqlGrammar::PostgreSql), SessionStateKinds::NONE);
    }
}
