//! Statement shape hashing and EXPLAIN variant keys for plan comparison.
//!
//! Two runs of `SELECT * FROM users WHERE id = 1` and `SELECT * FROM users WHERE id = 2`
//! share one shape hash (matching `pg_stat_statements` and `SQLQueryFingerprint`),
//! while `EXPLAIN` and `EXPLAIN ANALYZE` stay on separate variant keys.

use sha2::{Digest, Sha256};

use crate::sql_syntax::script::LexicalSettings;
use crate::sql_syntax::{SqlGrammar, SyntaxKind, syntax_tokens};

/// Prefix length folded for shape hashing so multi-hundred-KB dumps stay cheap.
pub const MAX_FINGERPRINT_SOURCE_BYTES: usize = 20_000;

/// Cap on stored variant keys so pathological preambles cannot bloat the index.
pub const MAX_VARIANT_KEY_CHARS: usize = 200;

/// Stored variant key for a driver-built plan with no declared variant id.
pub const PLAN_VARIANT_KEY_DRIVER: &str = "driver";

const PLACEHOLDER: &str = "?";
const COLLAPSED_LIST: &str = "(...)";
const NO_SPACE_BEFORE: &[&str] = &[",", ")", ";", ".", "]", "["];
const NO_SPACE_AFTER: &[&str] = &["(", ".", "["];
const SIGN_PRECEDING_PUNCT: &[&str] = &["(", ",", ";"];

/// Normalize a SQL statement to its comparable shape.
pub fn normalize_sql_shape(sql: &str, grammar: SqlGrammar) -> String {
    let source = truncate_utf8(sql, MAX_FINGERPRINT_SOURCE_BYTES);
    let double_quote_is_string = grammar == SqlGrammar::MySql;

    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut prev_was_literal = false;
    let mut prev_kind: Option<SyntaxKind> = None;
    let mut prev_text = "";
    let mut tokens = syntax_tokens(source, grammar, LexicalSettings::default_for(grammar))
        .into_iter()
        .peekable();

    while let Some(token) = tokens.next() {
        let raw = source.get(token.range.clone()).unwrap_or_default();

        match token.kind {
            SyntaxKind::Comment => continue,
            SyntaxKind::Number => push_literal(&mut parts, &mut prev_was_literal),
            SyntaxKind::String => {
                if double_quote_is_string || !is_double_quoted(raw) {
                    if let Some(prefix) = literal_prefix(raw) {
                        parts.push((prefix.to_owned(), false));
                        prev_was_literal = false;
                    }
                    push_literal(&mut parts, &mut prev_was_literal);
                } else {
                    parts.push((unquote_identifier(raw), false));
                    prev_was_literal = false;
                }
            }
            SyntaxKind::QuotedIdentifier => {
                parts.push((unquote_identifier(raw), false));
                prev_was_literal = false;
            }
            SyntaxKind::Keyword => {
                let upper = raw.to_ascii_uppercase();
                if matches!(upper.as_str(), "NULL" | "TRUE" | "FALSE") {
                    push_literal(&mut parts, &mut prev_was_literal);
                } else {
                    parts.push((upper, true));
                    prev_was_literal = false;
                }
            }
            SyntaxKind::Identifier => {
                if raw.starts_with("@@") {
                    parts.push((raw.to_owned(), false));
                    prev_was_literal = false;
                } else if raw.len() > 1 && raw.starts_with('$') && raw[1..].bytes().all(|b| b.is_ascii_digit()) {
                    push_literal(&mut parts, &mut prev_was_literal);
                } else {
                    parts.push((raw.to_owned(), false));
                    prev_was_literal = false;
                }
            }
            SyntaxKind::Operator => {
                if is_placeholder_operator(raw) {
                    push_literal(&mut parts, &mut prev_was_literal);
                } else if raw == "$"
                    && tokens.peek().is_some_and(|next| {
                        next.kind == SyntaxKind::Number
                            && next.range.start == token.range.end
                            && source
                                .get(next.range.clone())
                                .is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
                    })
                {
                    let _ = tokens.next();
                    push_literal(&mut parts, &mut prev_was_literal);
                    prev_kind = Some(SyntaxKind::Number);
                    prev_text = "";
                    continue;
                } else if !((raw == "-" || raw == "+") && sign_introduces_literal(prev_kind, prev_text)) {
                    parts.push((raw.to_owned(), false));
                    prev_was_literal = false;
                } else {
                    prev_was_literal = false;
                }
            }
            SyntaxKind::Punctuation => {
                parts.push((raw.to_owned(), false));
                prev_was_literal = false;
            }
        }

        prev_kind = Some(token.kind);
        prev_text = raw;
    }

    join_parts(&collapse_lists(parts))
}

/// Process-stable 64-bit digest of [`normalize_sql_shape`].
pub fn sql_shape_hash(sql: &str, grammar: SqlGrammar) -> i64 {
    shape_digest(&normalize_sql_shape(sql, grammar))
}

/// First 8 bytes of SHA-256 as big-endian `i64` (matches Apple's `SQLQueryFingerprint.digest`).
pub fn shape_digest(normalized: &str) -> i64 {
    let hash = Sha256::digest(normalized.as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&hash[..8]);
    i64::from_be_bytes(bytes)
}

/// Normalize an EXPLAIN preamble (upper-case words, single-spaced tokens) while keeping
/// option values like `COSTS OFF` or `FORMAT JSON` distinct.
pub fn normalize_preamble(sql: &str) -> String {
    let mut components: Vec<String> = Vec::new();
    let mut token = String::new();

    let flush = |components: &mut Vec<String>, token: &mut String| {
        if !token.is_empty() {
            components.push(token.to_ascii_uppercase());
            token.clear();
        }
    };

    for ch in sql.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            token.push(ch);
            continue;
        }
        flush(&mut components, &mut token);
        if !ch.is_whitespace() {
            components.push(ch.to_string());
        }
    }
    flush(&mut components, &mut token);
    components.join(" ")
}

/// Stable variant key for a driver-declared [`super::ExplainVariant`].
pub fn plan_variant_key_declared(variant_id: &str) -> String {
    cap_chars(&format!("variant:{variant_id}"), MAX_VARIANT_KEY_CHARS)
}

/// Stable variant key for a typed EXPLAIN preamble.
pub fn plan_variant_key_typed(preamble: &str) -> String {
    cap_chars(&format!("sql:{}", normalize_preamble(preamble)), MAX_VARIANT_KEY_CHARS)
}

fn cap_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn push_literal(parts: &mut Vec<(String, bool)>, prev_was_literal: &mut bool) {
    if !*prev_was_literal {
        parts.push((PLACEHOLDER.to_owned(), false));
        *prev_was_literal = true;
    }
}

fn is_double_quoted(raw: &str) -> bool {
    raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"')
}

fn is_placeholder_operator(raw: &str) -> bool {
    raw == "?"
}

// Match Apple's SQLQueryFingerprint.literalPrefix so dollar-quoted strings like `$$it's$$`
// do not leak body text into the shape hash.
fn literal_prefix(raw: &str) -> Option<&str> {
    let idx = raw.find(['\'', '"'])?;
    if idx == 0 {
        return None;
    }
    let prefix = &raw[..idx];
    let mut chars = prefix.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '&')
        .then_some(prefix)
}

// Only unquote names that need no quotes, so `"a, b"` never merges with two columns `a, b`.
fn unquote_identifier(raw: &str) -> String {
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return raw.to_owned();
    };
    let closing = match first {
        '`' => '`',
        '"' => '"',
        '[' => ']',
        _ => return raw.to_owned(),
    };
    let inner = raw[first.len_utf8()..]
        .strip_suffix(closing)
        .unwrap_or(&raw[first.len_utf8()..]);
    if is_plain_identifier(inner) {
        inner.to_owned()
    } else {
        raw.to_owned()
    }
}

fn is_plain_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn sign_introduces_literal(prev_kind: Option<SyntaxKind>, prev_text: &str) -> bool {
    match prev_kind {
        None | Some(SyntaxKind::Keyword) => true,
        Some(SyntaxKind::Operator) => prev_text != "]",
        Some(SyntaxKind::Punctuation) => SIGN_PRECEDING_PUNCT.contains(&prev_text),
        Some(
            SyntaxKind::Identifier
            | SyntaxKind::Number
            | SyntaxKind::String
            | SyntaxKind::QuotedIdentifier
            | SyntaxKind::Comment,
        ) => false,
    }
}

// Collapse literal lists only after IN or VALUES so function calls like COALESCE(1, 2)
// stay distinct from COALESCE(1, 2, 3).
fn collapse_lists(parts: Vec<(String, bool)>) -> Vec<(String, bool)> {
    let mut out = Vec::with_capacity(parts.len());
    let mut i = 0;
    while i < parts.len() {
        if parts[i].1
            && matches!(parts[i].0.as_str(), "IN" | "VALUES")
            && let Some(end) = literal_list_end(&parts, i)
        {
            out.push(parts[i].clone());
            out.push((COLLAPSED_LIST.to_owned(), false));
            i = end + 1;
            continue;
        }
        out.push(parts[i].clone());
        i += 1;
    }
    out
}

fn literal_list_end(parts: &[(String, bool)], keyword_index: usize) -> Option<usize> {
    let mut index = keyword_index + 1;
    let mut last_closing = None;
    while index < parts.len() && parts[index].0 == "(" {
        let mut scan = index + 1;
        let mut saw_literal = false;
        while scan < parts.len() && parts[scan].0 != ")" {
            if parts[scan].0 == PLACEHOLDER {
                saw_literal = true;
            } else if parts[scan].0 != "," {
                return last_closing;
            }
            scan += 1;
        }
        if !saw_literal {
            return last_closing;
        }
        if scan >= parts.len() {
            return Some(parts.len() - 1);
        }
        last_closing = Some(scan);
        index = scan + 1;
        if index < parts.len() && parts[index].0 == "," {
            index += 1;
        } else {
            break;
        }
    }
    last_closing
}

fn join_parts(parts: &[(String, bool)]) -> String {
    let mut out = String::new();
    for (idx, (part, _)) in parts.iter().enumerate() {
        if idx > 0 {
            let prev = &parts[idx - 1].0;
            let no_space = NO_SPACE_BEFORE.contains(&part.as_str())
                || NO_SPACE_AFTER.contains(&prev.as_str())
                || (part == COLLAPSED_LIST && prev == "(");
            if !no_space {
                out.push(' ');
            }
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_values_comments_and_lists_collapse_to_one_shape() {
        let a = normalize_sql_shape(
            "SELECT * /* note */ FROM \"Users\" WHERE id IN (1, 2, 3) AND active = true",
            SqlGrammar::PostgreSql,
        );
        let b = normalize_sql_shape(
            "select * from Users where id in (4, 5, 6, 7) and active = false -- tail",
            SqlGrammar::PostgreSql,
        );
        assert_eq!(a, b);
        assert_eq!(
            sql_shape_hash("SELECT * FROM users WHERE id = 1", SqlGrammar::PostgreSql),
            sql_shape_hash("select * from users where id = 2", SqlGrammar::PostgreSql)
        );
    }

    #[test]
    fn dollar_placeholders_and_dollar_quoted_strings_collapse() {
        assert_eq!(
            normalize_sql_shape("SELECT * FROM users WHERE id = $1", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT * FROM users WHERE id = 42", SqlGrammar::PostgreSql)
        );
        assert_eq!(
            normalize_sql_shape("SELECT $$it's secret$$ FROM users", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT 'other' FROM users", SqlGrammar::PostgreSql)
        );
    }

    #[test]
    fn quoted_name_with_punctuation_and_function_arity_stay_distinct() {
        assert_ne!(
            normalize_sql_shape("SELECT \"a, b\" FROM t", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT a, b FROM t", SqlGrammar::PostgreSql)
        );
        assert_ne!(
            normalize_sql_shape("SELECT COALESCE(1, 2) FROM t", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT COALESCE(1, 2, 3) FROM t", SqlGrammar::PostgreSql)
        );
    }

    #[test]
    fn unary_sign_collapses_while_binary_minus_stays_distinct() {
        assert_eq!(
            normalize_sql_shape("SELECT * FROM t WHERE a = -1", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT * FROM t WHERE a = 1", SqlGrammar::PostgreSql)
        );
        assert_ne!(
            normalize_sql_shape("SELECT TOTAL - 1 FROM t", SqlGrammar::PostgreSql),
            normalize_sql_shape("SELECT TOTAL + 1 FROM t", SqlGrammar::PostgreSql)
        );
    }

    #[test]
    fn mysql_treats_double_quotes_as_strings() {
        let a = normalize_sql_shape("SELECT \"alpha\" FROM t", SqlGrammar::MySql);
        let b = normalize_sql_shape("SELECT \"beta\" FROM t", SqlGrammar::MySql);
        assert_eq!(a, b);
    }

    #[test]
    fn preamble_normalization_keeps_options_distinct() {
        assert_eq!(
            plan_variant_key_typed("explain  (analyze,buffers)"),
            plan_variant_key_typed("EXPLAIN (ANALYZE, BUFFERS)")
        );
        assert_ne!(
            plan_variant_key_typed("EXPLAIN (COSTS OFF)"),
            plan_variant_key_typed("EXPLAIN (FORMAT JSON)")
        );
        assert_eq!(plan_variant_key_declared("estimated"), "variant:estimated");
    }
}
