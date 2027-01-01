use std::sync::Arc;

use tablepro_core::column::ColumnInfo;
use tablepro_core::edits::{SaveOutcome, SaveSnapshot, TrackedChanges};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::TableRef;
use tablepro_core::save::{ChangeSet, SavePlan, plan_save};
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::statement::Statement;
use tablepro_core::value::same_value;
use tablepro_core::{CommitResolution, DriverError, SafeModeLevel, Value, WriteGate, WriteKind, WriteReport};
use tablepro_session::{OperationError, OperationKind, Session};

use super::values::{HEAD_BYTES, hex_head};
use super::{PlannedStatement, RowSaveOutcome, SaveGate, TableEditor};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::results::ResultSet;
use crate::runtime::on_runtime;

type RanBatch = (
    Result<WriteReport, OperationError>,
    Option<Result<CommitResolution, OperationError>>,
);

impl TableEditor {
    // Runs the plan on the writing lease, planning it again there so a connection replaced since cannot save other SQL
    // than the user was shown. An `Err` here was refused before anything was sent.
    pub(super) async fn run_batch(
        &self,
        plan: &SavePlan,
        table: &TableRef,
        columns: &[ColumnInfo],
        change_set: &ChangeSet,
        planned_gate: SaveGate,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<RanBatch, CoreError> {
        let session = self.session.clone();
        let cancel = token(cancel);
        let shown = plan.clone();
        let identity = self.identity.clone();
        let table = table.clone();
        let columns = columns.to_vec();
        let change_set = change_set.clone();
        on_runtime(&self.tasks, async move {
            let gated = session.clone();
            let written = session
                .run_cancellable(
                    OperationKind::Save(WriteKind::RowChanges),
                    &cancel,
                    move |lease, options| {
                        let (table, columns, identity, change_set, shown, gated) = (
                            table.clone(),
                            columns.clone(),
                            identity.clone(),
                            change_set.clone(),
                            shown.clone(),
                            gated.clone(),
                        );
                        async move {
                            if save_gate(gated.safe_mode()) != planned_gate {
                                return Ok(Err(safe_mode_changed()));
                            }
                            let plan = plan_save(&*lease.dialect(), &table, &columns, &identity, &change_set)?;
                            if !same_plan(&plan, &shown) {
                                return Ok(Err(CoreError::failed(
                                    "edit.not_as_planned",
                                    "the connection would save other statements than the ones planned",
                                )));
                            }
                            Ok(Ok(lease.write_batch(&plan.batch, options).await?))
                        }
                    },
                )
                .await;
            let written: Result<WriteReport, OperationError> = match written {
                Ok(Err(refused)) => return Err(refused),
                Ok(Ok(report)) => Ok(report),
                Err(error) => Err(error),
            };
            let resolution = resolve_commit(&session, &written).await;
            Ok((written, resolution))
        })
        .await
    }

    // Settles the tracker on what the save left in the database and words the outcome for the app, with the place of
    // the row the save stopped at so the grid can scroll to it.
    pub(super) fn finish_save(
        &self,
        rows: &ResultSet,
        written: Result<WriteReport, OperationError>,
        resolution: Option<Result<CommitResolution, OperationError>>,
        plan: &SavePlan,
        changes: &TrackedChanges,
        snapshot: SaveSnapshot,
    ) -> RowSaveOutcome {
        let read = rows.result_columns();
        let (outcome, error, step) = self.classify(written, resolution);
        let failed = self.failed_row(rows, &read, plan, changes, step);
        let _ = self.tracker().settle_save(&outcome, snapshot);
        if let Some(row) = failed
            && !matches!(outcome, SaveOutcome::Committed { .. })
            && let Ok(key) = self.row_key(rows, &read, row)
        {
            let _ = self.tracker().mark_error_row(key);
        }
        match outcome {
            SaveOutcome::Committed { rows } => RowSaveOutcome::Saved { rows },
            SaveOutcome::RolledBack => RowSaveOutcome::RolledBack {
                error: error
                    .unwrap_or_else(|| CoreError::failed("edit.rolled_back", "the save rolled back"))
                    .into_info(),
                row: failed,
            },
            SaveOutcome::Unknown(_) => RowSaveOutcome::Unknown {
                error: error
                    .unwrap_or_else(|| CoreError::failed("edit.outcome_unknown", "the save outcome is unknown"))
                    .into_info(),
                row: failed,
            },
        }
    }
}

pub(crate) fn save_gate(level: SafeModeLevel) -> SaveGate {
    match level.gate(StatementAccess::Write) {
        WriteGate::Run => SaveGate::Run,
        WriteGate::Confirm => SaveGate::Confirm,
        WriteGate::Refuse => SaveGate::Refuse,
    }
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "edit.safe_mode_changed",
        "the connection's Safe Mode changed after the save was planned",
    )
}

pub(super) fn planned(statement: &Statement) -> PlannedStatement {
    PlannedStatement {
        sql: statement.sql().to_owned(),
        values: statement
            .params()
            .iter()
            .map(|param| shown_value(param.value()))
            .collect(),
    }
}

// A bound value as the user would write it, on one line.
fn shown_value(value: &Value) -> String {
    if let Value::Bytes(bytes) = value
        && bytes.len() > HEAD_BYTES
    {
        return format!("{}… ({} bytes)", hex_head(bytes), bytes.len());
    }
    let Some(text) = value_to_text(value) else {
        return "NULL".to_owned();
    };
    let text = text.replace(['\n', '\r'], " ");
    match value {
        Value::Bool(_)
        | Value::Int(_)
        | Value::UInt(_)
        | Value::WideInt(_)
        | Value::Float32(_)
        | Value::Float64(_)
        | Value::Decimal(_) => text,
        _ => format!("'{}'", text.replace('\'', "''")),
    }
}

// Statement by statement, the same SQL binding the same values. A NaN is the same NaN, which `==` on floats denies.
fn same_plan(left: &SavePlan, right: &SavePlan) -> bool {
    left.batch.steps.len() == right.batch.steps.len()
        && left.batch.steps.iter().zip(&right.batch.steps).all(|(left, right)| {
            let (left, right) = (&left.statement, &right.statement);
            left.sql() == right.sql()
                && left.params().len() == right.params().len()
                && left.params().iter().zip(right.params()).all(|(left, right)| {
                    left.param_type() == right.param_type() && same_value(left.value(), right.value())
                })
        })
}

// Ask the server what became of a commit whose acknowledgement was lost, where the engine left a way to ask.
pub(crate) async fn resolve_commit(
    session: &Session,
    written: &Result<WriteReport, OperationError>,
) -> Option<Result<CommitResolution, OperationError>> {
    let Err(OperationError::Driver(DriverError::CommitOutcomeUnknown { token: Some(token), .. })) = written else {
        return None;
    };
    let token = token.clone();
    let resolved = session
        .run(OperationKind::Metadata, move |lease, options| {
            let token = token.clone();
            async move {
                lease
                    .resolve_commit(&token, options)
                    .await
                    .map_err(OperationError::from)
            }
        })
        .await;
    if let Err(error) = &resolved {
        tracing::warn!(%error, "could not ask the server whether a save landed");
    }
    Some(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_binary_value_is_shown_by_its_first_bytes_and_its_size() {
        assert_eq!(shown_value(&Value::Bytes(vec![0xab; 2])), "'0xabab'");
        assert_eq!(
            shown_value(&Value::Bytes(vec![0xab; 70_000])),
            format!("0x{}… (70000 bytes)", "ab".repeat(HEAD_BYTES))
        );
    }
}
