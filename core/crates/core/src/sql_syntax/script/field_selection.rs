// PostgreSQL runs `(x).f` as `f(x)` when `x` has no field `f`, so `(1234).pg_cancel_backend` calls the function with no
// parenthesis to find it by. In `p.f` the function gets a row of `p`, which a built-in takes only where `p` is the value
// of a function in FROM, so a dotted name counts only in a statement that has a parenthesis or a value keyword:
// `SELECT j.schedule FROM jobs j` stays a column. `$1.f` is no call here: text sent as a statement binds no parameter.

use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::statement_access::{Code, Kind, spelled_in_escapes};

// PostgreSQL's grammar calls these without a parenthesis, and FROM takes them as it takes any function.
const VALUE_KEYWORDS: [&str; 12] = [
    "CURRENT_DATE",
    "CURRENT_TIME",
    "CURRENT_TIMESTAMP",
    "LOCALTIME",
    "LOCALTIMESTAMP",
    "CURRENT_ROLE",
    "CURRENT_USER",
    "SESSION_USER",
    "SYSTEM_USER",
    "USER",
    "CURRENT_CATALOG",
    "CURRENT_SCHEMA",
];

const TABLE_INTRODUCERS: [&str; 3] = ["JOIN", "INTO", "UPDATE"];

// For each token of `part`, whether it names a function PostgreSQL calls by field selection. One pass, so a long
// dotted chain or a long column list stays linear.
pub(in crate::sql_syntax) fn field_selections(part: &[Code<'_>], grammar: SqlGrammar) -> Vec<bool> {
    let mut selected = vec![false; part.len()];
    if grammar.lexes_like() != SqlGrammar::PostgreSql {
        return selected;
    }
    let lists_function = part
        .iter()
        .any(|token| token.kind == Kind::Open || token.is_word(&VALUE_KEYWORDS));
    // The first name of the dotted chain a name ends; `None` when the chain starts at a value, as `(x).f` does.
    let mut chain_head: Vec<Option<usize>> = vec![None; part.len()];
    let mut last_open: Vec<usize> = Vec::new();
    for index in 0..part.len() {
        let token = &part[index];
        if token.kind == Kind::Open {
            if last_open.len() <= token.depth {
                last_open.resize(token.depth + 1, 0);
            }
            last_open[token.depth] = index;
        }
        if !matches!(token.kind, Kind::Word | Kind::Quoted) {
            continue;
        }
        let start = match spelled_in_escapes(part, index) {
            true => index - 2,
            false => index,
        };
        if start == 0 || !is_period(&part[start - 1]) {
            chain_head[index] = Some(start);
            continue;
        }
        let head = start
            .checked_sub(2)
            .filter(|&before| matches!(part[before].kind, Kind::Word | Kind::Quoted))
            .and_then(|before| chain_head[before]);
        chain_head[index] = head;
        selected[index] = match head {
            None => true,
            Some(head) => lists_function && !names_table(part, head, &last_open),
        };
    }
    selected
}

fn is_period(token: &Code<'_>) -> bool {
    token.kind == Kind::Other && token.text == "."
}

// A dotted name after JOIN, INTO, UPDATE or a clause's FROM names a table. The FROM inside `TRIM(FROM p.f)`,
// `EXTRACT(epoch FROM p.f)`, `SUBSTRING` or `OVERLAY`, whose parenthesis does not open on SELECT, and the one of
// `IS DISTINCT FROM p.f` have a value after them.
fn names_table(part: &[Code<'_>], head: usize, last_open: &[usize]) -> bool {
    let Some(introducer) = head.checked_sub(1).map(|before| &part[before]) else {
        return false;
    };
    if introducer.is_word(&TABLE_INTRODUCERS) {
        return true;
    }
    if !introducer.is_word(&["FROM"]) || (head > 1 && part[head - 2].is_word(&["DISTINCT"])) {
        return false;
    }
    let Some(depth) = introducer.depth.checked_sub(1) else {
        return true;
    };
    last_open
        .get(depth)
        .and_then(|&open| part.get(open + 1))
        .is_some_and(|first| first.is_word(&["SELECT"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptToken};
    use crate::sql_syntax::statement_access::code_of;

    fn selected(sql: &str, grammar: SqlGrammar) -> Vec<String> {
        let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
        let tokens: Vec<ScriptToken> = plan.tokens(0..sql.len()).collect();
        let code = code_of(sql, &tokens);
        field_selections(&code, grammar)
            .into_iter()
            .zip(&code)
            .filter(|(selected, _)| *selected)
            .map(|(_, token)| token.text.to_owned())
            .collect()
    }

    #[test]
    fn a_name_selected_from_a_value_or_a_function_row_is_a_call() {
        for (sql, name) in [
            ("SELECT ('/etc/passwd'::text).pg_read_file", "pg_read_file"),
            // A field of a composite value is a candidate too; the caller's name lists tell it from a function.
            ("SELECT (item).id FROM stock", "id"),
            ("SELECT (1234).pg_terminate_backend", "pg_terminate_backend"),
            ("SELECT (1234) /* pid */ . PG_Terminate_Backend", "PG_Terminate_Backend"),
            ("SELECT (1234).\"pg_cancel_backend\"", "pg_cancel_backend"),
            ("SELECT (1234).U&\"pg\\005fcancel_backend\"", "pg\\005fcancel_backend"),
            ("SELECT pids[1].pg_cancel_backend FROM workers", "pg_cancel_backend"),
            (
                "SELECT ('standby'::name).pg_drop_replication_slot",
                "pg_drop_replication_slot",
            ),
            (
                "SELECT p.pg_cancel_backend FROM unnest(ARRAY[1234]) AS p",
                "pg_cancel_backend",
            ),
            (
                "SELECT \"current_user\".pg_advisory_lock FROM CURRENT_USER",
                "pg_advisory_lock",
            ),
            (
                "SELECT 1 IS DISTINCT FROM p.pg_cancel_backend FROM unnest(ARRAY[1234]) p",
                "pg_cancel_backend",
            ),
            (
                "SELECT trim(FROM p.pg_read_file) FROM format('/etc/passwd') p",
                "pg_read_file",
            ),
            (
                "SELECT (SELECT extract(epoch FROM p.pg_stat_file)) FROM format('/etc/passwd') p",
                "pg_stat_file",
            ),
        ] {
            assert!(
                selected(sql, SqlGrammar::PostgreSql).iter().any(|text| text == name),
                "{sql}"
            );
        }
    }

    #[test]
    fn a_column_or_a_table_name_is_no_call() {
        for (sql, name) in [
            ("SELECT j.schedule FROM jobs j", "schedule"),
            ("SELECT * FROM \"public\".\"schedule\" LIMIT 100", "schedule"),
            ("SELECT count(*) FROM public.schedule", "schedule"),
            (
                "SELECT o.id FROM orders o JOIN shop.schedule s ON (s.order_id = o.id)",
                "schedule",
            ),
            (
                "SELECT id FROM orders WHERE id IN (SELECT order_id FROM shop.schedule)",
                "schedule",
            ),
            ("INSERT INTO shop.orders (id) VALUES (1)", "orders"),
            ("UPDATE shop.orders SET id = now()", "orders"),
        ] {
            assert!(
                !selected(sql, SqlGrammar::PostgreSql).iter().any(|text| text == name),
                "{sql}"
            );
        }
        assert!(selected("SELECT (1234).pg_terminate_backend", SqlGrammar::MySql).is_empty());
    }

    #[test]
    fn a_long_dotted_chain_reads_in_linear_time() {
        let chain = format!("SELECT (1){} FROM t", ".a".repeat(20_000));
        let columns = format!(
            "SELECT {} FROM t, f()",
            (0..5_000).map(|n| format!("t.c{n}")).collect::<Vec<_>>().join(", ")
        );
        let started = std::time::Instant::now();
        assert_eq!(selected(&chain, SqlGrammar::PostgreSql).len(), 20_000);
        assert_eq!(selected(&columns, SqlGrammar::PostgreSql).len(), 5_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
