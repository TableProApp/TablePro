use std::sync::Arc;
use std::time::Duration;

use tablepro_core::column::ResultColumn;
use tablepro_core::value::Value;
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ResultBatch, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, RunSummary,
    SinkFlow, TransactionState, Truncation, UnsupportedFeature, UserSql, deadline_elapsed,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::command::{self, Command, Lexed};
use crate::endpoint::EtcdEndpoint;
use crate::keys::text_column;
use crate::wire::{self, DeleteRequest, DeleteResponse, PutRequest, RangeRequest, RangeResponse};

/// Whether the sink took the rows or went away.
enum Flow {
    Continue,
    ConsumerGone,
}

/// One run of an editor tab's text: each command in turn, until one fails
/// or the run is stopped.
pub(crate) struct EtcdEditorRun {
    pub(crate) endpoint: Arc<EtcdEndpoint>,
    pub(crate) read_only: bool,
    pub(crate) statement_timeout: Option<Duration>,
    pub(crate) shutdown: CancellationToken,
}

impl EtcdEditorRun {
    pub(crate) async fn run(
        self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let started = Instant::now();
        let run_deadline = options.deadline.map(|bound| started + bound);
        for lexed in command::split_commands(sql.as_str()) {
            let command = match lexed {
                Lexed::Command(command) => command,
                Lexed::Invalid => {
                    return Ok(summary(
                        started,
                        RunEnd::Failed(DriverError::server("Invalid argument(s)")),
                    ));
                }
            };
            if command::is_streaming(&command) || self.unwired(&command) {
                return Ok(summary(
                    started,
                    RunEnd::Failed(DriverError::Unsupported {
                        feature: UnsupportedFeature::EditorCommand {
                            command: command::static_name(&command),
                        },
                    }),
                ));
            }
            if self.read_only && !command::is_read(&command) {
                return Ok(summary(
                    started,
                    RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
                ));
            }
            let deadline = match (run_deadline, self.statement_timeout) {
                (Some(run), Some(statement)) => Some(run.min(Instant::now() + statement)),
                (run, statement) => run.or_else(|| statement.map(|statement| Instant::now() + statement)),
            };
            let executed = tokio::select! {
                biased;
                executed = self.execute(&command, sink.as_mut(), options.row_limit) => executed,
                () = options.cancel.cancelled() => return Ok(summary(started, RunEnd::Cancelled)),
                () = self.shutdown.cancelled() => return Ok(summary(started, RunEnd::Cancelled)),
                () = deadline_elapsed(deadline) => {
                    return Ok(summary(started, RunEnd::TimedOut { server_cancelled: true }));
                }
            };
            match executed {
                Ok(Flow::Continue) => {}
                Ok(Flow::ConsumerGone) => return Ok(summary(started, RunEnd::Cancelled)),
                Err(error) if is_statement_failure(&error) => return Ok(summary(started, RunEnd::Failed(error))),
                Err(error) => return Err(self.endpoint.explain(error).await),
            }
        }
        Ok(summary(started, RunEnd::Completed))
    }

    /// A command the driver classifies but does not yet translate to a
    /// gateway call.
    fn unwired(&self, command: &Command) -> bool {
        !matches!(command.name.as_str(), "get" | "put" | "del" | "delete")
    }

    async fn execute(
        &self,
        command: &Command,
        sink: &mut dyn ResultSink,
        row_limit: RowLimit,
    ) -> Result<Flow, DriverError> {
        match command.name.as_str() {
            "get" => self.get(command, sink, row_limit).await,
            "put" => self.put(command, sink).await,
            _ => self.delete(command, sink).await,
        }
    }

    async fn get(
        &self,
        command: &Command,
        sink: &mut dyn ResultSink,
        row_limit: RowLimit,
    ) -> Result<Flow, DriverError> {
        let Some(key) = command.tokens.get(1).and_then(|name| crate::key_name::key_bytes(name)) else {
            return Err(DriverError::server("get needs a key"));
        };
        let prefix = command.tokens.iter().any(|token| token == "--prefix");
        let request = if prefix {
            let (key, range_end) = if key.is_empty() {
                wire::all_keys()
            } else {
                (key.clone(), wire::range_end_for_prefix(&key))
            };
            RangeRequest {
                range_end: Some(range_end),
                limit: Some(row_limit.get() as i64),
                ..RangeRequest::single(key)
            }
        } else {
            RangeRequest::single(key)
        };
        let response: RangeResponse = self
            .endpoint
            .client()
            .post(RequestStage::Statement, "kv/range", &request)
            .await?;
        let rows = response
            .kvs
            .into_iter()
            .map(|kv| vec![bytes_cell(kv.key), bytes_cell(kv.value.unwrap_or_default())])
            .collect();
        emit_table(sink, &[text_column("key"), text_column("value")], rows, response.more).await
    }

    async fn put(&self, command: &Command, sink: &mut dyn ResultSink) -> Result<Flow, DriverError> {
        let (Some(key), Some(value)) = (
            command.tokens.get(1).and_then(|name| crate::key_name::key_bytes(name)),
            command.tokens.get(2).map(|value| value.as_bytes().to_vec()),
        ) else {
            return Err(DriverError::server("put needs a key and a value"));
        };
        let request = PutRequest {
            key,
            value,
            lease: flag_value(command, "--lease"),
        };
        let _: serde_json::Value = self
            .endpoint
            .client()
            .post(RequestStage::Statement, "kv/put", &request)
            .await?;
        completed(sink, Some(1)).await
    }

    async fn delete(&self, command: &Command, sink: &mut dyn ResultSink) -> Result<Flow, DriverError> {
        let Some(key) = command.tokens.get(1).and_then(|name| crate::key_name::key_bytes(name)) else {
            return Err(DriverError::server("del needs a key"));
        };
        let prefix = command.tokens.iter().any(|token| token == "--prefix");
        let request = DeleteRequest {
            range_end: prefix.then(|| wire::range_end_for_prefix(&key)),
            key,
        };
        let response: DeleteResponse = self
            .endpoint
            .client()
            .post(RequestStage::Statement, "kv/deleterange", &request)
            .await?;
        let deleted = response.deleted.and_then(|count| count.parse().ok());
        completed(sink, deleted).await
    }
}

/// A refused statement ends the run as `Failed` and the script stops; any
/// other error is the session itself breaking.
fn is_statement_failure(error: &DriverError) -> bool {
    matches!(
        error,
        DriverError::Server(_) | DriverError::Auth { .. } | DriverError::ReadOnly(_) | DriverError::Unsupported { .. }
    )
}

fn flag_value(command: &Command, flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    command
        .tokens
        .iter()
        .find_map(|token| token.strip_prefix(&prefix).map(str::to_owned))
}

async fn emit_table(
    sink: &mut dyn ResultSink,
    columns: &[ResultColumn],
    rows: Vec<Vec<Value>>,
    cut: bool,
) -> Result<Flow, DriverError> {
    let columns = Arc::<[ResultColumn]>::from(columns.to_vec());
    let retained = rows.len() as u64;
    if sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
        return Ok(Flow::ConsumerGone);
    }
    let mut batch = ResultBatch::new(2);
    for row in rows {
        if batch.push_row(row) && sink.accept(ResultEvent::Rows(batch.take())).await == SinkFlow::ConsumerGone {
            return Ok(Flow::ConsumerGone);
        }
    }
    if !batch.is_empty() && sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
        return Ok(Flow::ConsumerGone);
    }
    if cut && sink.accept(ResultEvent::RowLimitReached { retained }).await == SinkFlow::ConsumerGone {
        return Ok(Flow::ConsumerGone);
    }
    let flow = sink
        .accept(ResultEvent::ResultSetFinished {
            retained,
            total_rows: None,
            // etcd's own `limit` stopped the rest on the server.
            truncation: if cut {
                Truncation::ServerStopped
            } else {
                Truncation::Complete
            },
        })
        .await;
    Ok(flow_of(flow))
}

async fn completed(sink: &mut dyn ResultSink, rows_affected: Option<u64>) -> Result<Flow, DriverError> {
    Ok(flow_of(
        sink.accept(ResultEvent::CommandCompleted { rows_affected }).await,
    ))
}

fn flow_of(flow: SinkFlow) -> Flow {
    match flow {
        SinkFlow::Continue => Flow::Continue,
        SinkFlow::ConsumerGone => Flow::ConsumerGone,
    }
}

fn bytes_cell(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}

fn summary(started: Instant, end: RunEnd) -> RunSummary {
    RunSummary {
        elapsed: started.elapsed(),
        end,
        transaction_state: TransactionState::Idle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_flag_is_read_from_the_command() {
        let command = Command {
            name: "put".to_owned(),
            tokens: vec!["put".to_owned(), "k".to_owned(), "v".to_owned(), "--lease=7".to_owned()],
        };
        assert_eq!(flag_value(&command, "--lease").as_deref(), Some("7"));
    }

    #[test]
    fn a_refused_statement_is_told_apart_from_a_broken_session() {
        assert!(is_statement_failure(&DriverError::server("bad")));
        assert!(is_statement_failure(&DriverError::Unsupported {
            feature: UnsupportedFeature::EditorCommand { command: "watch" },
        }));
        assert!(!is_statement_failure(&DriverError::ConnectionLost {
            during: tablepro_core::LossPhase::Statement
        }));
    }
}
