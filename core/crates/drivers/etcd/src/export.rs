//! Every row a read exports, for a key tab's All Rows. etcd has no
//! read-only session, so a command that is not a read is refused before
//! anything is sent. Only `get` is streamed; other reads are not yet
//! wired for export.

use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::value::Value;
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ReadStatement, ResultBatch, ResultEvent, ResultSink, SinkFlow, StreamSummary,
    Truncation, UnsupportedFeature,
};
use tablepro_net::http::RequestStage;

use crate::command::{self, Lexed};
use crate::endpoint::EtcdEndpoint;
use crate::keys::text_column;
use crate::wire::{self, RangeRequest, RangeResponse};

/// How many rows one range page reads for an export.
const EXPORT_STEP: i64 = 10_000;

pub(crate) async fn stream(
    endpoint: &EtcdEndpoint,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
    stage: RequestStage,
) -> Result<StreamSummary, DriverError> {
    let ReadStatement::User(text) = read else {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::Tables,
        });
    };
    let mut gets = Vec::new();
    for lexed in command::split_commands(text.as_str()) {
        let Lexed::Command(cmd) = lexed else {
            return Err(DriverError::server("Invalid argument(s)"));
        };
        if !command::is_read(&cmd) {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
        }
        if cmd.name != "get" {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::EditorCommand {
                    command: command::static_name(&cmd),
                },
            });
        }
        gets.push(cmd);
    }
    let columns = Arc::<[ResultColumn]>::from(vec![text_column("key"), text_column("value")]);
    if sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
        return Err(DriverError::Cancelled);
    }
    let mut rows = 0;
    for cmd in gets {
        rows += export_get(endpoint, &cmd, sink, stage).await?;
    }
    sink.accept(ResultEvent::ResultSetFinished {
        retained: rows,
        total_rows: Some(rows),
        truncation: Truncation::Complete,
    })
    .await;
    Ok(StreamSummary::new(rows))
}

async fn export_get(
    endpoint: &EtcdEndpoint,
    cmd: &command::Command,
    sink: &mut dyn ResultSink,
    stage: RequestStage,
) -> Result<u64, DriverError> {
    let Some(name) = cmd.tokens.get(1) else {
        return Err(DriverError::server("get needs a key"));
    };
    let Some(key) = crate::key_name::key_bytes(name) else {
        return Ok(0);
    };
    let prefix = cmd.tokens.iter().any(|token| token == "--prefix");
    let (mut from, range_end) = match prefix {
        false => (key, None),
        true if key.is_empty() => {
            let (from, end) = wire::all_keys();
            (from, Some(end))
        }
        true => (key.clone(), Some(wire::range_end_for_prefix(&key))),
    };
    let mut emitted = 0;
    loop {
        let request = RangeRequest {
            range_end: range_end.clone(),
            limit: range_end.as_ref().map(|_| EXPORT_STEP),
            ..RangeRequest::single(from.clone())
        };
        let response: RangeResponse = endpoint.client().post(stage, "kv/range", &request).await?;
        let Some(last) = response.kvs.last().map(|kv| kv.key.clone()) else {
            return Ok(emitted);
        };
        let mut batch = ResultBatch::new(2);
        for kv in response.kvs {
            emitted += 1;
            let row = vec![bytes_cell(kv.key), bytes_cell(kv.value.unwrap_or_default())];
            if batch.push_row(row) && sink.accept(ResultEvent::Rows(batch.take())).await == SinkFlow::ConsumerGone {
                return Err(DriverError::Cancelled);
            }
        }
        if !batch.is_empty() && sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
            return Err(DriverError::Cancelled);
        }
        if range_end.is_none() || !response.more {
            return Ok(emitted);
        }
        from = wire::next_key(&last);
    }
}

fn bytes_cell(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}
