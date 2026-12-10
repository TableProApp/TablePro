use std::ops::Range;

use crate::safe_mode_level::{SafeModeLevel, WriteGate};
use crate::sql_syntax::script::text_offsets::CharCounter;
use crate::sql_syntax::script::{
    BatchErrorPolicy, LexicalSettings, LexicalTracker, ScriptDiagnostic, ScriptPlan, ScriptTokenKind, mysql_statements,
};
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
///
/// The split is the one a single run would make: on MySQL the driver's
/// (`mysql_statements`), so a text only the server can split goes whole,
/// and elsewhere the rest of the text is read again once a statement sets
/// how the session reads a string (`standard_conforming_strings`).
pub fn plan_script(text: &str, grammar: SqlGrammar, base_char: usize) -> PlannedScript {
    let mut settings = LexicalSettings::default_for(grammar);
    let mut plan = ScriptPlan::build(text, grammar, settings);
    let policy = plan.batch_error_policy();
    let mut batches = Batches {
        text,
        grammar,
        base_char,
        chars: CharCounter::new(text),
        planned: Vec::new(),
    };
    if grammar == SqlGrammar::MySql {
        match mysql_statements(text, &plan) {
            Some(statements) => {
                for range in statements {
                    batches.push(range, 1);
                }
            }
            // As written, when anything but blanks, comments and terminators is there to send.
            None if plan
                .tokens(0..text.len())
                .any(|token| !token.kind.is_trivia() && token.kind != ScriptTokenKind::Semicolon) =>
            {
                batches.push(0..text.len(), 1);
            }
            None => {}
        }
        return PlannedScript {
            batches: batches.planned,
            policy,
            diagnostics: plan.diagnostics().to_vec(),
        };
    }
    let mut tracker = LexicalTracker::default();
    let mut diagnostics = Vec::new();
    let mut from = 0;
    'plans: loop {
        for batch in plan.batches() {
            let range = from + batch.range.start..from + batch.range.end;
            let Some(sent) = batches.push(range, batch.repeat.get()) else {
                continue;
            };
            if let Some(next) = tracker.after(&sent, grammar, settings) {
                // Past this statement the session reads a string another way.
                diagnostics.extend(shifted(plan.diagnostics(), from, Some(batch.range.end)));
                settings = next;
                from += batch.range.end;
                plan = ScriptPlan::build(text.get(from..).unwrap_or_default(), grammar, settings);
                continue 'plans;
            }
        }
        diagnostics.extend(shifted(plan.diagnostics(), from, None));
        break;
    }
    PlannedScript {
        batches: batches.planned,
        policy,
        diagnostics,
    }
}

struct Batches<'a> {
    text: &'a str,
    grammar: SqlGrammar,
    base_char: usize,
    chars: CharCounter<'a>,
    planned: Vec<PlannedBatch>,
}

impl Batches<'_> {
    // Ranges come in text order, so each start is counted in one pass. The text sent, when there is any.
    fn push(&mut self, range: Range<usize>, repeat: u32) -> Option<String> {
        let whole = self.text.get(range.clone())?;
        // A Redis command's range is exact, and a blank Rust trims but
        // Redis does not, such as U+00A0, is part of an argument.
        let sql = self.grammar.is_sql();
        let sent = if sql { whole.trim() } else { whole };
        if sent.is_empty() {
            return None;
        }
        // The server counts an error's position in the text sent, so
        // the base is where that text starts, past any blank trimmed.
        let start = range.start + (whole.len() - whole.trim_start().len()) * usize::from(sql);
        self.planned.push(PlannedBatch {
            batch: RunBatch {
                text: sent.to_owned(),
                repeat,
                error_base: self.base_char + self.chars.char_at(start),
                refused: false,
            },
            range: start..start + sent.len(),
        });
        Some(sent.to_owned())
    }
}

// A plan of the text past `from`, read again at `cut`, keeps only what it found before the cut.
fn shifted(diagnostics: &[ScriptDiagnostic], from: usize, cut: Option<usize>) -> Vec<ScriptDiagnostic> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| match *diagnostic {
            ScriptDiagnostic::Unterminated { construct, start } => {
                cut.is_none_or(|cut| start < cut)
                    .then_some(ScriptDiagnostic::Unterminated {
                        construct,
                        start: from + start,
                    })
            }
        })
        .collect()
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
        assert!(plan_script(" \n;\n ", SqlGrammar::MySql, 0).batches.is_empty());
    }

    #[test]
    fn mysql_splits_plain_statements_as_its_client_does() {
        let planned = plan_script(
            "SELECT 1;\n-- next\nUPDATE t SET a = 1;\nSELECT ROW_COUNT()",
            SqlGrammar::MySql,
            0,
        );

        assert_eq!(
            texts(&planned),
            ["SELECT 1", "UPDATE t SET a = 1", "SELECT ROW_COUNT()"]
        );
        assert_eq!(planned.policy, BatchErrorPolicy::StopScript);
    }

    // Cut at each `;`, the body would fail and Go on would run its DELETE on its own.
    #[test]
    fn a_mysql_body_only_the_server_can_end_goes_whole() {
        for text in [
            "CREATE PROCEDURE p() BEGIN SELECT 1; DELETE FROM t; END;\nCALL p()",
            "SELECT 'a\\'; DELETE FROM t; SELECT \\''; SELECT 1",
            "SELECT 1; SELECT 'open",
        ] {
            let planned = plan_script(text, SqlGrammar::MySql, 0);

            assert_eq!(texts(&planned), [text], "{text}");
        }
    }

    #[test]
    fn a_mysql_delimiter_line_splits_a_body_off_whole() {
        let text = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END//\nDELIMITER ;\nCALL p();";
        let planned = plan_script(text, SqlGrammar::MySql, 7);

        assert_eq!(
            texts(&planned),
            ["CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END", "CALL p()"]
        );
        for planned in &planned.batches {
            assert_eq!(&text[planned.range.clone()], planned.batch.text);
            assert_eq!(
                planned.batch.error_base,
                7 + text[..planned.range.start].chars().count()
            );
        }
    }

    #[test]
    fn a_statement_that_turns_backslash_escapes_on_reads_the_rest_again() {
        let text = "SET standard_conforming_strings = off;\nSELECT 'a\\';b';\nSELECT 2";
        let planned = plan_script(text, SqlGrammar::PostgreSql, 0);

        assert_eq!(
            texts(&planned),
            ["SET standard_conforming_strings = off", "SELECT 'a\\';b'", "SELECT 2"]
        );
        assert!(planned.diagnostics.is_empty());
        for planned in &planned.batches {
            assert_eq!(&text[planned.range.clone()], planned.batch.text);
        }
    }

    #[test]
    fn an_open_string_past_a_reading_change_is_placed_in_the_whole_text() {
        let text = "SET standard_conforming_strings = off;\nSELECT 'open";
        let planned = plan_script(text, SqlGrammar::PostgreSql, 0);

        assert!(matches!(
            planned.diagnostics.as_slice(),
            [ScriptDiagnostic::Unterminated { start, .. }] if *start == text.find('\'').unwrap_or_default()
        ));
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
