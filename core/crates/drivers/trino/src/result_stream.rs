//! Driving a Trino query from its first answer to its last: announce the
//! columns, decode each batch of rows, follow `nextUri`, and apply the
//! row limit a read keeps.

use std::collections::VecDeque;
use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, ReadEmitter, ReadStatement, ResultSink, StreamSummary, Value};
use tablepro_net::http::RequestStage;

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::errors::query_error;
use crate::protocol::QueryResults;
use crate::value_decode::{decode_cell, result_column};

/// What the query yields next.
pub(crate) enum ReadEvent {
    Columns(Arc<[ResultColumn]>),
    Row(Vec<Value>),
    End,
}

/// One running query: the state lives here, not in the future reading it,
/// so a stop can be raced against the next poll.
pub(crate) struct QueryCycle<'a> {
    client: &'a TrinoClient,
    stop: &'a TrinoStop,
    dialect: &'a dyn SqlDialect,
    columns_to_emit: Option<Arc<[ResultColumn]>>,
    types: Option<Vec<String>>,
    rows: VecDeque<Vec<serde_json::Value>>,
    next_uri: Option<String>,
    had_result_set: bool,
    update_count: Option<i64>,
}

impl<'a> QueryCycle<'a> {
    pub(crate) fn new(
        client: &'a TrinoClient,
        stop: &'a TrinoStop,
        dialect: &'a dyn SqlDialect,
        first: QueryResults,
    ) -> Result<Self, DriverError> {
        let mut cycle = Self {
            client,
            stop,
            dialect,
            columns_to_emit: None,
            types: None,
            rows: VecDeque::new(),
            next_uri: None,
            had_result_set: false,
            update_count: None,
        };
        cycle.ingest(first)?;
        Ok(cycle)
    }

    fn ingest(&mut self, answer: QueryResults) -> Result<(), DriverError> {
        if let Some(error) = &answer.error {
            return Err(query_error(error));
        }
        if self.types.is_none()
            && let Some(columns) = answer.columns
        {
            self.had_result_set = true;
            let (names, types): (Vec<ResultColumn>, Vec<String>) = columns
                .into_iter()
                .map(|column| {
                    (
                        result_column(self.dialect, &column.name, &column.type_name),
                        column.type_name,
                    )
                })
                .unzip();
            self.columns_to_emit = Some(names.into());
            self.types = Some(types);
        }
        if let Some(data) = answer.data {
            self.rows.extend(data);
        }
        if let Some(count) = answer.update_count {
            self.update_count = Some(count);
        }
        self.next_uri = answer.next_uri;
        // The DELETE that stops the query targets the URI the next poll
        // would follow.
        self.stop.track(self.next_uri.clone());
        Ok(())
    }

    pub(crate) async fn next_event(&mut self) -> Result<ReadEvent, DriverError> {
        loop {
            if let Some(columns) = self.columns_to_emit.take() {
                return Ok(ReadEvent::Columns(columns));
            }
            if let Some(raw) = self.rows.pop_front() {
                return Ok(ReadEvent::Row(self.decode(raw)));
            }
            match self.next_uri.clone() {
                None => return Ok(ReadEvent::End),
                Some(uri) => {
                    let answer = self.client.advance(&uri, RequestStage::Statement).await?;
                    self.ingest(answer)?;
                }
            }
        }
    }

    fn decode(&self, raw: Vec<serde_json::Value>) -> Vec<Value> {
        let types = self.types.as_deref().unwrap_or(&[]);
        raw.into_iter()
            .enumerate()
            .map(|(index, cell)| {
                let type_name = types.get(index).map(String::as_str).unwrap_or("varchar");
                decode_cell(type_name, &cell)
            })
            .collect()
    }

    pub(crate) fn had_result_set(&self) -> bool {
        self.had_result_set
    }

    pub(crate) fn written_rows(&self) -> Option<u64> {
        self.update_count
            .and_then(|count| u64::try_from(count).ok())
            .filter(|rows| *rows > 0)
    }
}

/// The SQL of a generated read, or the text of one the user typed.
fn read_sql(read: &ReadStatement) -> &str {
    match read {
        ReadStatement::Generated(statement) => statement.sql(),
        ReadStatement::User(user) => user.as_str(),
    }
}

/// Submit `sql` and return its running query.
pub(crate) async fn start<'a>(
    client: &'a TrinoClient,
    stop: &'a TrinoStop,
    dialect: &'a dyn SqlDialect,
    sql: &str,
    stage: RequestStage,
) -> Result<QueryCycle<'a>, DriverError> {
    let first = client.start(sql, stage).await?;
    QueryCycle::new(client, stop, dialect, first)
}

/// Read a generated statement into `sink`, one batch at a time, keeping
/// at most `limit` rows. The row past the limit is read, then dropped, so
/// the truncation is known.
pub(crate) async fn stream_bound(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &dyn SqlDialect,
    statement: &Statement,
    limit: u64,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    let mut cycle = start(client, stop, dialect, statement.sql(), RequestStage::Statement).await?;
    let mut emitter = ReadEmitter::new(sink);
    let more = loop {
        match cycle.next_event().await? {
            ReadEvent::Columns(columns) => emitter.start(columns).await?,
            ReadEvent::Row(_) if emitter.rows() >= limit => break true,
            ReadEvent::Row(row) => emitter.row(row).await?,
            ReadEvent::End => break false,
        }
    };
    emitter.finish_with(more).await
}

/// Count the rows a generated count statement returns.
pub(crate) async fn count(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &dyn SqlDialect,
    statement: &Statement,
) -> Result<u64, DriverError> {
    let mut cycle = start(client, stop, dialect, statement.sql(), RequestStage::Statement).await?;
    loop {
        match cycle.next_event().await? {
            ReadEvent::Columns(_) => {}
            ReadEvent::Row(row) => {
                let value = row
                    .first()
                    .ok_or_else(|| DriverError::Protocol("the count returned no column".to_owned()))?;
                return value
                    .as_exact_u64()
                    .ok_or_else(|| DriverError::Protocol(format!("the count returned {value:?}")));
            }
            ReadEvent::End => return Err(DriverError::Protocol("the count returned no row".to_owned())),
        }
    }
}

/// Stream every row of a read into `sink`, with no row limit.
pub(crate) async fn stream_read(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &dyn SqlDialect,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
) -> Result<StreamSummary, DriverError> {
    let mut cycle = start(client, stop, dialect, read_sql(read), RequestStage::Statement).await?;
    let mut emitter = ReadEmitter::new(sink);
    loop {
        match cycle.next_event().await? {
            ReadEvent::Columns(columns) => emitter.start(columns).await?,
            ReadEvent::Row(row) => emitter.row(row).await?,
            ReadEvent::End => {
                let rows = emitter.rows();
                emitter.finish_with(false).await?;
                return Ok(StreamSummary::new(rows));
            }
        }
    }
}

/// Every row of a read the driver's own catalogue makes, with no limit:
/// an `information_schema` read is bounded by what it selects.
pub(crate) async fn collect_rows(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &dyn SqlDialect,
    sql: &str,
    stage: RequestStage,
) -> Result<Vec<Vec<Value>>, DriverError> {
    let mut cycle = start(client, stop, dialect, sql, stage).await?;
    let mut rows = Vec::new();
    loop {
        match cycle.next_event().await? {
            ReadEvent::Columns(_) => {}
            ReadEvent::Row(row) => rows.push(row),
            ReadEvent::End => return Ok(rows),
        }
    }
}

/// Run a statement whose rows nobody reads to its end, giving back the
/// row count the coordinator reported for it.
pub(crate) async fn drain(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &dyn SqlDialect,
    sql: &str,
    stage: RequestStage,
) -> Result<Option<u64>, DriverError> {
    let mut cycle = start(client, stop, dialect, sql, stage).await?;
    while !matches!(cycle.next_event().await?, ReadEvent::End) {}
    Ok(cycle.written_rows())
}
