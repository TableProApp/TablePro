use std::sync::Arc;

use tablepro_core::ddl::{
    BuildDdlError, CatalogBatchError, CatalogBatchOp, DdlDialect, DdlOperation, DdlPlan, landed_operations,
    plan_catalog_batch,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;
use tablepro_core::statement::SqlBuildError;
use tablepro_core::{CommitResolution, CommitToken, DriverError, ErrorCategory, WriteKind, WriteReport};
use tablepro_session::{OperationError, OperationKind, Session};
use tokio_util::sync::CancellationToken;

use super::PendingContainerDrop;
use super::workspace_handle::{HistoryEntry, record, resolve_commit};

/// Plan a schema change with the dialect of the connection that runs
/// it, and run the plan as one write. The statements come back whether
/// or not the write went through, for the history. `operation` is what
/// a connection with no DDL dialect refuses.
pub(crate) async fn run_schema_plan<P>(
    session: Arc<Session>,
    table: TableRef,
    operation: DdlOperation,
    cancel: &CancellationToken,
    plan: P,
) -> Result<(Vec<String>, Result<WriteReport, OperationError>), OperationError>
where
    P: Fn(&dyn DdlDialect, &TableRef) -> Result<DdlPlan, BuildDdlError> + Send + Sync,
{
    run_plan(
        &session,
        WriteKind::SchemaChanges,
        table,
        cancel,
        move |dialect, table| match dialect.ddl() {
            Some(ddl) => plan(ddl, table),
            None => Err(BuildDdlError::Unsupported(operation)),
        },
    )
    .await
}

/// A table emptied or dropped, or a schema or database created or
/// dropped.
pub(crate) struct CatalogChange {
    /// What the session runs the write as. The batch is wrapped as the
    /// plan's own kind says.
    pub kind: WriteKind,
    /// What the batch names: the table, or a schema or database as a
    /// schema with no table.
    pub target: TableRef,
    pub history: HistoryEntry,
}

/// Run a catalog change planned with the dialect of the connection that
/// runs it, ask the server about a commit whose answer was lost, and
/// record it in the history however it went, as a save is.
pub(crate) async fn run_catalog_change<P>(
    session: Arc<Session>,
    change: CatalogChange,
    cancel: &CancellationToken,
    plan: P,
) -> Result<(), OperationError>
where
    P: Fn(&dyn SqlDialect, &TableRef) -> Result<DdlPlan, BuildDdlError> + Send + Sync,
{
    let (written, resolution) = write_catalog_change(&session, change, cancel, plan).await;
    landed(written, resolution)
}

/// Run a schema's or a database's drop on its own, with the outcome a batch
/// has: Save has to tell a drop that failed from one that may have landed.
pub(super) async fn run_container_drop(
    session: Arc<Session>,
    drop: PendingContainerDrop,
    history: HistoryEntry,
    cancel: &CancellationToken,
) -> CatalogBatchOutcome {
    let change = CatalogChange {
        kind: drop.write_kind(),
        target: database_target(drop.name()),
        history,
    };
    let (written, resolution) =
        write_catalog_change(&session, change, cancel, move |dialect, _| drop.plan(dialect)).await;
    classify_batch_outcome(written, resolution, &[])
}

/// What a write came to, and the server's answer about a commit whose
/// acknowledgement was lost.
type Written = (
    Result<WriteReport, OperationError>,
    Option<Result<CommitResolution, OperationError>>,
);

async fn write_catalog_change<P>(
    session: &Session,
    change: CatalogChange,
    cancel: &CancellationToken,
    plan: P,
) -> Written
where
    P: Fn(&dyn SqlDialect, &TableRef) -> Result<DdlPlan, BuildDdlError> + Send + Sync,
{
    let CatalogChange { kind, target, history } = change;
    let (statements, written) = run_plan(session, kind, target, cancel, plan)
        .await
        .unwrap_or_else(|error| (Vec::new(), Err(error)));
    let resolution = resolve_commit(session, &written).await;
    record(history, statements, &written, resolution.as_ref()).await;
    (written, resolution)
}

/// Outcome of running what waited for Save.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CatalogBatchOutcome {
    Done,
    Failed(OperationError),
    Unknown { landed: u32, error: OperationError },
}

/// Plan, run, resolve, and record the waiting table changes as one write batch.
pub(crate) async fn run_catalog_batch(
    session: Arc<Session>,
    ops: Vec<CatalogBatchOp>,
    history: HistoryEntry,
    cancel: &CancellationToken,
) -> (Vec<String>, CatalogBatchOutcome) {
    if ops.is_empty() {
        return (Vec::new(), CatalogBatchOutcome::Done);
    }
    let planned = session
        .run_cancellable(
            OperationKind::Save(WriteKind::SchemaChanges),
            cancel,
            move |lease, options| {
                let ops = ops.clone();
                let dialect = lease.dialect();
                let batch = plan_catalog_batch(&ops, &*dialect).map_err(batch_error);
                async move {
                    let (_, _, plan) = batch?;
                    let statements = plan.statements();
                    let sizes = plan.sizes();
                    let written = lease.write_batch(&plan.into_write_batch(), options).await;
                    Ok((statements, sizes, written.map_err(OperationError::from)))
                }
            },
        )
        .await;
    let (statements, sizes, written) = match planned {
        Ok(result) => result,
        Err(error) => (Vec::new(), Vec::new(), Err(error)),
    };
    let resolution = resolve_commit(&session, &written).await;
    record(history, statements.clone(), &written, resolution.as_ref()).await;
    let outcome = classify_batch_outcome(written, resolution, &sizes);
    if !matches!(outcome, CatalogBatchOutcome::Failed(_)) {
        session.invalidate_columns();
    }
    (statements, outcome)
}

fn batch_error(error: CatalogBatchError) -> OperationError {
    match error {
        CatalogBatchError::Build(error) => OperationError::from(SqlBuildError::from(error)),
        // SqlBuildError has no batch-refusal arm yet; carry the message directly.
        other => OperationError::Driver(DriverError::server(other.to_string())),
    }
}

fn classify_batch_outcome(
    written: Result<WriteReport, OperationError>,
    resolution: Option<Result<CommitResolution, OperationError>>,
    sizes: &[usize],
) -> CatalogBatchOutcome {
    let error = match written {
        Ok(_) => return CatalogBatchOutcome::Done,
        Err(error) => error,
    };
    match &error {
        OperationError::Driver(DriverError::CommitOutcomeUnknown { token, .. }) => {
            // ClickHouse has no transaction: confirmed statements landed even if the rest did not.
            let confirmed = match token {
                Some(CommitToken::ClickHouseQuery { first_unconfirmed, .. }) => *first_unconfirmed,
                _ => 0,
            };
            match resolution {
                Some(Ok(CommitResolution::Applied)) => CatalogBatchOutcome::Done,
                Some(Ok(CommitResolution::NotApplied)) if confirmed == 0 => CatalogBatchOutcome::Failed(error),
                _ => CatalogBatchOutcome::Unknown {
                    landed: landed_operations(sizes, confirmed),
                    error,
                },
            }
        }
        OperationError::Driver(DriverError::PartiallyApplied { applied, .. }) => CatalogBatchOutcome::Unknown {
            landed: landed_operations(sizes, *applied),
            error,
        },
        OperationError::Driver(driver)
            if matches!(
                driver.category(),
                ErrorCategory::Interrupted | ErrorCategory::Timeout | ErrorCategory::ConnectionLost
            ) =>
        {
            CatalogBatchOutcome::Unknown { landed: 0, error }
        }
        OperationError::Cancelled | OperationError::Panicked(_) | OperationError::Closed => {
            CatalogBatchOutcome::Unknown { landed: 0, error }
        }
        _ => CatalogBatchOutcome::Failed(error),
    }
}

/// A schema or a database names no table, so its batch names it as a schema.
pub(crate) fn database_target(database: &str) -> TableRef {
    TableRef::new(Some(database.to_owned()), "")
}

fn landed(
    written: Result<WriteReport, OperationError>,
    resolution: Option<Result<CommitResolution, OperationError>>,
) -> Result<(), OperationError> {
    match (written, resolution) {
        (Ok(_), _) | (Err(_), Some(Ok(CommitResolution::Applied))) => Ok(()),
        (Err(error), _) => Err(error),
    }
}

async fn run_plan<P>(
    session: &Session,
    kind: WriteKind,
    target: TableRef,
    cancel: &CancellationToken,
    plan: P,
) -> Result<(Vec<String>, Result<WriteReport, OperationError>), OperationError>
where
    P: Fn(&dyn SqlDialect, &TableRef) -> Result<DdlPlan, BuildDdlError> + Send + Sync,
{
    session
        .run_cancellable(OperationKind::Save(kind), cancel, move |lease, options| {
            let target = target.clone();
            let dialect = lease.dialect();
            let planned = plan(&*dialect, &target).map_err(SqlBuildError::from);
            async move {
                let plan = planned?;
                let statements: Vec<String> = plan.sql().into_iter().map(str::to_owned).collect();
                let written = lease.write_batch(&plan.into_write_batch(target), options).await;
                Ok((statements, written.map_err(OperationError::from)))
            }
        })
        .await
}

#[cfg(test)]
mod tests {
    use tablepro_core::ddl::DropDatabaseOptions;
    use tablepro_core::{CommitToken, DriverError, LossPhase};

    use super::*;

    fn postgres() -> tablepro_driver_postgres::PgDialect {
        tablepro_driver_postgres::PgDialect::new(&tablepro_core::ServerInfo::new("PostgreSQL", "18.0", 18, 0, 0))
    }

    #[test]
    fn a_database_batch_runs_outside_a_transaction_and_names_the_database() {
        let plan = tablepro_core::ddl::plan_drop_database(&postgres(), "shop", &DropDatabaseOptions::default())
            .expect("PostgreSQL drops a database");

        let batch = plan.into_write_batch(database_target("shop"));

        assert_eq!(batch.kind, WriteKind::DatabaseChanges);
        assert_eq!(batch.table, TableRef::new(Some("shop".to_owned()), ""));
    }

    #[test]
    fn a_lost_commit_the_server_applied_landed() {
        let lost = || {
            Err(OperationError::from(DriverError::CommitOutcomeUnknown {
                token: Some(CommitToken::PostgresXid {
                    xid: 4,
                    legacy_txid: false,
                }),
                source: Box::new(DriverError::ConnectionLost {
                    during: LossPhase::Commit,
                }),
            }))
        };

        assert_eq!(landed(lost(), Some(Ok(CommitResolution::Applied))), Ok(()));
        assert!(landed(lost(), Some(Ok(CommitResolution::NotApplied))).is_err());
        assert!(landed(lost(), None).is_err());
        assert_eq!(landed(Ok(WriteReport::new(vec![None])), None), Ok(()));
    }

    #[test]
    fn batch_outcome_matches_ffi_resolution_and_partial_apply_rules() {
        let report = WriteReport::new(vec![None]);
        assert_eq!(
            classify_batch_outcome(Ok(report), None, &[1, 1]),
            CatalogBatchOutcome::Done
        );

        let partial = |applied| {
            Err(OperationError::Driver(DriverError::PartiallyApplied {
                applied,
                statement_index: applied,
                failed_outcome: tablepro_core::StatementOutcome::Failed,
                source: Box::new(DriverError::Cancelled),
            }))
        };
        assert!(matches!(
            classify_batch_outcome(partial(2), None, &[1, 2, 1]),
            CatalogBatchOutcome::Unknown { landed: 1, .. }
        ));
        assert!(matches!(
            classify_batch_outcome(partial(3), None, &[1, 2, 1]),
            CatalogBatchOutcome::Unknown { landed: 2, .. }
        ));

        let unknown_commit = || {
            Err(OperationError::Driver(DriverError::CommitOutcomeUnknown {
                token: Some(CommitToken::PostgresXid {
                    xid: 4,
                    legacy_txid: false,
                }),
                source: Box::new(DriverError::ConnectionLost {
                    during: LossPhase::Commit,
                }),
            }))
        };
        assert_eq!(
            classify_batch_outcome(unknown_commit(), Some(Ok(CommitResolution::Applied)), &[1, 1]),
            CatalogBatchOutcome::Done
        );
        assert!(matches!(
            classify_batch_outcome(unknown_commit(), Some(Ok(CommitResolution::NotApplied)), &[1, 1]),
            CatalogBatchOutcome::Failed(_)
        ));
        assert!(matches!(
            classify_batch_outcome(unknown_commit(), Some(Ok(CommitResolution::PartiallyApplied)), &[1, 1]),
            CatalogBatchOutcome::Unknown { landed: 0, .. }
        ));

        let clickhouse_lost = || {
            Err(OperationError::Driver(DriverError::CommitOutcomeUnknown {
                token: Some(CommitToken::ClickHouseQuery {
                    query_ids: vec![uuid::Uuid::nil(); 3],
                    first_unconfirmed: 1,
                    table: TableRef::new(Some("shop".to_owned()), "orders"),
                }),
                source: Box::new(DriverError::Cancelled),
            }))
        };
        assert!(matches!(
            classify_batch_outcome(clickhouse_lost(), Some(Ok(CommitResolution::NotApplied)), &[1, 1, 1]),
            CatalogBatchOutcome::Unknown { landed: 1, .. }
        ));
        assert!(matches!(
            classify_batch_outcome(
                clickhouse_lost(),
                Some(Ok(CommitResolution::PartiallyApplied)),
                &[1, 1, 1]
            ),
            CatalogBatchOutcome::Unknown { landed: 1, .. }
        ));
        assert_eq!(
            classify_batch_outcome(clickhouse_lost(), Some(Ok(CommitResolution::Applied)), &[1, 1, 1]),
            CatalogBatchOutcome::Done
        );

        assert!(matches!(
            classify_batch_outcome(Err(OperationError::Cancelled), None, &[1]),
            CatalogBatchOutcome::Unknown { landed: 0, .. }
        ));
        let rolled_back = Err(OperationError::Driver(DriverError::RolledBack {
            statement_index: 0,
            source: Box::new(DriverError::server("refused")),
        }));
        assert!(matches!(
            classify_batch_outcome(rolled_back, None, &[1]),
            CatalogBatchOutcome::Failed(_)
        ));
    }
}
