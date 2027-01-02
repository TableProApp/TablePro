//! A save, one statement at a time.
//!
//! D1 exposes no interactive transaction over the REST API, so a save is
//! a sequence of statements that each land on their own and nothing takes
//! back (`WriteAtomicity::StatementByStatement`). Every probe runs first,
//! so a row that moved stops the save before any write is sent. A step's
//! probe runs again right before its own statement once an earlier one
//! has landed, since that statement can change what the probe counts.

use tablepro_core::statement::{GuardedStatement, RowGuard, Statement};
use tablepro_core::{
    DriverError, LossPhase, SessionFate, StopReason, StopRequest, TimeoutPhase, WriteBatch, WriteLedger, WriteReport,
};
use tablepro_net::http::RequestStage;
use tablepro_sqlite_dialect::reports_changes;

use crate::endpoint::D1Endpoint;
use crate::errors::is_statement_failure;
use crate::read::count;
use crate::value::{LargeNumber, encode_params};

pub(crate) async fn run(
    endpoint: &D1Endpoint,
    batch: &WriteBatch,
    ledger: &WriteLedger,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    for (index, step) in batch.steps.iter().enumerate() {
        prove(endpoint, ledger, request, index, step).await?;
    }
    let mut report = Vec::with_capacity(batch.steps.len());
    for (index, step) in batch.steps.iter().enumerate() {
        if index > 0 {
            prove(endpoint, ledger, request, index, step).await?;
        }
        if request.is_requested() {
            return Err(ledger.interrupted(stop_cause(request.reason()), SessionFate::Discarded));
        }
        ledger.statement_sending(index);
        let changes = match execute(endpoint, &step.statement).await {
            Ok(changes) => changes,
            Err(error) => {
                return Err(match is_statement_failure(&error) {
                    true => ledger.failed(index, error, SessionFate::Discarded),
                    false => ledger.interrupted(error, SessionFate::Discarded),
                });
            }
        };
        if let Some(expected) = exact_guard(step)
            && expected != changes
        {
            // The statement already ran: a mismatch of 0 means its WHERE
            // matched nothing, so nothing changed, but a larger count means
            // rows were changed that cannot be put back.
            return Err(ledger.guard_failed(index, expected, changes, SessionFate::Discarded));
        }
        ledger.statement_confirmed(index);
        report.push(reports_changes(step.statement.sql()).then_some(changes));
    }
    Ok(WriteReport::new(report))
}

fn exact_guard(step: &GuardedStatement) -> Option<u64> {
    match &step.guard {
        RowGuard::AffectedExactly(rows) => Some(*rows),
        _ => None,
    }
}

/// Count the rows step `index` would change, and refuse the step unless
/// they are the ones it was written for. Nothing is in flight while a
/// probe runs, so the ledger reports what the earlier steps applied.
async fn prove(
    endpoint: &D1Endpoint,
    ledger: &WriteLedger,
    request: &StopRequest,
    index: usize,
    step: &GuardedStatement,
) -> Result<(), DriverError> {
    let Some((probe, expected)) = step.guard.probe() else {
        return Ok(());
    };
    if request.is_requested() {
        return Err(ledger.interrupted(stop_cause(request.reason()), SessionFate::RolledBack));
    }
    match count(endpoint, probe).await {
        Ok(actual) if actual == expected => Ok(()),
        Ok(actual) => Err(ledger.guard_failed(index, expected, actual, SessionFate::RolledBack)),
        Err(error) if is_statement_failure(&error) => Err(ledger.failed(index, error, SessionFate::RolledBack)),
        Err(error) => Err(ledger.interrupted(error, SessionFate::RolledBack)),
    }
}

/// Run one statement to its end and give back the rows it changed.
async fn execute(endpoint: &D1Endpoint, statement: &Statement) -> Result<u64, DriverError> {
    let result = endpoint
        .query_one(
            RequestStage::Statement,
            statement.sql(),
            &encode_params(statement)?,
            LargeNumber::Unmarked,
        )
        .await?;
    Ok(result.changes)
}

pub(crate) fn stop_cause(reason: Option<StopReason>) -> DriverError {
    match reason {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        Some(StopReason::Shutdown) => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
        Some(StopReason::Cancelled) | None => DriverError::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::statement::StatementBuilder;

    use super::*;

    fn statement(sql: &str) -> Statement {
        let mut builder = StatementBuilder::new();
        builder.push_sql(sql);
        builder.finish()
    }

    #[test]
    fn an_exact_guard_is_read_from_the_step() {
        let guarded = GuardedStatement::affecting_exactly(statement("UPDATE t SET a = 1 WHERE id = 1"), 1);
        assert_eq!(exact_guard(&guarded), Some(1));

        let plain = GuardedStatement::unguarded(statement("INSERT INTO t VALUES (1)"));
        assert_eq!(exact_guard(&plain), None);

        let probed = GuardedStatement {
            statement: statement("DELETE FROM t WHERE id = 1"),
            guard: RowGuard::ProbeExactly {
                probe: statement("SELECT count(*) FROM t WHERE id = 1"),
                rows: 1,
            },
        };
        assert_eq!(exact_guard(&probed), None);
    }

    #[test]
    fn a_shutdown_is_a_lost_connection_and_a_deadline_a_timeout() {
        assert!(matches!(
            stop_cause(Some(StopReason::Shutdown)),
            DriverError::ConnectionLost { .. }
        ));
        assert!(matches!(
            stop_cause(Some(StopReason::DeadlineElapsed)),
            DriverError::Timeout { .. }
        ));
        assert!(matches!(stop_cause(None), DriverError::Cancelled));
    }
}
