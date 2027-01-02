use std::ops::Range;

use crate::safe_mode_level::{SafeModeLevel, WriteGate};
use crate::sql_syntax::script::text_offsets::CharCounter;
use crate::sql_syntax::script::{
    BatchErrorPolicy, LexicalSettings, ScriptDiagnostic, ScriptPlan, ScriptTokenKind, mysql_statements,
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
/// The split never cuts what one run of the text would send whole: on
/// MySQL and StarRocks the driver's own (`mysql_statements`), on
/// PostgreSQL the whole text where a string holds a backslash, which only
/// the session's `standard_conforming_strings` reads, and everywhere the
/// statement an open string or comment is in goes with the rest of the
/// text, so the server refuses it as written.
pub fn plan_script(text: &str, grammar: SqlGrammar, base_char: usize) -> PlannedScript {
    let plan = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    let mut batches = Batches {
        text,
        grammar,
        base_char,
        chars: CharCounter::new(text),
        planned: Vec::new(),
    };
    let statements = match grammar.lexes_like() {
        SqlGrammar::MySql => {
            mysql_statements(text, &plan).map(|ranges| ranges.into_iter().map(|range| (range, 1)).collect())
        }
        SqlGrammar::PostgreSql
            if LexicalSettings::decide_backslashes(grammar) && backslash_in_a_string(text, &plan) =>
        {
            None
        }
        _ if grammar.is_sql() => Some(closed_batches(text, &plan)),
        // A Redis or MongoDB command ends at its line, open quote or not.
        _ => Some(
            plan.batches()
                .iter()
                .map(|batch| (batch.range.clone(), batch.repeat.get()))
                .collect(),
        ),
    };
    match statements {
        Some(statements) => {
            for (range, repeat) in statements {
                batches.push(range, repeat);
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
    PlannedScript {
        batches: batches.planned,
        policy: plan.batch_error_policy(),
        diagnostics: plan.diagnostics().to_vec(),
    }
}

// The plan's batches up to an open string or comment; from the batch it is in, the rest of the text is one batch, as
// the DuckDB driver sends it, so the server refuses the statement rather than run it cut short of what follows.
fn closed_batches(text: &str, plan: &ScriptPlan) -> Vec<(Range<usize>, u32)> {
    let open_at = plan
        .diagnostics()
        .iter()
        .map(|ScriptDiagnostic::Unterminated { start, .. }| *start)
        .min();
    let mut closed = Vec::with_capacity(plan.batches().len());
    for batch in plan.batches() {
        if let Some(open_at) = open_at {
            let ended = batch.range.end <= open_at
                && plan
                    .tokens(batch.range.end..open_at)
                    .any(|token| matches!(token.kind, ScriptTokenKind::Semicolon | ScriptTokenKind::Directive));
            if !ended {
                closed.push((batch.range.start..text.len(), batch.repeat.get()));
                return closed;
            }
        }
        closed.push((batch.range.clone(), batch.repeat.get()));
    }
    if let Some(open_at) = open_at {
        closed.push((open_at..text.len(), 1));
    }
    closed
}

// A plain string reads a backslash as itself only while standard_conforming_strings is on, which a statement, a
// role or an earlier run can turn off, so the driver splits that text by the session's own setting.
fn backslash_in_a_string(text: &str, plan: &ScriptPlan) -> bool {
    plan.tokens(0..text.len()).any(|token| {
        token.kind == ScriptTokenKind::StringLiteral
            && text
                .get(token.range)
                .is_some_and(|literal| literal.starts_with('\'') && literal.contains('\\'))
    })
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
    fn a_redis_command_with_an_open_quote_keeps_the_command_before_it_apart() {
        let planned = plan_script("GET key\nGET \"open", SqlGrammar::Redis, 0);

        assert_eq!(texts(&planned), ["GET key", "GET \"open"]);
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

    #[test]
    fn starrocks_splits_with_the_driver_not_the_closed_batcher() {
        // Plain terminators split, as on MySQL.
        assert_eq!(
            texts(&plan_script(
                "SELECT 1;\nUPDATE t SET a = 1;\nSELECT 2",
                SqlGrammar::StarRocks,
                0
            )),
            ["SELECT 1", "UPDATE t SET a = 1", "SELECT 2"]
        );
        // An open string sends the whole text, as the driver does; the closed batcher would cut it at the `;`.
        assert_eq!(
            texts(&plan_script("SELECT 1; SELECT 'open", SqlGrammar::StarRocks, 0)),
            ["SELECT 1; SELECT 'open"]
        );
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

    // Only the session knows whether `\'` ends the string, so the driver splits it as one run.
    #[test]
    fn a_postgresql_string_holding_a_backslash_goes_whole() {
        for text in [
            "SET standard_conforming_strings = off;\nSELECT 'a\\';b';\nSELECT 2",
            "SELECT 'C:\\temp';\nSELECT 2",
        ] {
            assert_eq!(texts(&plan_script(text, SqlGrammar::PostgreSql, 0)), [text], "{text}");
        }
        assert_eq!(
            texts(&plan_script(
                "SELECT E'a\\'';\nSELECT $$b\\$$",
                SqlGrammar::PostgreSql,
                0
            )),
            ["SELECT E'a\\''", "SELECT $$b\\$$"]
        );
    }

    // Sent cut short of the comment, the INSERT would run where one run of the text is refused.
    #[test]
    fn an_open_comment_goes_with_the_statement_it_ends() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::DuckDb, SqlGrammar::Sqlite] {
            let planned = plan_script("SELECT 1; INSERT INTO t VALUES (1) /* open", grammar, 0);
            let after = plan_script("SELECT 1; /* open", grammar, 0);

            assert_eq!(
                texts(&planned),
                ["SELECT 1", "INSERT INTO t VALUES (1) /* open"],
                "{grammar:?}"
            );
            assert_eq!(texts(&after), ["SELECT 1", "/* open"], "{grammar:?}");
        }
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
