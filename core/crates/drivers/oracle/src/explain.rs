use std::collections::BTreeMap;
use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    DriverError, ResultBatch, ResultEvent, RunEnd, StopRequest, TransactionState, Truncation, UnsupportedFeature, Value,
};

use crate::catalog::{Cells, column_type};
use crate::editor_run::{RunOutcome, stopped};
use crate::errors::ends_connection;
use crate::server_output::holds_transaction;
use crate::session::{Events, Session};
use crate::session_state::current_schema;
use crate::statement_role::{StatementRole, bare, may_keep_transaction, runs_by_a_plan};

pub(crate) const VARIANTS: &[ExplainVariant] = &[
    ExplainVariant::driver(
        PlanKind::Estimated.id(),
        "Estimated Plan",
        ExplainPlanFormat::ORACLE_PLAN_ROWS,
        false,
    ),
    ExplainVariant::driver(
        PlanKind::Actual.id(),
        "Actual Plan",
        ExplainPlanFormat::ORACLE_PLAN_ROWS,
        true,
    ),
];

// The temporary table behind the PLAN_TABLE synonym: a table of that name in the login's own schema is not it.
const PLAN_TABLE: &str = "sys.plan_table$";
const STATEMENT_ID: &str = "tablepro";

const PLAN_COLUMNS: &[&str] = &[
    "ID",
    "PARENT_ID",
    "DEPTH",
    "OPERATION",
    "OPTIONS",
    "OBJECT_OWNER",
    "OBJECT_NAME",
    "OBJECT_ALIAS",
    "OBJECT_TYPE",
    "COST",
    "CARDINALITY",
    "BYTES",
    "CPU_COST",
    "IO_COST",
    "TIME",
    "PARTITION_START",
    "PARTITION_STOP",
    "ACCESS_PREDICATES",
    "FILTER_PREDICATES",
    "QBLOCK_NAME",
];

const ACTUAL_COLUMNS: &[&str] = &[
    "LAST_STARTS",
    "LAST_OUTPUT_ROWS",
    "LAST_ELAPSED_TIME",
    "LAST_CR_BUFFER_GETS",
    "LAST_DISK_READS",
    "LAST_MEMORY_USED",
    "LAST_TEMPSEG_SIZE",
];

// It fails before the statement runs when the login cannot see one of the views.
const LEVEL_SQL: &str = "SELECT p.value FROM sys.v_$parameter p WHERE p.name = 'statistics_level' \
    AND EXISTS (SELECT 1 FROM sys.v_$session s WHERE s.sid = SYS_CONTEXT('USERENV', 'SID')) \
    AND NOT EXISTS (SELECT 1 FROM sys.v_$sql_plan_statistics_all WHERE 1 = 0)";

const GATHERING: &str = "ALL";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanKind {
    Estimated,
    Actual,
}

impl PlanKind {
    const fn id(self) -> &'static str {
        match self {
            Self::Estimated => "estimated",
            Self::Actual => "actual",
        }
    }

    pub(crate) fn of(variant: &ExplainVariant) -> Option<Self> {
        [Self::Estimated, Self::Actual]
            .into_iter()
            .find(|kind| kind.id() == variant.id)
    }
}

pub(crate) struct PlanRun<'a> {
    pub(crate) session: &'a Session<'a>,
    pub(crate) events: &'a Events,
    pub(crate) request: &'a StopRequest,
    pub(crate) open: bool,
}

impl PlanRun<'_> {
    pub(crate) fn explain(&self, kind: PlanKind, sql: &str) -> Result<RunOutcome, DriverError> {
        let sql = bare(sql);
        let plan = match kind {
            PlanKind::Estimated => self.estimated(sql),
            // The server would run it all the same, and a COMMIT ends the person's transaction.
            PlanKind::Actual if !runs_by_a_plan(sql) => Ok(Vec::new()),
            PlanKind::Actual => self.actual(sql),
        };
        self.session.gate().hold();
        self.session.settle()?;
        let open = self.open && self.leaves_open(kind, sql, plan.is_ok())?;
        let end = match plan {
            Ok(rows) if rows.is_empty() => RunEnd::Failed(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan,
            }),
            Ok(rows) => match self.send(document(&rows, kind)) {
                true => RunEnd::Completed,
                false => RunEnd::Cancelled,
            },
            Err(DriverError::Cancelled) => stopped(self.request),
            Err(error) if ends_connection(&error) => return Err(error),
            Err(error) => RunEnd::Failed(error),
        };
        if !open {
            // An actual plan ran its statement, which is saved like any other.
            match end {
                RunEnd::Completed => self.session.commit()?,
                _ => self.session.roll_back()?,
            }
        }
        Ok(RunOutcome {
            end,
            // Only an actual plan ran the statement.
            schema: match kind {
                PlanKind::Actual => current_schema(self.session)?,
                PlanKind::Estimated => None,
            },
            transaction: match open {
                true => TransactionState::InTransaction,
                false => TransactionState::Idle,
            },
        })
    }

    // A table filled as it is made commits, before it and after it. Nothing else with a plan ends a transaction.
    fn leaves_open(&self, kind: PlanKind, sql: &str, made: bool) -> Result<bool, DriverError> {
        if kind == PlanKind::Estimated || !runs_by_a_plan(sql) || StatementRole::of(sql) != StatementRole::Definition {
            return Ok(true);
        }
        Ok(holds_transaction(self.session)?.unwrap_or(!made || may_keep_transaction(sql)))
    }

    fn estimated(&self, sql: &str) -> Result<Vec<Vec<Value>>, DriverError> {
        let forget = format!("DELETE FROM {PLAN_TABLE} WHERE statement_id = '{STATEMENT_ID}'");
        self.session.run(&forget)?;
        self.session.run(&format!(
            "EXPLAIN PLAN SET STATEMENT_ID = '{STATEMENT_ID}' INTO {PLAN_TABLE} FOR {sql}"
        ))?;
        let rows = self.session.rows(
            &format!(
                "SELECT {} FROM {PLAN_TABLE} WHERE statement_id = '{STATEMENT_ID}' ORDER BY id",
                PLAN_COLUMNS.join(", ")
            ),
            &[],
        )?;
        self.session.run(&forget)?;
        Ok(rows)
    }

    // The level, rather than a hint, which would change the statement and push out one it has.
    fn actual(&self, sql: &str) -> Result<Vec<Vec<Value>>, DriverError> {
        let level = self
            .session
            .rows(LEVEL_SQL, &[])?
            .first()
            .and_then(|row| Cells::new(row, "V$PARAMETER").text(0))
            .and_then(|level| known_level(&level));
        if level != Some(GATHERING) {
            self.set_level(GATHERING)?;
        }
        let rows = self.measured(sql);
        if let Some(level) = level.filter(|level| *level != GATHERING) {
            self.session.gate().hold();
            self.session.settle()?;
            self.set_level(level)?;
        }
        rows
    }

    fn measured(&self, sql: &str) -> Result<Vec<Vec<Value>>, DriverError> {
        match StatementRole::of(sql) {
            // Every row is read, for the plan counts only what was fetched.
            StatementRole::Query => {
                let mut read = self.session.open_query(sql, &[], u64::MAX)?;
                self.session.drain(&mut read)?;
            }
            _ => {
                self.session.run(sql)?;
            }
        }
        let columns: Vec<String> = PLAN_COLUMNS
            .iter()
            .chain(ACTUAL_COLUMNS)
            .map(|column| format!("p.{column}"))
            .collect();
        // The session's last statement, as DBMS_XPLAN.DISPLAY_CURSOR finds it.
        self.session.rows(
            &format!(
                "SELECT {} FROM sys.v_$sql_plan_statistics_all p, sys.v_$session s \
                 WHERE s.sid = SYS_CONTEXT('USERENV', 'SID') AND p.sql_id = s.prev_sql_id \
                 AND p.child_number = s.prev_child_number ORDER BY p.id",
                columns.join(", ")
            ),
            &[],
        )
    }

    fn set_level(&self, level: &str) -> Result<(), DriverError> {
        self.session
            .run(&format!("ALTER SESSION SET STATISTICS_LEVEL = {level}"))
            .map(drop)
    }

    fn send(&self, document: String) -> bool {
        let columns: Arc<[ResultColumn]> = Arc::from([ResultColumn::new("PLAN", column_type("CLOB"))]);
        let rows = ResultBatch::with_rows(1, vec![vec![Value::Text(document)]]);
        [
            ResultEvent::ResultSetStarted { columns },
            ResultEvent::Rows(rows),
            ResultEvent::ResultSetFinished {
                retained: 1,
                total_rows: Some(1),
                truncation: Truncation::Complete,
            },
        ]
        .into_iter()
        .all(|event| self.events.send(event))
    }
}

// Only Oracle's own levels, so what is read back is never spliced into a statement.
fn known_level(level: &str) -> Option<&'static str> {
    ["BASIC", "TYPICAL", GATHERING]
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(level.trim()))
}

// An array of the plan's rows by column name, with no name for a NULL.
fn document(rows: &[Vec<Value>], kind: PlanKind) -> String {
    let names: Vec<&str> = match kind {
        PlanKind::Estimated => PLAN_COLUMNS.to_vec(),
        PlanKind::Actual => PLAN_COLUMNS.iter().chain(ACTUAL_COLUMNS).copied().collect(),
    };
    let rows: Vec<BTreeMap<&str, serde_json::Value>> = rows
        .iter()
        .map(|row| {
            names
                .iter()
                .zip(row)
                .filter_map(|(name, value)| Some((*name, json(value)?)))
                .collect()
        })
        .collect();
    serde_json::json!(rows).to_string()
}

fn json(value: &Value) -> Option<serde_json::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Int(integer) => (*integer).into(),
        Value::Decimal(decimal) => {
            let text = decimal.to_string();
            match text.parse::<f64>().ok().and_then(serde_json::Number::from_f64) {
                Some(number) => number.into(),
                None => text.into(),
            }
        }
        Value::Text(text) => text.as_str().into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_rows_by_column_name_without_its_nulls() {
        let row = vec![
            Value::Int(0),
            Value::Null,
            Value::Int(0),
            Value::Text("SELECT STATEMENT".to_owned()),
        ];

        assert_eq!(
            document(&[row], PlanKind::Estimated),
            r#"[{"DEPTH":0,"ID":0,"OPERATION":"SELECT STATEMENT"}]"#
        );
    }

    #[test]
    fn only_a_level_oracle_has_is_set_again() {
        assert_eq!(known_level("typical"), Some("TYPICAL"));
        assert_eq!(known_level("ALL; DROP"), None);
    }
}
