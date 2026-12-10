use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionState, EditorSessionStatus, LossPhase,
    ReadOnlyRefusal, ResultEvent, ResultSink, RunEnd, RunOptions, RunSummary, SinkFlow, TransactionState, Truncation,
    UserSql,
};
use tokio::sync::Mutex;

use crate::protocol::HanaClient;

pub(crate) struct HanaEditorSession {
    id: EditorSessionId,
    client: Arc<Mutex<HanaClient>>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
}

impl HanaEditorSession {
    pub(crate) fn new(client: HanaClient, read_only: bool) -> Self {
        Self {
            id: EditorSessionId::new(),
            client: Arc::new(Mutex::new(client)),
            status: Arc::new(EditorSessionStatus::new()),
            read_only,
        }
    }
}

#[async_trait]
impl EditorSession for HanaEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }
    fn state(&self) -> EditorSessionState {
        self.status.state()
    }
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        if self.read_only && !reads_only(sql.as_str()) {
            self.status.finish();
            return Ok(RunSummary {
                elapsed: Duration::ZERO,
                end: RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
                transaction_state: TransactionState::Idle,
            });
        }
        let guard = options.cancel.clone().drop_guard();
        let client = self.client.clone();
        let status = self.status.clone();
        let running = tokio::spawn(async move {
            let started = Instant::now();
            let mut sink = sink;
            let result = client
                .lock()
                .await
                .execute(
                    sql.as_str(),
                    options.row_limit.get(),
                    options.deadline.map_or(30, |d| d.as_secs().max(1)),
                    &options.cancel,
                )
                .await;
            let end = match result {
                Ok(envelope) if envelope.has_result_set => {
                    let truncated = envelope.is_truncated;
                    let query = envelope.into_query_result();
                    let retained = query.rows.len() as u64;
                    if sink
                        .accept(ResultEvent::ResultSetStarted {
                            columns: query.columns.clone(),
                        })
                        .await
                        == SinkFlow::Continue
                    {
                        let _ = sink
                            .accept(ResultEvent::Rows(tablepro_core::ResultBatch::from_rows(query.rows)))
                            .await;
                        let _ = sink
                            .accept(ResultEvent::ResultSetFinished {
                                retained,
                                total_rows: (!truncated).then_some(retained),
                                truncation: if truncated {
                                    Truncation::ReadPastLimit
                                } else {
                                    Truncation::Complete
                                },
                            })
                            .await;
                    }
                    RunEnd::Completed
                }
                Ok(envelope) => {
                    let _ = sink
                        .accept(ResultEvent::CommandCompleted {
                            rows_affected: u64::try_from(envelope.rows_affected).ok(),
                        })
                        .await;
                    RunEnd::Completed
                }
                Err(DriverError::Cancelled) => RunEnd::Cancelled,
                Err(error) => RunEnd::Failed(error),
            };
            status.finish();
            Ok(RunSummary {
                elapsed: started.elapsed(),
                end,
                transaction_state: TransactionState::Idle,
            })
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }
    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }
    async fn close(&self) {
        self.client.lock().await.close().await;
        self.status.lose();
    }
}

/// HANA has no read-only session, so the editor itself refuses anything
/// but a single plain read when the connection is read-only.
fn reads_only(sql: &str) -> bool {
    let plan = ScriptPlan::build(sql, SqlGrammar::MsSql, LexicalSettings::default_for(SqlGrammar::MsSql));
    plan.batches().len() <= 1 && statement_access(sql, SqlGrammar::MsSql) == StatementAccess::Read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_reads_pass_the_guard() {
        for read in ["SELECT 1 FROM DUMMY", "WITH c AS (SELECT 1 AS a) SELECT a FROM c"] {
            assert!(reads_only(read), "{read}");
        }
        for write in [
            "DELETE FROM t",
            "DROP TABLE t",
            "UPDATE t SET a = 1",
            "SELECT 1; DELETE FROM t",
            "CALL proc()",
        ] {
            assert!(!reads_only(write), "{write}");
        }
    }
}
