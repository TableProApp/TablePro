use std::sync::Arc;

use serde_json::Value as Json;
use serde_json::value::RawValue;
use tablepro_core::statement::{RowGuard, Statement};
use tablepro_core::{DriverError, StopRequest, WriteBatch, WriteLedger, WriteReport};
use tablepro_net::http::RequestStage;

use crate::console::{self, Request};
use crate::point;
use crate::rest::QdrantHttp;

/// One save step as a REST request and the proof it has to produce.
pub(crate) struct Step {
    request: Request,
    guard: RowGuard,
}

/// Turn a batch into its REST requests, refusing before anything is sent
/// what Qdrant cannot do: a step whose text is not a REST request, or a
/// guard that needs a per-row affected count, which Qdrant does not
/// report.
pub(crate) fn plan(batch: &WriteBatch) -> Result<Vec<Step>, DriverError> {
    batch
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            if matches!(step.guard, RowGuard::AffectedExactly(_)) {
                return Err(DriverError::GuardUnsupported { statement_index: index });
            }
            let request = request_of(&step.statement, index)?;
            if request.is_read() {
                return Err(DriverError::Protocol(format!("write step {index} is a read")));
            }
            Ok(Step {
                request,
                guard: step.guard.clone(),
            })
        })
        .collect()
}

/// Run the planned steps one at a time, recording each in the ledger so
/// an interruption knows how far the save got.
pub(crate) async fn run(
    http: &QdrantHttp,
    steps: &[Step],
    ledger: &Arc<WriteLedger>,
    stop: &StopRequest,
) -> Result<WriteReport, DriverError> {
    let mut rows_affected = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        if let Some((probe, expected)) = step.guard.probe() {
            let matched = probe_count(http, probe, index, stop).await?;
            if matched != expected {
                return Err(DriverError::RowGuardFailed {
                    statement_index: index,
                    expected,
                    actual: matched,
                });
            }
        }
        ledger.statement_sending(index);
        let answer = http
            .send(
                step.request.method.clone(),
                &step.request.path,
                body_bytes(&step.request.body),
                RequestStage::Statement,
                stop,
            )
            .await?;
        answer.result(RequestStage::Statement)?;
        ledger.statement_confirmed(index);
        // Qdrant reports an operation's status, not a per-row count.
        rows_affected.push(None);
    }
    Ok(WriteReport::new(rows_affected))
}

/// The number of points a probe matches, for a step whose proof is a
/// count: the `count` of a count request, else the points returned.
async fn probe_count(
    http: &QdrantHttp,
    probe: &Statement,
    index: usize,
    stop: &StopRequest,
) -> Result<u64, DriverError> {
    let request = request_of(probe, index)?;
    let answer = http
        .send(
            request.method.clone(),
            &request.path,
            body_bytes(&request.body),
            RequestStage::Statement,
            stop,
        )
        .await?;
    let result = answer.result(RequestStage::Statement)?;
    if let Some(count) = result.get("count").and_then(Json::as_u64) {
        return Ok(count);
    }
    let raw = answer.result_raw(RequestStage::Statement)?;
    Ok(point::points_of(&raw).len() as u64)
}

fn request_of(statement: &Statement, index: usize) -> Result<Request, DriverError> {
    console::parse(statement.sql())
        .ok_or_else(|| DriverError::Protocol(format!("write step {index} is not a Qdrant REST request")))
}

fn body_bytes(body: &Option<Box<RawValue>>) -> Option<Vec<u8>> {
    body.as_ref().map(|body| body.get().as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use tablepro_core::ForeignKeyMode;
    use tablepro_core::meta::TableRef;
    use tablepro_core::statement::{GuardedStatement, StatementBuilder};
    use tablepro_core::{WriteBatch, WriteKind};

    use super::*;

    fn step(sql: &str, guard: RowGuard) -> GuardedStatement {
        let mut builder = StatementBuilder::new();
        builder.push_sql(sql);
        GuardedStatement {
            statement: builder.finish(),
            guard,
        }
    }

    fn batch(steps: Vec<GuardedStatement>) -> WriteBatch {
        WriteBatch::new(
            WriteKind::RowChanges,
            TableRef::unqualified("docs"),
            steps,
            ForeignKeyMode::Enforced,
        )
    }

    #[test]
    fn an_affected_count_guard_is_refused_before_anything_is_sent() {
        let batch = batch(vec![step(
            "PUT /collections/docs/points\n{\"points\": []}",
            RowGuard::AffectedExactly(1),
        )]);

        assert!(matches!(
            plan(&batch),
            Err(DriverError::GuardUnsupported { statement_index: 0 })
        ));
    }

    #[test]
    fn a_read_as_a_write_step_is_refused() {
        let batch = batch(vec![step("GET /collections/docs", RowGuard::None)]);

        assert!(matches!(plan(&batch), Err(DriverError::Protocol(_))));
    }

    #[test]
    fn a_delete_plans_as_one_step() {
        let batch = batch(vec![step(
            "POST /collections/docs/points/delete\n{\"points\": [1]}",
            RowGuard::None,
        )]);

        assert_eq!(plan(&batch).expect("a plan").len(), 1);
    }
}
