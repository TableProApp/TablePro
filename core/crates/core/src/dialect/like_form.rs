use super::SqlDialect;

/// How a LIKE predicate should read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LikeForm {
    pub negated: bool,
    pub case: LikeCase,
    /// Whether the pattern went through `escape_like_text`, which
    /// decides if the SQL needs an ESCAPE clause.
    pub escaped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LikeCase {
    /// Whatever the column's collation does, which is the engine's own
    /// answer and the one the user's other tools give.
    EngineDefault,
    Insensitive,
}

impl LikeForm {
    /// A Contains, StartsWith or EndsWith filter: the app built the
    /// pattern, so its wildcards are escaped.
    pub fn contains() -> Self {
        Self {
            negated: false,
            case: LikeCase::EngineDefault,
            escaped: true,
        }
    }

    /// `contains` with case ignored whatever the collation does, for a
    /// search box rather than a filter the user reads as SQL.
    pub fn contains_ignoring_case() -> Self {
        Self {
            case: LikeCase::Insensitive,
            ..Self::contains()
        }
    }

    /// A LIKE the user typed, wildcards and all.
    pub fn raw(negated: bool) -> Self {
        Self {
            negated,
            case: LikeCase::EngineDefault,
            escaped: false,
        }
    }

    pub fn insensitive(negated: bool) -> Self {
        Self {
            negated,
            case: LikeCase::Insensitive,
            escaped: false,
        }
    }
}

/// Where a text the user searches for stands in the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPlace {
    Anywhere,
    Start,
    End,
}

impl TextPlace {
    /// The LIKE pattern of a text that is escaped already.
    fn pattern(self, escaped: &str) -> String {
        match self {
            Self::Anywhere => format!("%{escaped}%"),
            Self::Start => format!("{escaped}%"),
            Self::End => format!("%{escaped}"),
        }
    }
}

/// How an engine that limits a LIKE pattern finds a text too long for one.
#[derive(Debug, Clone, Copy)]
pub struct LongTextSearch {
    /// The longest pattern the engine takes, its wildcards included.
    pub pattern_bytes: usize,
    pub predicate: fn(&TextSearch<'_>) -> String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSearch<'a> {
    pub column_sql: &'a str,
    /// The text as typed, with no wildcard escaped.
    pub text_sql: &'a str,
    pub characters: usize,
    pub place: TextPlace,
    pub negated: bool,
}

/// The condition that finds `text` in the column. The text is data, so a
/// search for "50%" matches no more than that. `marker` binds or quotes what
/// the condition compares with.
pub(crate) fn find_text<E>(
    dialect: &dyn SqlDialect,
    column_sql: &str,
    text: &str,
    place: TextPlace,
    form: LikeForm,
    marker: impl FnOnce(&str) -> Result<String, E>,
) -> Result<String, E> {
    let pattern = place.pattern(&dialect.escape_like_text(text));
    match dialect.long_text_search() {
        Some(long) if pattern.len() > long.pattern_bytes => Ok((long.predicate)(&TextSearch {
            column_sql,
            text_sql: &marker(text)?,
            characters: text.chars().count(),
            place,
            negated: form.negated,
        })),
        _ => Ok(dialect.like_predicate(column_sql, &marker(&pattern)?, form)),
    }
}
