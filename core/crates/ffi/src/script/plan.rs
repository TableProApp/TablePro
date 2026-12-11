use tablepro_core::SafeModeLevel;
use tablepro_core::script_run::{gate_batches, plan_script};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{OpenConstruct, ScriptDiagnostic};

use super::events::{BatchErrorPolicyTag, ScriptBatch};
use crate::syntax::Utf16Offsets;

/// A batch Run All sends, with where its text sits in the text planned.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlannedScriptBatch {
    pub batch: ScriptBatch,
    /// UTF-16 units, which is how the host's own text counts.
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OpenConstructTag {
    StringLiteral,
    QuotedIdentifier,
    BlockComment,
    DollarQuoted,
}

/// Something the planner noticed before sending. The text is still sent,
/// so the server has the last word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ScriptWarning {
    pub construct: OpenConstructTag,
    /// Where the construct opens, in UTF-16 units.
    pub start: u32,
}

/// A script as Run All sends it on this session: its batches, Safe Mode's
/// reading of each, and the engine's own error policy.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScriptPlanInfo {
    /// The ones Read-Only keeps back are marked refused.
    pub batches: Vec<PlannedScriptBatch>,
    pub policy: BatchErrorPolicyTag,
    /// The batches to ask about first, each as it would run.
    pub confirm: Vec<String>,
    /// One of them drops or empties a table, or changes every row of one.
    pub destructive: bool,
    pub warnings: Vec<ScriptWarning>,
}

pub(crate) fn plan(sql: &str, grammar: SqlGrammar, level: SafeModeLevel) -> ScriptPlanInfo {
    let mut planned = plan_script(sql, grammar, 0);
    let gate = gate_batches(
        planned.batches.iter_mut().map(|planned| &mut planned.batch),
        grammar,
        level,
    );
    // Batches and diagnostics each run forward through the text, so each maps in one pass.
    let mut units = Utf16Offsets::new(sql);
    let batches = planned
        .batches
        .into_iter()
        .map(|planned| PlannedScriptBatch {
            start: unit(units.at(planned.range.start)),
            end: unit(units.at(planned.range.end)),
            batch: ScriptBatch {
                text: planned.batch.text,
                repeat: planned.batch.repeat,
                error_base: planned.batch.error_base as u64,
                refused: planned.batch.refused,
            },
        })
        .collect();
    let mut units = Utf16Offsets::new(sql);
    let warnings = planned
        .diagnostics
        .iter()
        .map(|diagnostic| match diagnostic {
            ScriptDiagnostic::Unterminated { construct, start } => ScriptWarning {
                construct: match construct {
                    OpenConstruct::StringLiteral => OpenConstructTag::StringLiteral,
                    OpenConstruct::QuotedIdentifier => OpenConstructTag::QuotedIdentifier,
                    OpenConstruct::BlockComment => OpenConstructTag::BlockComment,
                    OpenConstruct::DollarQuoted => OpenConstructTag::DollarQuoted,
                },
                start: unit(units.at(*start)),
            },
        })
        .collect();
    ScriptPlanInfo {
        batches,
        policy: planned.policy.into(),
        confirm: gate.confirm,
        destructive: gate.destructive,
        warnings,
    }
}

// A text past u32::MAX units cannot reach here through a UniFFI string the host built.
fn unit(units: usize) -> u32 {
    u32::try_from(units).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_count_where_they_start_in_utf16_units() {
        let sql = "SELECT '😀';\nSELECT x";

        let info = plan(sql, SqlGrammar::PostgreSql, SafeModeLevel::Silent);

        let units: Vec<u16> = sql.encode_utf16().collect();
        for planned in &info.batches {
            let text = String::from_utf16(&units[planned.start as usize..planned.end as usize]).unwrap_or_default();
            assert_eq!(text, planned.batch.text);
        }
        assert_eq!(info.batches[1].start, 13);
        // The base counts characters, which the emoji is one of.
        assert_eq!(info.batches[1].batch.error_base, 12);
        assert_eq!(info.policy, BatchErrorPolicyTag::StopScript);
    }

    #[test]
    fn read_only_marks_the_write_and_alert_asks_about_it() {
        let sql = "SELECT 1; DELETE FROM t; SELECT 2";

        let read_only = plan(sql, SqlGrammar::Sqlite, SafeModeLevel::ReadOnly);
        let alert = plan(sql, SqlGrammar::Sqlite, SafeModeLevel::Alert);

        let refused: Vec<bool> = read_only.batches.iter().map(|planned| planned.batch.refused).collect();
        assert_eq!(refused, [false, true, false]);
        assert!(read_only.confirm.is_empty());
        assert_eq!(alert.confirm, ["DELETE FROM t"]);
        assert!(alert.destructive);
    }

    #[test]
    fn sql_server_goes_on_past_a_failed_batch() {
        let info = plan("SELECT 1\nGO 2\nSELECT 2\nGO", SqlGrammar::MsSql, SafeModeLevel::Silent);

        assert_eq!(info.policy, BatchErrorPolicyTag::ContinueNextBatch);
        assert_eq!(info.batches[0].batch.repeat, 2);
    }

    #[test]
    fn an_open_string_is_a_warning_at_its_quote() {
        let info = plan(
            "SELECT 'é';\nSELECT 'open",
            SqlGrammar::PostgreSql,
            SafeModeLevel::Silent,
        );

        assert_eq!(
            info.warnings,
            [ScriptWarning {
                construct: OpenConstructTag::StringLiteral,
                start: 19,
            }]
        );
    }
}
