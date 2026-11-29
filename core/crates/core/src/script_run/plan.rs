use std::ops::Range;

use crate::safe_mode_level::{SafeModeLevel, WriteGate};
use crate::sql_syntax::script::text_offsets::CharCounter;
use crate::sql_syntax::script::{BatchErrorPolicy, LexicalSettings, ScriptDiagnostic, ScriptPlan};
use crate::sql_syntax::{SqlGrammar, StatementAccess, statement_access};

use super::budget::RunBatch;

/// A batch of a planned script and where its text sits in the text planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedBatch {
    pub batch: RunBatch,
    /// The bytes of `batch.text` in the text planned.
    pub range: Range<usize>,
}

/// What one press of Run All sends, before Safe Mode reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedScript {
    pub batches: Vec<PlannedBatch>,
    /// The engine's own: SQL Server goes on past a failed `GO` batch as
    /// sqlcmd does, every other engine stops.
    pub policy: BatchErrorPolicy,
    /// Byte offsets count in the text planned. The text is still sent, so
    /// the server has the last word.
    pub diagnostics: Vec<ScriptDiagnostic>,
}

/// The batches of `text`, each statement on its own as psql, mysql and
/// sqlite3 send it, so no implicit transaction can roll back statements
/// that already reported success. On SQL Server the unit is the `GO`
/// batch, sent whole as sqlcmd sends it. `base_char` is where `text`
/// starts in the editor's buffer, in characters.
pub fn plan_script(text: &str, grammar: SqlGrammar, base_char: usize) -> PlannedScript {
    let plan = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    let mut chars = CharCounter::new(text);
    let batches = plan
        .batches()
        .iter()
        .filter_map(|batch| {
            let range = batch.range.clone();
            let whole = text.get(range.clone())?;
            // A Redis command's range is exact, and a blank Rust trims but
            // Redis does not, such as U+00A0, is part of an argument.
            let sent = if grammar.is_sql() { whole.trim() } else { whole };
            if sent.is_empty() {
                return None;
            }
            // The server counts an error's position in the text sent, so
            // the base is where that text starts, past any blank trimmed.
            let start = range.start + (whole.len() - whole.trim_start().len()) * usize::from(grammar.is_sql());
            Some(PlannedBatch {
                batch: RunBatch {
                    text: sent.to_owned(),
                    repeat: batch.repeat.get(),
                    error_base: base_char + chars.char_at(start),
                    refused: false,
                },
                range: start..start + sent.len(),
            })
        })
        .collect();
    PlannedScript {
        batches,
        policy: plan.batch_error_policy(),
        diagnostics: plan.diagnostics().to_vec(),
    }
}

/// What Safe Mode asks before a script is sent: each batch read on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchGate {
    /// The batches to ask about first, each as it would run.
    pub confirm: Vec<String>,
    /// One of them drops or empties a table, or changes every row of one.
    pub destructive: bool,
}

/// Marks the batches Safe Mode keeps back as refused, so the run reports
/// each as a failure without sending it, and lists the ones to ask about.
pub fn gate_batches<'a>(
    batches: impl IntoIterator<Item = &'a mut RunBatch>,
    grammar: SqlGrammar,
    level: SafeModeLevel,
) -> BatchGate {
    let mut gate = BatchGate::default();
    for batch in batches {
        let access = statement_access(&batch.text, grammar);
        match level.gate(access) {
            WriteGate::Run => {}
            WriteGate::Refuse => batch.refused = true,
            WriteGate::Confirm => {
                gate.destructive |= access == StatementAccess::Destructive;
                // `GO 100` runs the batch a hundred times, which the
                // question has to show.
                gate.confirm.push(match batch.repeat {
                    0 | 1 => batch.text.clone(),
                    times => format!("{}\nGO {times}", batch.text),
                });
            }
        }
    }
    gate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(planned: &PlannedScript) -> Vec<&str> {
        planned
            .batches
            .iter()
            .map(|planned| planned.batch.text.as_str())
            .collect()
    }

    #[test]
    fn each_statement_is_its_own_batch_and_stops_on_a_failure() {
        let planned = plan_script("SELECT 1;\nSELECT 2;\n\n  SELECT 3", SqlGrammar::PostgreSql, 0);

        assert_eq!(texts(&planned), ["SELECT 1", "SELECT 2", "SELECT 3"]);
        assert_eq!(planned.policy, BatchErrorPolicy::StopScript);
        assert!(planned.diagnostics.is_empty());
    }

    #[test]
    fn a_batch_range_and_error_base_point_at_the_text_sent() {
        let text = "SELECT 1;\n  SELECT 'é';\n\tSELECT x";
        let planned = plan_script(text, SqlGrammar::PostgreSql, 100);

        for planned in &planned.batches {
            assert_eq!(&text[planned.range.clone()], planned.batch.text);
            assert_eq!(
                planned.batch.error_base,
                100 + text[..planned.range.start].chars().count(),
                "{}",
                planned.batch.text
            );
        }
    }

    #[test]
    fn sql_server_sends_go_batches_whole_with_their_repeat_and_goes_on_past_a_failure() {
        let planned = plan_script(
            "INSERT INTO t VALUES (1)\nGO 3\nSELECT 1; SELECT 2\nGO\n",
            SqlGrammar::MsSql,
            0,
        );

        assert_eq!(texts(&planned), ["INSERT INTO t VALUES (1)", "SELECT 1; SELECT 2"]);
        let repeats: Vec<u32> = planned.batches.iter().map(|planned| planned.batch.repeat).collect();
        assert_eq!(repeats, [3, 1]);
        assert_eq!(planned.policy, BatchErrorPolicy::ContinueNextBatch);
    }

    #[test]
    fn an_unterminated_string_is_reported_and_its_text_still_planned() {
        let planned = plan_script("SELECT 1;\nSELECT 'open", SqlGrammar::PostgreSql, 0);

        assert_eq!(texts(&planned), ["SELECT 1", "SELECT 'open"]);
        assert!(matches!(
            planned.diagnostics.as_slice(),
            [ScriptDiagnostic::Unterminated { start: 17, .. }]
        ));
    }

    #[test]
    fn blank_text_plans_nothing() {
        assert!(plan_script(" \n;\n ", SqlGrammar::Sqlite, 0).batches.is_empty());
    }

    #[test]
    fn read_only_refuses_the_writes_and_asks_nothing() {
        let mut planned = plan_script("SELECT 1; DELETE FROM t; SELECT 2", SqlGrammar::Sqlite, 0);

        let gate = gate_batches(
            planned.batches.iter_mut().map(|planned| &mut planned.batch),
            SqlGrammar::Sqlite,
            SafeModeLevel::ReadOnly,
        );

        let refused: Vec<bool> = planned.batches.iter().map(|planned| planned.batch.refused).collect();
        assert_eq!(refused, [false, true, false]);
        assert_eq!(gate, BatchGate::default());
    }

    #[test]
    fn alert_asks_about_each_write_and_shows_a_repeat() {
        let mut planned = plan_script(
            "SELECT 1\nGO\nUPDATE t SET a = 1 WHERE id = 1\nGO 5\nDROP TABLE t\nGO",
            SqlGrammar::MsSql,
            0,
        );

        let gate = gate_batches(
            planned.batches.iter_mut().map(|planned| &mut planned.batch),
            SqlGrammar::MsSql,
            SafeModeLevel::Alert,
        );

        assert_eq!(gate.confirm, ["UPDATE t SET a = 1 WHERE id = 1\nGO 5", "DROP TABLE t"]);
        assert!(gate.destructive);
        assert!(planned.batches.iter().all(|planned| !planned.batch.refused));
    }
}
