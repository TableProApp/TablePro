use super::SqlGrammar;
use super::keyword_letters::with_ascii_letters;
use super::script::{ScriptPlan, ScriptToken};
use super::statement_access::{Code, Kind, code_of, may_be_space, split_at_blanks};

// Words that open another statement, which ends an UPDATE still waiting for its SET.
const STATEMENT_WORDS: [&str; 17] = [
    "SELECT", "INSERT", "DELETE", "MERGE", "DROP", "TRUNCATE", "ALTER", "CREATE", "EXEC", "EXECUTE", "DECLARE", "IF",
    "WHILE", "BEGIN", "PRINT", "RETURN", "WAITFOR",
];

/// Whether SQL Server runs part of `sql` while SHOWPLAN only plans the
/// rest: a SET or USE takes effect as the batch compiles. A batch needs
/// no `;` between its statements, so a SET counts wherever it stands
/// outside parentheses, unless it is an UPDATE's own SET clause or a
/// foreign key's `ON DELETE SET` action. The text is read every way the
/// server may read it, as `statement_access` reads it.
pub fn runs_while_planned(sql: &str, grammar: SqlGrammar) -> bool {
    let spaced = sql.contains(may_be_space).then(|| sql.replace(may_be_space, " "));
    let read = with_ascii_letters(sql, grammar);
    [Some(sql), spaced.as_deref(), read.as_deref()]
        .into_iter()
        .flatten()
        .any(|text| {
            let Some(mut plans) = ScriptPlan::server_readings(text, grammar) else {
                return true;
            };
            plans.any(|plan| {
                plan.statements().iter().any(|statement| {
                    let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
                    let code = code_of(text, &tokens);
                    sets_or_uses(&code) || sets_or_uses(&split_at_blanks(&code))
                })
            })
        })
}

fn sets_or_uses(code: &[Code<'_>]) -> bool {
    let word = |at: usize, set: &[&str]| code.get(at).is_some_and(|token| token.is_word(set));
    let mut update_awaits_set = false;
    for (index, token) in code.iter().enumerate() {
        if token.depth != 0 {
            continue;
        }
        let after = |set: &[&str]| index.checked_sub(1).is_some_and(|before| word(before, set));
        if token.kind == Kind::End {
            update_awaits_set = false;
        } else if token.is_word(&["USE"]) {
            return true;
        } else if token.is_word(&["UPDATE"]) && !after(&["ON", "FOR"]) {
            // `UPDATE(column)` asks in a trigger, and UPDATE STATISTICS has no SET clause.
            update_awaits_set =
                !word(index + 1, &["STATISTICS"]) && code.get(index + 1).is_none_or(|next| next.kind != Kind::Open);
        } else if token.is_word(&["SET"]) {
            let action = after(&["DELETE", "UPDATE"]) && index.checked_sub(2).is_some_and(|on| word(on, &["ON"]));
            if !action && !std::mem::take(&mut update_awaits_set) {
                return true;
            }
        } else if token.is_word(&STATEMENT_WORDS) {
            update_awaits_set = false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(sql: &str) -> bool {
        runs_while_planned(sql, SqlGrammar::MsSql)
    }

    #[test]
    fn a_set_or_use_statement_runs_wherever_it_stands_in_the_batch() {
        assert!(runs("SET NOCOUNT ON"));
        assert!(runs("SELECT 1; use tempdb"));
        assert!(runs("SELECT 1\nSET IMPLICIT_TRANSACTIONS ON"));
        assert!(runs("SELECT 1 USE tempdb"));
        assert!(runs("IF 1 = 1 SET IMPLICIT_TRANSACTIONS ON"));
        assert!(runs("UPDATE t SET a = 1 SET IMPLICIT_TRANSACTIONS ON"));
        assert!(runs("UPDATE STATISTICS t SET IMPLICIT_TRANSACTIONS ON"));
        assert!(runs(
            "DECLARE c CURSOR FOR SELECT a FROM t FOR UPDATE OF a SET NOCOUNT ON"
        ));
        assert!(runs("SELECT 1\u{1}SET NOCOUNT ON"));
    }

    #[test]
    fn an_updates_set_clause_and_a_key_action_only_plan() {
        assert!(!runs("UPDATE t SET a = 1 WHERE id = 2"));
        assert!(!runs("UPDATE TOP (5) dbo.t WITH (ROWLOCK) SET a = 1"));
        assert!(!runs("WITH c AS (SELECT a FROM t) UPDATE c SET a = 2"));
        assert!(!runs(
            "MERGE t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET a = s.a WHEN NOT MATCHED THEN INSERT (a) VALUES (s.a);"
        ));
        assert!(!runs(
            "ALTER TABLE t ADD CONSTRAINT f FOREIGN KEY (a) REFERENCES p (id) ON DELETE SET NULL ON UPDATE SET DEFAULT"
        ));
        assert!(!runs("SELECT 'SET' AS word, [use] FROM t -- USE x"));
        assert!(!runs(
            "SELECT * FROM t OPTION (USE HINT ('FORCE_LEGACY_CARDINALITY_ESTIMATION'))"
        ));
        assert!(!runs("IF UPDATE(a) SELECT 1"));
    }
}
