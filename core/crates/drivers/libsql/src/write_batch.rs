//! A save, as one transaction on one stream.
//!
//! The statements go in requests of many steps, each waiting for the one
//! before it, so a far server costs one round trip rather than one per
//! statement. COMMIT goes in a request of its own once every row count
//! was checked: until then a stop or a lost link leaves nothing behind,
//! because the server rolls back a stream it loses.

use tablepro_core::statement::{GuardedStatement, RowGuard};
use tablepro_core::{
    DriverError, ForeignKeyCheck, ForeignKeyMode, LossPhase, SessionFate, StopReason, StopRequest, TimeoutPhase,
    WriteBatch, WriteLedger, WriteReport,
};
use tablepro_sqlite_dialect::{ForeignKeyVerification, reports_changes};

use crate::catalog::StreamCatalog;
use crate::encode::{command, query};
use crate::errors::{is_statement_failure, statement_error, transaction_ended};
use crate::hrana::{Arg, Batch, BatchResult, Condition, Step, Stmt, StmtResult, StreamRequest, StreamResult};
use crate::result_stream::count_of;
use crate::stream::HranaStream;
use crate::wire_value::WireValue;

/// Where a request is full. The server reads one whole before it runs
/// any of it.
const REQUEST_STEPS: usize = 500;
const REQUEST_BYTES: usize = 1 << 20;

pub(crate) async fn run(
    mut stream: HranaStream,
    batch: &WriteBatch,
    ledger: &WriteLedger,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    let ran = tokio::select! {
        biased;
        ran = statements(&mut stream, batch, ledger) => ran,
        () = request.requested() => {
            drop(stream);
            return Err(ledger.interrupted(stop_cause(request.reason()), SessionFate::RolledBack));
        }
    };
    let rows_affected = match ran {
        Ok(rows_affected) => rows_affected,
        Err(failure) => {
            // Waited for, so the write lock is free once the save answers.
            let fate = match stream.close().await {
                Ok(()) => SessionFate::RolledBack,
                Err(_) => SessionFate::Discarded,
            };
            return Err(match failure {
                Failure::Step { index, error } if is_statement_failure(&error) => ledger.failed(index, error, fate),
                Failure::Step { error, .. } => ledger.interrupted(error, fate),
                Failure::Guard {
                    index,
                    expected,
                    actual,
                } => ledger.guard_failed(index, expected, actual, fate),
                Failure::Begin(error) => error,
            });
        }
    };
    ledger.commit_sending(None);
    // Past this point a stop would turn a known outcome into an unknown
    // one, so the COMMIT is waited for whatever was asked.
    commit(&mut stream)
        .await
        .map_err(|error| match is_statement_failure(&error) {
            true => ledger.failed(batch.steps.len(), error, SessionFate::RolledBack),
            false => ledger.interrupted(error, SessionFate::Discarded),
        })?;
    Ok(WriteReport::new(rows_affected))
}

enum Failure {
    /// Nothing ran: another writer holds the lock, or the link is down.
    Begin(DriverError),
    Step {
        index: usize,
        error: DriverError,
    },
    Guard {
        index: usize,
        expected: u64,
        actual: u64,
    },
}

async fn statements(
    stream: &mut HranaStream,
    batch: &WriteBatch,
    ledger: &WriteLedger,
) -> Result<Vec<Option<u64>>, Failure> {
    let checks: Option<&[ForeignKeyCheck]> = match &batch.foreign_keys {
        ForeignKeyMode::Enforced => None,
        ForeignKeyMode::SuspendedThenVerified { checks } => Some(checks),
    };
    let mut verification = match checks {
        Some(checks) => {
            begin_unenforced(stream).await.map_err(Failure::Begin)?;
            let before = ForeignKeyVerification::before(&mut StreamCatalog::within(stream), checks).await;
            Some(before.map_err(|error| Failure::Step { index: 0, error })?)
        }
        None => None,
    };

    let mut affected = Vec::with_capacity(batch.steps.len());
    let mut begun = verification.is_some();
    for request in requests(&batch.steps)? {
        for planned in &request {
            ledger.statement_sending(planned.index);
        }
        run_request(stream, begun, &request, ledger, &mut affected).await?;
        begun = true;
    }

    if let Some(verification) = &mut verification {
        let index = batch.steps.len();
        let broken = verification
            .broken_by_batch(&mut StreamCatalog::within(stream))
            .await
            .map_err(|error| Failure::Step { index, error })?;
        if let Some(error) = broken {
            return Err(Failure::Step { index, error });
        }
    }
    Ok(affected)
}

/// The pragma does nothing inside a transaction, so it goes first. The
/// stream is not used after the batch, so nothing turns it back on.
async fn begin_unenforced(stream: &mut HranaStream) -> Result<(), DriverError> {
    let steps = vec![
        Step::new(Stmt::command("PRAGMA foreign_keys = OFF")),
        begin().when(Condition::Ok { step: 0 }),
    ];
    let answer = send(stream, steps).await?;
    let answer = parsed(&answer)?;
    for outcome in outcomes(answer) {
        outcome?;
    }
    Ok(())
}

/// Takes the write lock before the first guard reads anything, so
/// another writer shows up before any of the batch ran.
fn begin() -> Step {
    Step::new(Stmt::command("BEGIN IMMEDIATE"))
}

/// A step of the batch, and what its answer is held to.
struct Planned {
    index: usize,
    stmt: Stmt,
    role: Role,
}

enum Role {
    /// Counts the rows the statement after it is to change.
    Probe {
        rows: u64,
    },
    Statement {
        exactly: Option<u64>,
        reports: bool,
    },
}

/// The batch's steps, split into requests that are not too large.
fn requests(steps: &[GuardedStatement]) -> Result<Vec<Vec<Planned>>, Failure> {
    let mut requests = vec![Vec::new()];
    let mut bytes = 0;
    for (index, step) in steps.iter().enumerate() {
        let failed = |error| Failure::Step { index, error };
        let mut planned = Vec::with_capacity(2);
        if let Some((probe, rows)) = step.guard.probe() {
            planned.push(Planned {
                index,
                stmt: query(probe).map_err(failed)?,
                role: Role::Probe { rows },
            });
        }
        planned.push(Planned {
            index,
            stmt: command(&step.statement).map_err(failed)?,
            role: Role::Statement {
                exactly: match &step.guard {
                    RowGuard::AffectedExactly(rows) => Some(*rows),
                    _ => None,
                },
                reports: reports_changes(step.statement.sql()),
            },
        });
        let size: usize = planned.iter().map(|planned| stmt_bytes(&planned.stmt)).sum();
        let last = requests.last().map_or(0, Vec::len);
        if last > 0 && (last + planned.len() > REQUEST_STEPS || bytes + size > REQUEST_BYTES) {
            requests.push(Vec::new());
            bytes = 0;
        }
        bytes += size;
        if let Some(request) = requests.last_mut() {
            request.extend(planned);
        }
    }
    Ok(requests)
}

fn stmt_bytes(stmt: &Stmt) -> usize {
    let args: usize = stmt
        .args
        .iter()
        .map(|arg| match arg {
            Arg::Text { value } | Arg::Integer { value } => value.len(),
            Arg::Blob { base64 } => base64.len(),
            Arg::Null | Arg::Float { .. } => 8,
        })
        .sum();
    stmt.sql.len() + args
}

async fn run_request(
    stream: &mut HranaStream,
    begun: bool,
    request: &[Planned],
    ledger: &WriteLedger,
    affected: &mut Vec<Option<u64>>,
) -> Result<(), Failure> {
    let first = request.first().map_or(0, |planned| planned.index);
    let mut steps = Vec::with_capacity(request.len() + 1);
    if !begun {
        steps.push(begin());
    }
    for planned in request {
        // A transaction the server ended must not leave the statements
        // after it to land one by one.
        let condition = match steps.len().checked_sub(1) {
            Some(step) => Condition::Ok { step },
            None => Condition::in_transaction(),
        };
        steps.push(Step::new(planned.stmt.clone()).when(condition));
    }
    let lost = |error| Failure::Step { index: first, error };
    let answer = send(stream, steps).await.map_err(lost)?;
    let mut outcomes = outcomes(parsed(&answer).map_err(lost)?).into_iter();
    if !begun {
        outcomes
            .next()
            .unwrap_or_else(|| Err(transaction_ended()))
            .map_err(Failure::Begin)?;
    }
    for planned in request {
        let index = planned.index;
        let result = outcomes
            .next()
            .unwrap_or_else(|| Err(transaction_ended()))
            .map_err(|error| Failure::Step { index, error })?;
        let (expected, actual) = match &planned.role {
            Role::Probe { rows } => {
                let count = result.rows.into_iter().next().and_then(|row| row.into_iter().next());
                let count = count_of(count.map(WireValue::decode).as_ref());
                (Some(*rows), count.map_err(|error| Failure::Step { index, error })?)
            }
            Role::Statement { exactly, reports } => {
                ledger.statement_confirmed(index);
                affected.push(reports.then_some(result.affected_row_count));
                (*exactly, result.affected_row_count)
            }
        };
        if let Some(expected) = expected.filter(|expected| *expected != actual) {
            return Err(Failure::Guard {
                index,
                expected,
                actual,
            });
        }
    }
    Ok(())
}

/// COMMIT, and a ROLLBACK for when the server refuses it, as it does with
/// a deferred foreign key still broken.
async fn commit(stream: &mut HranaStream) -> Result<(), DriverError> {
    let steps = vec![
        Step::new(Stmt::command("COMMIT")).when(Condition::in_transaction()),
        Step::new(Stmt::command("ROLLBACK")).when(Condition::in_transaction()),
    ];
    let requests = [StreamRequest::Batch { batch: Batch { steps } }, StreamRequest::Close];
    let answer = stream.pipeline(&requests).await;
    let results = match answer {
        Ok(results) => results,
        // The server let the stream go before the COMMIT, so it never ran.
        Err(DriverError::ConnectionLost {
            during: LossPhase::Idle,
        }) => return Err(transaction_ended()),
        Err(DriverError::Server(diagnostics)) => {
            // A proxy between may have answered for a COMMIT that ran.
            return Err(DriverError::Protocol(diagnostics.to_string()));
        }
        Err(error) => return Err(error),
    };
    let answer = results.into_iter().next().map(batch_answer).unwrap_or_else(missing)?;
    let mut outcomes = outcomes(parsed(&answer)?).into_iter();
    outcomes.next().unwrap_or_else(|| Err(transaction_ended())).map(|_| ())
}

async fn send(stream: &mut HranaStream, steps: Vec<Step>) -> Result<String, DriverError> {
    let requests = [StreamRequest::Batch { batch: Batch { steps } }];
    let results = stream.pipeline(&requests).await?;
    results.into_iter().next().map(batch_answer).unwrap_or_else(missing)
}

fn batch_answer(result: StreamResult) -> Result<String, DriverError> {
    if let Some(error) = result.error {
        return Err(statement_error(error));
    }
    match result.response.and_then(|response| response.result) {
        Some(result) => Ok(result.get().to_owned()),
        None => missing(),
    }
}

fn missing() -> Result<String, DriverError> {
    Err(DriverError::Protocol("the server's answer holds no result".to_owned()))
}

fn parsed(answer: &str) -> Result<BatchResult<'_>, DriverError> {
    serde_json::from_str(answer)
        .map_err(|error| DriverError::Protocol(format!("the batch's answer could not be read: {error}")))
}

/// Each step's result. A step that was skipped has none: its transaction
/// ended before it.
fn outcomes(answer: BatchResult<'_>) -> Vec<Result<StmtResult<'_>, DriverError>> {
    let mut errors = answer.step_errors.into_iter();
    answer
        .step_results
        .into_iter()
        .map(|result| match (result, errors.next().flatten()) {
            (_, Some(error)) => Err(statement_error(error)),
            (Some(result), None) => Ok(result),
            (None, None) => Err(transaction_ended()),
        })
        .collect()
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

    fn insert(length: usize) -> GuardedStatement {
        let mut builder = StatementBuilder::new();
        builder.push_sql(&format!("INSERT INTO t VALUES ('{}')", "x".repeat(length)));
        GuardedStatement::unguarded(builder.finish())
    }

    fn sizes(steps: &[GuardedStatement]) -> Vec<usize> {
        let Ok(requests) = requests(steps) else {
            panic!("a request could not be planned");
        };
        requests.iter().map(Vec::len).collect()
    }

    #[test]
    fn a_long_batch_goes_in_several_requests() {
        assert_eq!(sizes(&vec![insert(1); 1_200]), [500, 500, 200]);
        assert_eq!(sizes(&vec![insert(600_000); 3]), [1, 1, 1]);
        assert_eq!(sizes(&[insert(3_000_000), insert(1)]), [1, 1]);
    }

    #[test]
    fn a_skipped_step_reads_as_the_transaction_having_ended() {
        let answer = r#"{"step_results":[null,null],"step_errors":[{"message":"SQLite error: x","code":"TRANSACTION_TIMEOUT"},null]}"#;
        let outcomes = outcomes(parsed(answer).unwrap());

        assert_eq!(outcomes.len(), 2);
        assert!(matches!(&outcomes[0], Err(error) if error.to_string().contains('x')));
        assert_eq!(outcomes[1].as_ref().err(), Some(&transaction_ended()));
    }
}
