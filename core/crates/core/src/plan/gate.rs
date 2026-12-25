use crate::safe_mode_level::{SafeModeLevel, WriteGate};
use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};
use crate::sql_syntax::{SqlGrammar, StatementAccess, runs_while_planned, statement_access};

use super::{ExplainStep, ExplainVariant};

/// What Safe Mode lets an editor run or EXPLAIN do before it is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunGate {
    pub refused: bool,
    /// The statements to ask about first, each as it would run.
    pub confirm: Vec<String>,
    /// One of them drops or empties a table, or changes every row of one.
    pub destructive: bool,
}

/// Judge a whole script text as sent to the driver, checking each batch and
/// falling back to reading the whole text when a stricter reading applies.
pub fn gate_sql(sql: &str, grammar: SqlGrammar, level: SafeModeLevel) -> RunGate {
    let mut gate = RunGate::default();
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    let mut strictest = StatementAccess::Read;
    for batch in plan.batches() {
        let Some(text) = sql.get(batch.range.clone()) else {
            continue;
        };
        // A Redis command's range is exact, and a blank Rust trims can be part of its last argument.
        let text = if grammar.is_sql() { text.trim() } else { text };
        if text.is_empty() {
            continue;
        }
        let access = statement_access(text, grammar);
        strictest = strictest.max(access);
        match level.gate(access) {
            WriteGate::Run => {}
            WriteGate::Refuse => gate.refused = true,
            WriteGate::Confirm => {
                gate.destructive |= access == StatementAccess::Destructive;
                // `GO 100` runs the batch a hundred times, which the question has to show.
                gate.confirm.push(match batch.repeat.get() {
                    1 => text.to_owned(),
                    times => format!("{text}\nGO {times}"),
                });
            }
        }
    }
    if sent_in_batches(sql, grammar, &plan) {
        return gate;
    }
    // The driver splits the text it gets with the session's own settings, so a reading of the whole that is stricter
    // than every batch decides, and the question shows the text as it is sent.
    let whole = statement_access(sql, grammar);
    if whole > strictest {
        match level.gate(whole) {
            WriteGate::Run => {}
            WriteGate::Refuse => gate.refused = true,
            WriteGate::Confirm => {
                gate.destructive |= whole == StatementAccess::Destructive;
                gate.confirm = vec![sql.trim().to_owned()];
            }
        }
    }
    gate
}

/// Judge an EXPLAIN request by what it actually runs. A prefix variant is judged
/// as the text it sends, a driver variant that runs the statement as the
/// statement, and one that only plans it reads unless the server runs part of
/// it while planning. An unknown variant is judged as the statement.
pub fn gate_explain(
    statement: &str,
    variant: Option<&ExplainVariant>,
    grammar: SqlGrammar,
    level: SafeModeLevel,
) -> RunGate {
    match variant.map(|variant| (variant.step, variant.sql_prefix)) {
        Some((ExplainStep::SqlPrefix, prefix)) => gate_sql(&format!("{prefix} {statement}"), grammar, level),
        Some((ExplainStep::Driver { runs_statement: false }, _)) if !runs_while_planned(statement, grammar) => {
            let mut gate = RunGate::default();
            match level.gate(StatementAccess::Read) {
                WriteGate::Run => {}
                WriteGate::Refuse => gate.refused = true,
                WriteGate::Confirm => gate.confirm.push(statement.trim().to_owned()),
            }
            gate
        }
        _ => gate_sql(statement, grammar, level),
    }
}

// The MySQL driver sends a script with a DELIMITER line and nothing left open as these batches, one at a time, so
// no server reads the text whole, DELIMITER lines and all.
fn sent_in_batches(sql: &str, grammar: SqlGrammar, plan: &ScriptPlan) -> bool {
    grammar == SqlGrammar::MySql
        && plan.diagnostics().is_empty()
        && plan
            .tokens(0..sql.len())
            .any(|token| token.kind == ScriptTokenKind::Directive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::ExplainPlanFormat;

    #[test]
    fn explain_read_confirm_and_refuse() {
        let format = ExplainPlanFormat::POSTGRES_JSON;
        let explain = ExplainVariant::prefix("explain", "EXPLAIN", "EXPLAIN (FORMAT JSON)", format);
        let analyze = ExplainVariant::prefix("analyze", "EXPLAIN ANALYZE", "EXPLAIN (ANALYZE, FORMAT JSON)", format);
        let estimated = ExplainVariant::driver("estimated", "Estimated", format, false);
        let actual = ExplainVariant::driver("actual", "Actual", format, true);
        let delete = "DELETE FROM t WHERE id = 1";

        let read_gate = gate_explain(delete, Some(&explain), SqlGrammar::PostgreSql, SafeModeLevel::Alert);
        assert_eq!(read_gate, RunGate::default());

        let read_only_explain = gate_explain(delete, Some(&explain), SqlGrammar::PostgreSql, SafeModeLevel::ReadOnly);
        assert_eq!(read_only_explain, RunGate::default());

        let confirm_gate = gate_explain(delete, Some(&analyze), SqlGrammar::PostgreSql, SafeModeLevel::Alert);
        assert!(!confirm_gate.refused);
        assert_eq!(confirm_gate.confirm.len(), 1);

        let refuse_gate = gate_explain(delete, Some(&analyze), SqlGrammar::PostgreSql, SafeModeLevel::ReadOnly);
        assert!(refuse_gate.refused);
        assert!(refuse_gate.confirm.is_empty());

        let driver_read = gate_explain(delete, Some(&estimated), SqlGrammar::MsSql, SafeModeLevel::Alert);
        assert_eq!(driver_read, RunGate::default());

        let driver_exec = gate_explain(delete, Some(&actual), SqlGrammar::MsSql, SafeModeLevel::Alert);
        assert!(!driver_exec.confirm.is_empty());

        let driver_planned_exec = gate_explain(
            "SET IMPLICIT_TRANSACTIONS ON",
            Some(&estimated),
            SqlGrammar::MsSql,
            SafeModeLevel::Alert,
        );
        assert!(!driver_planned_exec.confirm.is_empty());

        let unknown = gate_explain(delete, None, SqlGrammar::PostgreSql, SafeModeLevel::Alert);
        assert!(!unknown.confirm.is_empty());
    }
}
