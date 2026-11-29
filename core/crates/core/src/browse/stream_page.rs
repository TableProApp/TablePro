use std::sync::Arc;

use async_trait::async_trait;

use crate::call_options::CallOptions;
use crate::column::{ColumnInfo, ResultColumn};
use crate::connection::Connection;
use crate::document::{json_cells, speaks_shell};
use crate::error::DriverError;
use crate::meta::PagePosition;
use crate::query_result::{QueryResult, send_query_result};
use crate::result_batch::ResultBatch;
use crate::result_event::{ResultEvent, Truncation};
use crate::result_sink::{ResultSink, SinkFlow};
use crate::row_limit::RowLimit;

use super::declared_precision::declared_columns;
use super::read_page::{CtidStart, CtidWalk, ctid_start};
use super::{BrowseSqlError, PageLayout, PageRequest, PagingMode, build_page, paging_mode, read_page};

/// What a streamed page says beside its rows.
#[derive(Debug, Clone)]
pub struct StreamedPage {
    pub layout: PageLayout,
    pub mode: PagingMode,
    /// Where the next page resumes, on an engine that pages on the server.
    pub next: Option<PagePosition>,
}

/// `read_page` for a reader whose sink bounds what it keeps (ADR 0096): each batch reaches `sink` as the driver
/// decodes it, all as one result set that finishes `ReadPastLimit` when rows follow the page. A forward read from the
/// first row or an offset streams; a page the server pages, or one read backward, is read whole and then sent, since
/// its order or its next position is known only at its end.
pub async fn stream_page<E>(
    connection: &dyn Connection,
    request: &PageRequest<'_>,
    options: &CallOptions,
    sink: Box<dyn ResultSink>,
) -> Result<StreamedPage, E>
where
    E: From<BrowseSqlError> + From<DriverError>,
{
    let dialect = connection.dialect();
    let mode = paging_mode(dialect.table_paging(), request.identity, request.sort);
    let forward = matches!(request.position, PagePosition::First | PagePosition::Offset(_));
    if mode == PagingMode::ServerPaging || !forward {
        return send_whole::<E>(connection, request, options, sink).await;
    }
    let layout = build_page(&*dialect, request)?.layout;
    let mut page = PageSink::new(sink, request, layout.width(), speaks_shell(&*dialect));
    let start = match mode {
        PagingMode::CtidWindow => ctid_start(request.position, request.identity)?,
        PagingMode::Keyset | PagingMode::Offset | PagingMode::ServerPaging => None,
    };
    let read = match start {
        Some(start) => walk::<E>(connection, request, start, options, &mut page).await,
        None => stream_query::<E>(connection, request, request.position, request.limit, options, &mut page).await,
    };
    read?;
    page.finish().await?;
    Ok(StreamedPage {
        layout,
        mode,
        next: None,
    })
}

async fn send_whole<E>(
    connection: &dyn Connection,
    request: &PageRequest<'_>,
    options: &CallOptions,
    mut sink: Box<dyn ResultSink>,
) -> Result<StreamedPage, E>
where
    E: From<BrowseSqlError> + From<DriverError>,
{
    let read = read_page::<E>(connection, request, options).await?;
    // An engine that pages on the server hands back where more rows start, which the next page resumes from.
    let more = read.result.truncated || (read.mode == PagingMode::ServerPaging && read.next.is_some());
    send_query_result(read.result.truncated(more), &mut *sink).await?;
    Ok(StreamedPage {
        layout: read.layout,
        mode: read.mode,
        next: read.next.filter(|next| matches!(next, PagePosition::Resume(_))),
    })
}

async fn stream_query<E>(
    connection: &dyn Connection,
    request: &PageRequest<'_>,
    position: &PagePosition,
    limit: u64,
    options: &CallOptions,
    page: &mut PageSink,
) -> Result<(), E>
where
    E: From<BrowseSqlError> + From<DriverError>,
{
    let spec = build_page(
        &*connection.dialect(),
        &PageRequest {
            position,
            limit,
            ..*request
        },
    )?;
    let row_limit = RowLimit::new(limit).unwrap_or(RowLimit::EDITOR_DEFAULT);
    let read = connection
        .stream_bound(&spec.statement, row_limit, page, options.clone())
        .await;
    match (read, page.shape.take()) {
        (_, Some(error)) => Err(error.into()),
        (read, None) => Ok(read?),
    }
}

// As `read_page` walks the heap of a keyless PostgreSQL table, with every window's rows in the one set.
async fn walk<E>(
    connection: &dyn Connection,
    request: &PageRequest<'_>,
    start: CtidStart,
    options: &CallOptions,
    page: &mut PageSink,
) -> Result<(), E>
where
    E: From<BrowseSqlError> + From<DriverError>,
{
    let estimate = connection.table_estimate(request.table, options.clone()).await?;
    let mut walk = CtidWalk::new(start, &estimate, request.limit);
    loop {
        let wanted = request.limit.saturating_sub(page.rows).max(1);
        let position = PagePosition::CtidWindow(walk.window());
        page.window_rows = 0;
        stream_query::<E>(connection, request, &position, wanted, options, page).await?;
        if page.window_rows >= wanted || !walk.advance() {
            return Ok(());
        }
    }
}

// Applies to a streamed page what `read_page` applies to a whole one: the shape check, the catalogue's declared
// precision and a document engine's JSON cells. Its own end goes out once, after every window of a walk.
struct PageSink {
    inner: Box<dyn ResultSink>,
    catalog: Arc<[ColumnInfo]>,
    width: usize,
    document: bool,
    columns: Option<Arc<[ResultColumn]>>,
    rows: u64,
    window_rows: u64,
    truncation: Truncation,
    shape: Option<BrowseSqlError>,
}

impl PageSink {
    fn new(inner: Box<dyn ResultSink>, request: &PageRequest<'_>, width: usize, document: bool) -> Self {
        Self {
            inner,
            catalog: request.columns.into(),
            width,
            document,
            columns: None,
            rows: 0,
            window_rows: 0,
            truncation: Truncation::Complete,
            shape: None,
        }
    }

    fn declared(&self, columns: Arc<[ResultColumn]>) -> Arc<[ResultColumn]> {
        declared_columns(&columns, &self.catalog).unwrap_or(columns)
    }

    fn cells(&self, batch: ResultBatch) -> ResultBatch {
        let Some(columns) = self.columns.clone().filter(|_| self.document) else {
            return batch;
        };
        let width = batch.width();
        let result = json_cells(QueryResult::new(columns, batch.into_rows()), &self.catalog);
        ResultBatch::with_rows(width, result.rows)
    }

    async fn finish(&mut self) -> Result<(), DriverError> {
        if self.columns.is_none() {
            return Ok(());
        }
        let flow = self
            .inner
            .accept(ResultEvent::ResultSetFinished {
                retained: self.rows,
                total_rows: None,
                truncation: self.truncation,
            })
            .await;
        match flow {
            SinkFlow::Continue => Ok(()),
            SinkFlow::ConsumerGone => Err(DriverError::Cancelled),
        }
    }
}

#[async_trait]
impl ResultSink for PageSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let event = match event {
            ResultEvent::ResultSetStarted { .. } if self.columns.is_some() => return SinkFlow::Continue,
            ResultEvent::ResultSetStarted { columns } if columns.len() != self.width => {
                self.shape = Some(BrowseSqlError::ShapeMismatch {
                    expected: self.width,
                    found: columns.len(),
                });
                return SinkFlow::ConsumerGone;
            }
            ResultEvent::ResultSetStarted { columns } => {
                let columns = self.declared(columns);
                self.columns = Some(columns.clone());
                ResultEvent::ResultSetStarted { columns }
            }
            ResultEvent::ColumnsResolved { columns, .. } => {
                let columns = self.declared(columns);
                self.columns = Some(columns.clone());
                ResultEvent::ColumnsResolved { set_index: 0, columns }
            }
            ResultEvent::Rows(batch) => {
                self.rows += batch.len() as u64;
                self.window_rows += batch.len() as u64;
                ResultEvent::Rows(self.cells(batch))
            }
            ResultEvent::ResultSetFinished { truncation, .. } => {
                self.truncation = truncation;
                return SinkFlow::Continue;
            }
            other => other,
        };
        self.inner.accept(event).await
    }
}
