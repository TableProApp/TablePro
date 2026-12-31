//! A save, as a sequence of autocommit statements.
//!
//! Snowflake runs each REST statement on its own, so there is no
//! transaction to wrap the save in. Every probe runs first, so a row
//! that moved stops the save before any statement is sent. Once a
//! statement lands it cannot be undone, which is what the ledger reports
//! for `StatementByStatement`.

use tablepro_core::statement::{GuardedStatement, Statement};
use tablepro_core::{DriverError, SessionFate, StopRequest, WriteBatch, WriteLedger, WriteReport};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;

use crate::endpoint::{SnowflakeEndpoint, stop_cause};

/// Refuse a batch before anything is sent: a read-only connection never
/// writes, and Snowflake cannot suspend foreign keys it does not have.
pub(crate) fn precheck(batch: &WriteBatch, read_only: bool) -> Result<(), DriverError> {
    batch.precheck(read_only)
}

pub(crate) async fn perform(
    endpoint: &SnowflakeEndpoint,
    batch: &WriteBatch,
    ledger: &WriteLedger,
    deadline: Option<Instant>,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    for (index, step) in batch.steps.iter().enumerate() {
        prove(endpoint, ledger, deadline, request, index, step).await?;
    }
    let mut report = Vec::with_capacity(batch.steps.len());
    for (index, step) in batch.steps.iter().enumerate() {
        if request.is_requested() {
            return Err(ledger.interrupted(stop_cause(request.reason()), SessionFate::Discarded));
        }
        ledger.statement_sending(index);
        match execute(endpoint, &step.statement, deadline, request).await {
            Ok(affected) => {
                ledger.statement_confirmed(index);
                report.push(affected);
            }
            // A statement in flight when the stop came may or may not have
            // landed, so the save's outcome is unknown.
            Err(error) if request.is_requested() => {
                return Err(ledger.interrupted(error, SessionFate::Discarded));
            }
            // A statement the server refused ran nothing, so autocommit
            // leaves it rolled back.
            Err(error) => return Err(ledger.failed(index, error, SessionFate::RolledBack)),
        }
    }
    Ok(WriteReport::new(report))
}

/// Count the rows a step would change and refuse it unless they are the
/// ones it was written for. Nothing is in flight while a probe runs.
async fn prove(
    endpoint: &SnowflakeEndpoint,
    ledger: &WriteLedger,
    deadline: Option<Instant>,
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
    match count(endpoint, probe, deadline, request).await {
        Ok(actual) if actual == expected => Ok(()),
        Ok(actual) => Err(ledger.guard_failed(index, expected, actual, SessionFate::RolledBack)),
        Err(error) if request.is_requested() => Err(ledger.interrupted(error, SessionFate::RolledBack)),
        Err(error) => Err(ledger.failed(index, error, SessionFate::RolledBack)),
    }
}

/// Run one statement to its end and give back the rows it reported
/// changing. Snowflake reports a count for a DML statement as its one
/// result row; a statement that reports none is `None`, not zero.
async fn execute(
    endpoint: &SnowflakeEndpoint,
    statement: &Statement,
    deadline: Option<Instant>,
    request: &StopRequest,
) -> Result<Option<u64>, DriverError> {
    let body = endpoint.request(statement.sql(), deadline);
    let result = endpoint.run(RequestStage::Statement, &body, None, request).await?;
    Ok(result
        .rows
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next().flatten())
        .and_then(|count| count.parse().ok()))
}

async fn count(
    endpoint: &SnowflakeEndpoint,
    probe: &Statement,
    deadline: Option<Instant>,
    request: &StopRequest,
) -> Result<u64, DriverError> {
    let body = endpoint.request(probe.sql(), deadline);
    let result = endpoint.run(RequestStage::Statement, &body, Some(1), request).await?;
    result
        .rows
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next().flatten())
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| DriverError::Protocol("the key probe returned no count".to_owned()))
}

#[cfg(test)]
mod tests {
    use tablepro_core::meta::TableRef;
    use tablepro_core::{ForeignKeyCheck, ForeignKeyMode, ReadOnlyRefusal, UnsupportedFeature, WriteKind};

    use super::*;

    fn batch(foreign_keys: ForeignKeyMode) -> WriteBatch {
        WriteBatch::new(
            WriteKind::RowChanges,
            TableRef::unqualified("t"),
            Vec::new(),
            foreign_keys,
        )
    }

    #[test]
    fn a_read_only_connection_refuses_before_anything_is_sent() {
        assert!(matches!(
            precheck(&batch(ForeignKeyMode::Enforced), true),
            Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
        ));
    }

    #[test]
    fn suspended_foreign_keys_are_refused() {
        let suspended = ForeignKeyMode::SuspendedThenVerified {
            checks: vec![ForeignKeyCheck::same_table(TableRef::unqualified("t"))],
        };

        assert!(matches!(
            precheck(&batch(suspended), false),
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::ForeignKeySuspension
            })
        ));
        assert!(precheck(&batch(ForeignKeyMode::Enforced), false).is_ok());
    }
}
