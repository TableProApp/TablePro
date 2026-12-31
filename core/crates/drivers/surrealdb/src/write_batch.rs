//! A save, applied a statement at a time. SurrealDB over HTTP has no
//! multi-request transaction, so each step stands on its own
//! (`WriteAtomicity::StatementByStatement`): a write that fails keeps the
//! steps before it, which the ledger records.

use std::sync::Arc;

use serde_json::Value as Json;
use tablepro_core::statement::{GuardedStatement, RowGuard};
use tablepro_core::{DriverError, SessionFate, StopRequest, WriteBatch, WriteLedger, WriteReport};
use tablepro_net::http::RequestStage;

use crate::endpoint::SurrealEndpoint;
use crate::execute::{as_value, run_statement};
use crate::scope::Scope;

pub(crate) async fn run(
    endpoint: Arc<SurrealEndpoint>,
    scope: Scope,
    batch: &WriteBatch,
    ledger: &WriteLedger,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    let mut report = Vec::with_capacity(batch.steps.len());
    for (index, step) in batch.steps.iter().enumerate() {
        if request.is_requested() {
            return Err(ledger.interrupted(DriverError::Cancelled, SessionFate::RolledBack));
        }
        prove(&endpoint, &scope, ledger, index, step).await?;
        ledger.statement_sending(index);
        let affected = match run_statement(&endpoint, &scope, &step.statement, RequestStage::Statement).await {
            Ok(result) => affected_count(&as_value(&result)),
            Err(error) => return Err(failure(ledger, index, error)),
        };
        if let Some(expected) = expected_rows(&step.guard)
            && expected != affected
        {
            return Err(ledger.guard_failed(index, expected, affected, SessionFate::RolledBack));
        }
        ledger.statement_confirmed(index);
        report.push(Some(affected));
    }
    Ok(WriteReport::new(report))
}

/// A probe guard counts the records its key names before the step.
async fn prove(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    ledger: &WriteLedger,
    index: usize,
    step: &GuardedStatement,
) -> Result<(), DriverError> {
    let Some((probe, expected)) = step.guard.probe() else {
        return Ok(());
    };
    match run_statement(endpoint, scope, probe, RequestStage::Statement).await {
        Ok(result) => {
            let actual = affected_count(&as_value(&result));
            match actual == expected {
                true => Ok(()),
                false => Err(ledger.guard_failed(index, expected, actual, SessionFate::RolledBack)),
            }
        }
        Err(error) => Err(ledger.failed(index, error, SessionFate::RolledBack)),
    }
}

fn expected_rows(guard: &RowGuard) -> Option<u64> {
    match guard {
        RowGuard::AffectedExactly(rows) => Some(*rows),
        RowGuard::None | RowGuard::ProbeExactly { .. } => None,
    }
}

/// A write statement answers the records it changed, so their count is
/// what it affected; a scalar answer is one.
fn affected_count(result: &Json) -> u64 {
    match result {
        Json::Array(records) => records.len() as u64,
        Json::Null => 0,
        _ => 1,
    }
}

/// A refused statement applied nothing; a lost connection may have applied
/// it, so its fate is left open.
fn failure(ledger: &WriteLedger, index: usize, error: DriverError) -> DriverError {
    match error {
        DriverError::ConnectionLost { .. } | DriverError::Transport(_) | DriverError::Timeout { .. } => {
            ledger.interrupted(error, SessionFate::Discarded)
        }
        other => ledger.failed(index, other, SessionFate::RolledBack),
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build answers with json!; key order is irrelevant to the assertions"
    )]

    use serde_json::json;

    use super::*;

    #[test]
    fn affected_is_the_count_of_changed_records() {
        assert_eq!(
            affected_count(&json!([{ "id": "person:ann" }, { "id": "person:bo" }])),
            2
        );
        assert_eq!(affected_count(&json!(null)), 0);
        assert_eq!(affected_count(&json!("ok")), 1);
    }

    #[test]
    fn a_lost_connection_leaves_the_write_open() {
        let ledger = WriteLedger::new(tablepro_core::WriteAtomicity::StatementByStatement);
        ledger.statement_sending(0);
        let lost = failure(
            &ledger,
            0,
            DriverError::ConnectionLost {
                during: tablepro_core::LossPhase::Statement,
            },
        );
        assert!(!matches!(lost, DriverError::RolledBack { .. }), "{lost:?}");
    }
}
