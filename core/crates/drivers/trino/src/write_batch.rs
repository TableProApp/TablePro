use std::sync::Arc;

use tablepro_core::statement::RowGuard;
use tablepro_core::{DriverError, SessionFate, StopRequest, WriteBatch, WriteLedger, WriteReport};

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::dialect::TrinoDialect;
use crate::result_stream::drain;
use tablepro_net::http::RequestStage;

/// Refuse a batch before anything is sent: a read-only connection never
/// writes, Trino cannot suspend foreign keys, and no connector reports an
/// exact affected-row count for a guard to check.
pub(crate) fn precheck(batch: &WriteBatch, read_only: bool) -> Result<(), DriverError> {
    batch.precheck(read_only)?;
    match batch
        .steps
        .iter()
        .position(|step| matches!(step.guard, RowGuard::AffectedExactly(_)))
    {
        Some(statement_index) => Err(DriverError::GuardUnsupported { statement_index }),
        None => Ok(()),
    }
}

/// Everything one write needs once its task runs.
pub(crate) struct WritePlan {
    pub(crate) batch: WriteBatch,
    pub(crate) ledger: Arc<WriteLedger>,
    pub(crate) client: Arc<TrinoClient>,
    pub(crate) dialect: Arc<TrinoDialect>,
}

/// Apply the batch one statement at a time. Each statement autocommits on
/// the coordinator, so a later failure leaves the earlier ones standing,
/// which the ledger reports as partially applied.
pub(crate) async fn perform(
    plan: &WritePlan,
    stop: &Arc<TrinoStop>,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    let ledger = &plan.ledger;
    let mut report = Vec::with_capacity(plan.batch.steps.len());
    for (index, step) in plan.batch.steps.iter().enumerate() {
        if request.is_requested() {
            return Err(ledger.interrupted(stop.interrupted(request), SessionFate::Discarded));
        }
        ledger.statement_sending(index);
        match drain(
            &plan.client,
            stop,
            &*plan.dialect,
            step.statement.sql(),
            RequestStage::Statement,
        )
        .await
        {
            Ok(written) => {
                ledger.statement_confirmed(index);
                report.push(written);
            }
            Err(error) if applied_nothing(&error) => {
                return Err(ledger.failed(index, error, SessionFate::RolledBack));
            }
            Err(error) => return Err(ledger.interrupted(error, SessionFate::Discarded)),
        }
    }
    Ok(WriteReport::new(report))
}

/// A statement the coordinator refused never ran; one the link cut short
/// may have, so its outcome is left open.
fn applied_nothing(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}

#[cfg(test)]
mod tests {
    use tablepro_core::meta::TableRef;
    use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
    use tablepro_core::{ForeignKeyMode, ReadOnlyRefusal, WriteKind};

    use super::*;

    fn statement(sql: &str) -> Statement {
        let mut builder = StatementBuilder::new();
        builder.push_sql(sql);
        builder.finish()
    }

    fn batch(steps: Vec<GuardedStatement>) -> WriteBatch {
        WriteBatch::new(
            WriteKind::RowChanges,
            TableRef::unqualified("t"),
            steps,
            ForeignKeyMode::Enforced,
        )
    }

    #[test]
    fn affected_exactly_is_guard_unsupported() {
        let steps = vec![GuardedStatement::affecting_exactly(
            statement("DELETE FROM t WHERE id = 1"),
            1,
        )];

        assert_eq!(
            precheck(&batch(steps), false),
            Err(DriverError::GuardUnsupported { statement_index: 0 })
        );
    }

    #[test]
    fn a_read_only_connection_refuses_before_anything_is_sent() {
        assert!(matches!(
            precheck(&batch(Vec::new()), true),
            Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
        ));
    }

    #[test]
    fn a_refused_statement_is_known_not_to_have_applied() {
        assert!(applied_nothing(&DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)));
        assert!(!applied_nothing(&DriverError::Cancelled));
    }
}
