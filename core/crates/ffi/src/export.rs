use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::browse::{DeclaredPrecisionSink, ExportFields, ExportRequest, SortKey, build_export};
use tablepro_core::column::{ColumnKind, ColumnType, ResultColumn};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::edit::parse_filter_text;
use tablepro_core::export::{
    CsvDecimal, CsvDelimiter, CsvEncoder, CsvLineBreak, CsvOptions, CsvQuote, EncodeError, HtmlEncoder,
    JsonArrayEncoder, JsonLinesEncoder, MarkdownEncoder, RenderError, RowEncoder, SqlInsertEncoder, XLSX_MAX_DATA_ROWS,
    XlsxSheetWriter, XmlEncoder,
};
use tablepro_core::filter::FilterSet;
use tablepro_core::meta::{RowIdentity, TableRef};
use tablepro_core::sql_syntax::{SqlGrammar, same_name};
use tablepro_core::value::{JsonText, OtherValue, UndecodableReason, UndecodedValue};
use tablepro_core::{ColumnInfo, ReadStatement, ResultBatch, ResultEvent, ResultSink, SinkFlow, Truncation, Value};
use tablepro_session::OperationKind;
use tablepro_session::runtime::Tasks;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::CoreError;
use crate::filter::{TableFilterArg, filter_set};
use crate::results::{ResultSet, ValueKind};
use crate::runtime::on_runtime;
use crate::session::{ColumnSort, DatabaseSession, sort_keys};

// Written a chunk at a time, so neither a row nor the whole result is one write.
const CHUNK_BYTES: usize = 64 * 1024;
// Held rows encoded between two looks at the cancel.
const ROWS_PER_BATCH: u64 = 1_024;

// The rows an export has written so far, which the app reads while it runs.
#[derive(Debug, Default, uniffi::Object)]
pub struct ExportProgress(AtomicU64);

#[uniffi::export]
impl ExportProgress {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn rows(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

impl ExportProgress {
    fn add(&self, rows: u64) {
        self.0.fetch_add(rows, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ExportFormatTag {
    Csv,
    Json,
    JsonLines,
    Excel,
    Markdown,
    Html,
    Xml,
    SqlInsert,
}

// Named apart from the import's `CsvDelimiterTag`, since UniFFI puts every type in one namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CsvExportDelimiter {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CsvExportQuote {
    Always,
    IfNeeded,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CsvExportLineBreak {
    Lf,
    CrLf,
    Cr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CsvExportDecimal {
    Period,
    Comma,
}

// A CSV file's options as the user chose them; no options means the core's defaults.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CsvExportOptions {
    pub null_to_empty: bool,
    pub line_break_to_space: bool,
    pub header_row: bool,
    pub sanitize_formulas: bool,
    pub delimiter: CsvExportDelimiter,
    pub quote: CsvExportQuote,
    pub line_break: CsvExportLineBreak,
    pub decimal: CsvExportDecimal,
}

impl Default for CsvExportOptions {
    fn default() -> Self {
        CsvOptions::default().into()
    }
}

impl From<CsvExportOptions> for CsvOptions {
    fn from(options: CsvExportOptions) -> Self {
        Self {
            null_to_empty: options.null_to_empty,
            line_break_to_space: options.line_break_to_space,
            header_row: options.header_row,
            sanitize_formulas: options.sanitize_formulas,
            delimiter: match options.delimiter {
                CsvExportDelimiter::Comma => CsvDelimiter::Comma,
                CsvExportDelimiter::Semicolon => CsvDelimiter::Semicolon,
                CsvExportDelimiter::Tab => CsvDelimiter::Tab,
                CsvExportDelimiter::Pipe => CsvDelimiter::Pipe,
            },
            quote: match options.quote {
                CsvExportQuote::Always => CsvQuote::Always,
                CsvExportQuote::IfNeeded => CsvQuote::IfNeeded,
                CsvExportQuote::Never => CsvQuote::Never,
            },
            line_break: match options.line_break {
                CsvExportLineBreak::Lf => CsvLineBreak::Lf,
                CsvExportLineBreak::CrLf => CsvLineBreak::CrLf,
                CsvExportLineBreak::Cr => CsvLineBreak::Cr,
            },
            decimal: match options.decimal {
                CsvExportDecimal::Period => CsvDecimal::Period,
                CsvExportDecimal::Comma => CsvDecimal::Comma,
            },
        }
    }
}

impl From<CsvOptions> for CsvExportOptions {
    fn from(options: CsvOptions) -> Self {
        Self {
            null_to_empty: options.null_to_empty,
            line_break_to_space: options.line_break_to_space,
            header_row: options.header_row,
            sanitize_formulas: options.sanitize_formulas,
            delimiter: match options.delimiter {
                CsvDelimiter::Comma => CsvExportDelimiter::Comma,
                CsvDelimiter::Semicolon => CsvExportDelimiter::Semicolon,
                CsvDelimiter::Tab => CsvExportDelimiter::Tab,
                CsvDelimiter::Pipe => CsvExportDelimiter::Pipe,
            },
            quote: match options.quote {
                CsvQuote::Always => CsvExportQuote::Always,
                CsvQuote::IfNeeded => CsvExportQuote::IfNeeded,
                CsvQuote::Never => CsvExportQuote::Never,
            },
            line_break: match options.line_break {
                CsvLineBreak::Lf => CsvExportLineBreak::Lf,
                CsvLineBreak::CrLf => CsvExportLineBreak::CrLf,
                CsvLineBreak::Cr => CsvExportLineBreak::Cr,
            },
            decimal: match options.decimal {
                CsvDecimal::Period => CsvExportDecimal::Period,
                CsvDecimal::Comma => CsvExportDecimal::Comma,
            },
        }
    }
}

#[uniffi::export]
impl DatabaseSession {
    // Only the first `visible_columns` columns, since a table page carries row addresses after them. SQL INSERT with no
    // table writes into `query_results`, as the macOS app names a query result's table. `csv` is read for CSV and
    // ignored for every other format.
    #[expect(
        clippy::too_many_arguments,
        reason = "the rows, their format and options, table and file, and the app's progress and cancel"
    )]
    pub async fn export_rows(
        &self,
        rows: Arc<ResultSet>,
        visible_columns: u32,
        format: ExportFormatTag,
        csv: Option<CsvExportOptions>,
        table: Option<TableName>,
        path: String,
        progress: Option<Arc<ExportProgress>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<u64, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let target = destination(&path)?;
            // A set still reading would write the rows held so far as if they were all of them.
            if !rows.is_finished() {
                return Err(CoreError::failed(
                    "ffi.export_unfinished",
                    "the rows are still arriving",
                ));
            }
            let table = table.map(TableRef::from);
            if format == ExportFormatTag::Excel && rows.row_count() > XLSX_MAX_DATA_ROWS as u64 {
                return Err(sheet_full());
            }
            let held = rows.result_columns();
            let visible = usize::try_from(visible_columns).unwrap_or(usize::MAX).min(held.len());
            let columns: Arc<[ResultColumn]> = held.iter().take(visible).cloned().collect();
            let insert = match (format, &table) {
                (ExportFormatTag::SqlInsert, Some(table)) => {
                    let catalog = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Err(CoreError::Cancelled),
                        columns = session.columns(table.clone()) => columns?,
                    };
                    Some(InsertTarget::of(table, &catalog))
                }
                (ExportFormatTag::SqlInsert, None) => Some(InsertTarget::of(&TableRef::unqualified(RESULT_TABLE), &[])),
                _ => None,
            };
            // A query result's INSERT that names a column twice is refused by the server, or keeps one of the two values
            // where the engine reads the names as one column, so it is refused here before any file.
            if format == ExportFormatTag::SqlInsert && table.is_none() && repeats_a_name(&columns, session.grammar()) {
                return Err(CoreError::failed(
                    "ffi.export_duplicate_columns",
                    "SQL INSERT names each column once",
                ));
            }
            let recipe = Recipe {
                format,
                csv: csv.map(CsvOptions::from).unwrap_or_default(),
                title: title(table.as_ref(), &target),
                insert,
                progress,
            };
            let part = Arc::new(PartFile::beside(target)?);
            let ending = Ending::default();
            let mut sink = FileSink::new(
                recipe,
                session.current_dialect(),
                part.clone(),
                tasks.clone(),
                ending.clone(),
            );
            let fed = feed(&mut sink, &rows, &columns, &cancel).await;
            drop(sink);
            settle(part, &tasks, &ending, fed).await
        })
        .await
    }

    // Every row the filter selects, in the sort's order, streamed to the file on a connection of the read's own.
    #[expect(
        clippy::too_many_arguments,
        reason = "the table's sort and filter, the format and options and file, and the app's progress and cancel"
    )]
    pub async fn export_table(
        &self,
        table: TableName,
        sort: Option<ColumnSort>,
        filter: Option<TableFilterArg>,
        format: ExportFormatTag,
        csv: Option<CsvExportOptions>,
        path: String,
        progress: Option<Arc<ExportProgress>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<u64, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let target = destination(&path)?;
            let table: TableRef = table.into();
            let dialect = session.current_dialect().ok_or_else(not_connected)?;
            let filter = filter_set(filter, &*dialect)?;
            let columns = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                columns = session.columns(table.clone()) => columns?,
            };
            let identity = session
                .run_cancellable(OperationKind::Metadata, &cancel, |lease, options| {
                    let table = table.clone();
                    async move { Ok(lease.row_identity(&table, options).await?) }
                })
                .await?;
            let recipe = Recipe {
                format,
                csv: csv.map(CsvOptions::from).unwrap_or_default(),
                title: title(Some(&table), &target),
                insert: (format == ExportFormatTag::SqlInsert).then(|| InsertTarget::of(&table, &columns)),
                progress,
            };
            let read = Arc::new(TableRead {
                table,
                columns,
                filter,
                sort: sort_keys(sort),
                identity,
            });
            let part = Arc::new(PartFile::beside(target)?);
            let ending = Ending::default();
            let streamed = session
                .run_cancellable(OperationKind::Export, &cancel, |lease, options| {
                    let read = read.clone();
                    let sink = FileSink::new(
                        recipe.clone(),
                        Some(lease.dialect()),
                        part.clone(),
                        tasks.clone(),
                        ending.clone(),
                    );
                    async move {
                        let statement = build_export(&*lease.dialect(), &read.request())?;
                        let sink = DeclaredPrecisionSink::new(Box::new(sink), read.columns.clone());
                        Ok(lease
                            .stream_read(&ReadStatement::Generated(statement), Box::new(sink), options)
                            .await?)
                    }
                })
                .await;
            settle(part, &tasks, &ending, streamed.map(|_| ()).map_err(CoreError::from)).await
        })
        .await
    }
}

struct TableRead {
    table: TableRef,
    columns: Arc<[ColumnInfo]>,
    filter: FilterSet,
    sort: Vec<SortKey>,
    identity: RowIdentity,
}

impl TableRead {
    fn request(&self) -> ExportRequest<'_> {
        ExportRequest {
            table: &self.table,
            columns: &self.columns,
            filter: &self.filter,
            sort: &self.sort,
            identity: &self.identity,
            fields: ExportFields::Every,
        }
    }
}

// The table a query result's INSERT statements write into, as the macOS app names it.
const RESULT_TABLE: &str = "query_results";

#[derive(Clone)]
struct Recipe {
    format: ExportFormatTag,
    csv: CsvOptions,
    title: String,
    insert: Option<InsertTarget>,
    progress: Option<Arc<ExportProgress>>,
}

#[derive(Clone)]
struct InsertTarget {
    table: TableRef,
    // Computed by the server, so the statements leave them out.
    generated: Vec<String>,
    // Numbered by the server, so they keep their values through the engine's override.
    numbered: Vec<String>,
}

impl InsertTarget {
    fn of(table: &TableRef, columns: &[ColumnInfo]) -> Self {
        Self {
            table: table.clone(),
            generated: columns
                .iter()
                .filter(|column| column.is_generated)
                .map(|column| column.name.clone())
                .collect(),
            numbered: columns
                .iter()
                .filter(|column| column.is_auto_increment)
                .map(|column| column.name.clone())
                .collect(),
        }
    }
}

enum Writer {
    Rows(Box<dyn RowEncoder>),
    // A workbook is a zip archive, written whole once the last row is in; its sheet spills rows to disk meanwhile.
    Sheet(Box<XlsxSheetWriter>),
}

impl Recipe {
    // The columns are the ones the read announced, which are the ones its rows carry.
    fn writer(&self, columns: Arc<[ResultColumn]>, dialect: Option<Arc<dyn SqlDialect>>) -> Result<Writer, CoreError> {
        let encoder: Box<dyn RowEncoder> = match self.format {
            ExportFormatTag::Csv => Box::new(CsvEncoder::new(columns, self.csv.clone())),
            ExportFormatTag::Json => Box::new(JsonArrayEncoder::new(columns)),
            ExportFormatTag::JsonLines => Box::new(JsonLinesEncoder::new(columns)),
            ExportFormatTag::Markdown => Box::new(MarkdownEncoder::new(columns)),
            ExportFormatTag::Html => Box::new(HtmlEncoder::new(columns, self.title.clone())),
            ExportFormatTag::Xml => Box::new(XmlEncoder::new(columns)),
            ExportFormatTag::Excel => {
                let sheet = XlsxSheetWriter::new(columns, &self.title).map_err(render_error)?;
                return Ok(Writer::Sheet(Box::new(sheet)));
            }
            ExportFormatTag::SqlInsert => {
                let target = self.insert.as_ref().ok_or_else(needs_table)?;
                let dialect = dialect.ok_or_else(not_connected)?;
                Box::new(SqlInsertEncoder::new(
                    dialect,
                    &target.table,
                    columns,
                    &target.generated,
                    &target.numbered,
                ))
            }
        };
        Ok(Writer::Rows(encoder))
    }
}

// The rows written, or why the sink stopped, which explains a read that ended early better than the read can.
type Ending = Arc<Mutex<Option<Result<u64, CoreError>>>>;

// File work runs on the blocking pool, so a slow disk never holds a runtime thread.
struct FileSink {
    recipe: Recipe,
    dialect: Option<Arc<dyn SqlDialect>>,
    part: Arc<PartFile>,
    tasks: Tasks,
    ending: Ending,
    file: Option<File>,
    writer: Option<Writer>,
    buffer: Vec<u8>,
    rows: u64,
    sets: u32,
}

impl FileSink {
    fn new(
        recipe: Recipe,
        dialect: Option<Arc<dyn SqlDialect>>,
        part: Arc<PartFile>,
        tasks: Tasks,
        ending: Ending,
    ) -> Self {
        Self {
            recipe,
            dialect,
            part,
            tasks,
            ending,
            file: None,
            writer: None,
            buffer: Vec::with_capacity(CHUNK_BYTES),
            rows: 0,
            sets: 0,
        }
    }

    async fn start(&mut self, columns: Arc<[ResultColumn]>) -> Result<(), CoreError> {
        self.sets += 1;
        // A file holds one result, and a second would come out glued to the first.
        if self.sets > 1 {
            return Err(CoreError::failed(
                "ffi.export_several_results",
                "the read returned more than one result",
            ));
        }
        let recipe = self.recipe.clone();
        let dialect = self.dialect.clone();
        let part = self.part.clone();
        let (file, mut writer) = blocking(&self.tasks, move || {
            let file = File::create(&part.path).map_err(|error| io_error(&part.target, &error))?;
            Ok((file, recipe.writer(columns, dialect)?))
        })
        .await?;
        if let Writer::Rows(encoder) = &mut writer {
            encoder.begin(&mut self.buffer);
        }
        self.file = Some(file);
        self.writer = Some(writer);
        Ok(())
    }

    async fn take(&mut self, batch: ResultBatch) -> Result<(), CoreError> {
        let rows = batch.into_rows();
        match self.writer.take() {
            Some(Writer::Rows(mut encoder)) => {
                let encoded = self.encode(&mut *encoder, &rows).await;
                self.writer = Some(Writer::Rows(encoder));
                encoded
            }
            Some(Writer::Sheet(mut sheet)) => {
                let count = rows.len() as u64;
                let sheet = blocking(&self.tasks, move || {
                    sheet.write_rows(&rows).map_err(render_error)?;
                    Ok(sheet)
                })
                .await?;
                self.writer = Some(Writer::Sheet(sheet));
                self.rows += count;
                self.written(count);
                Ok(())
            }
            None => Err(CoreError::failed(
                "ffi.export_failed",
                "rows arrived before their result",
            )),
        }
    }

    async fn encode(&mut self, encoder: &mut dyn RowEncoder, rows: &[Vec<Value>]) -> Result<(), CoreError> {
        let mut unreported = 0;
        for row in rows {
            encoder.row(&mut self.buffer, &mut row.iter()).map_err(encode_error)?;
            self.rows += 1;
            unreported += 1;
            if self.buffer.len() >= CHUNK_BYTES {
                self.flush().await?;
                self.written(std::mem::take(&mut unreported));
            }
        }
        self.written(unreported);
        Ok(())
    }

    // Counted as encoded, which is a chunk ahead of the disk at most.
    fn written(&self, rows: u64) {
        if let Some(progress) = &self.recipe.progress {
            progress.add(rows);
        }
    }

    async fn flush(&mut self) -> Result<(), CoreError> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let mut file = self.file.take().ok_or_else(file_gone)?;
        let bytes = std::mem::take(&mut self.buffer);
        let part = self.part.clone();
        let (file, mut bytes) = blocking(&self.tasks, move || {
            file.write_all(&bytes).map_err(|error| io_error(&part.target, &error))?;
            Ok((file, bytes))
        })
        .await?;
        bytes.clear();
        self.buffer = bytes;
        self.file = Some(file);
        Ok(())
    }

    async fn finish(&mut self) -> Result<u64, CoreError> {
        match self.writer.take() {
            Some(Writer::Rows(mut encoder)) => encoder.finish(&mut self.buffer),
            Some(Writer::Sheet(sheet)) => {
                self.buffer = blocking(&self.tasks, move || {
                    XlsxSheetWriter::finish(*sheet).map_err(render_error)
                })
                .await?;
            }
            None => return Err(no_result()),
        }
        self.flush().await?;
        let file = self.file.take().ok_or_else(file_gone)?;
        let part = self.part.clone();
        // On disk before the rename, so the name never points at a file still short of its rows.
        blocking(&self.tasks, move || {
            file.sync_all().map_err(|error| io_error(&part.target, &error))
        })
        .await?;
        Ok(self.rows)
    }

    // A failure is kept over a finish, since a second result after the first one fails the export.
    fn end(&self, ending: Result<u64, CoreError>) {
        let mut slot = self.ending.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*slot, Some(Err(_))) {
            *slot = Some(ending);
        }
    }
}

#[async_trait]
impl ResultSink for FileSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let step = match event {
            ResultEvent::ResultSetStarted { columns } => self.start(columns).await,
            ResultEvent::Rows(batch) => self.take(batch).await,
            ResultEvent::ResultSetFinished { .. } => self.finish().await.map(|rows| self.end(Ok(rows))),
            _ => Ok(()),
        };
        match step {
            Ok(()) => SinkFlow::Continue,
            Err(error) => {
                self.end(Err(error));
                SinkFlow::ConsumerGone
            }
        }
    }
}

// By the engine's own rule, since SQLite, MySQL and SQL Server read two names that differ only in case as one column,
// and the second value would be dropped without a word.
fn repeats_a_name(columns: &[ResultColumn], grammar: SqlGrammar) -> bool {
    columns.iter().enumerate().any(|(index, column)| {
        columns
            .iter()
            .take(index)
            .any(|before| same_name(&before.name, &column.name, grammar))
    })
}

// The rows a set holds, through the same sink a streamed read feeds, so both write the same bytes.
async fn feed(
    sink: &mut FileSink,
    set: &ResultSet,
    columns: &Arc<[ResultColumn]>,
    cancel: &CancellationToken,
) -> Result<(), CoreError> {
    let total = set.row_count();
    let started = ResultEvent::ResultSetStarted {
        columns: columns.clone(),
    };
    if sink.accept(started).await == SinkFlow::ConsumerGone {
        return Ok(());
    }
    let mut next = 0;
    while next < total {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let end = total.min(next + ROWS_PER_BATCH);
        let mut batch = ResultBatch::new(columns.len());
        for row in next..end {
            for (index, column) in columns.iter().enumerate() {
                batch.push_value(index, held_value(set, row, index, column));
            }
            batch.end_row();
        }
        if sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
            return Ok(());
        }
        next = end;
    }
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let finished = ResultEvent::ResultSetFinished {
        retained: total,
        total_rows: Some(total),
        truncation: Truncation::Complete,
    };
    sink.accept(finished).await;
    Ok(())
}

pub(crate) fn held_row(set: &ResultSet, row: u64, columns: &[ResultColumn]) -> Vec<Value> {
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| held_value(set, row, index, column))
        .collect()
}

// The value where the store kept it exactly, else read back from the text the core's export wrote for it on arrival.
pub(crate) fn held_value(set: &ResultSet, row: u64, index: usize, column: &ResultColumn) -> Value {
    if let Some(value) = set.stored_value(row, index) {
        return value;
    }
    let text = set.full_text(row, index).flatten().unwrap_or_default();
    let other = |text: String| {
        Value::Other(Box::new(OtherValue {
            type_name: column.column_type.name.clone(),
            text,
        }))
    };
    match set.cell_kind(row, index).flatten() {
        Some(ValueKind::Float) => match text.parse::<f64>() {
            Ok(number) => Value::Float64(number),
            Err(_) => other(text),
        },
        Some(ValueKind::Json) => match JsonText::parse(text.clone()) {
            Ok(json) => Value::Json(json),
            Err(_) => other(text),
        },
        Some(ValueKind::Array) => array_value(&text, &column.column_type).unwrap_or_else(|| other(text)),
        // Refused by every encoder, as a streamed export refuses it.
        Some(ValueKind::Undecodable) => Value::Undecodable(Box::new(UndecodedValue {
            type_name: column.column_type.name.clone(),
            reason: UndecodableReason::UnsupportedType,
        })),
        _ => other(text),
    }
}

// The store keeps an array as JSON whose items are each element's text (`value_text`), so each is read back by the
// element's kind: a number stays a number and a binary value its bytes, as a streamed read gives them.
pub(crate) fn array_value(text: &str, column: &ColumnType) -> Option<Value> {
    items(&serde_json::from_str(text).ok()?, &element_of(column))
}

fn items(json: &serde_json::Value, element: &ColumnType) -> Option<Value> {
    let serde_json::Value::Array(list) = json else {
        return None;
    };
    list.iter()
        .map(|item| match item {
            serde_json::Value::Null => Some(Value::Null),
            serde_json::Value::String(text) => {
                Some(parse_filter_text(text, element).unwrap_or_else(|_| Value::Text(text.clone())))
            }
            // An inner dimension, which a declared kind such as PostgreSQL's int4[][] does not name again.
            serde_json::Value::Array(_) => items(item, &element_of(element)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

fn element_of(column: &ColumnType) -> ColumnType {
    match &column.kind {
        ColumnKind::Array { element } => ColumnType {
            kind: (**element).clone(),
            ..column.clone()
        },
        _ => column.clone(),
    }
}

// The sink's own failure explains why the read stopped, so it goes before the read's.
async fn settle(
    part: Arc<PartFile>,
    tasks: &Tasks,
    ending: &Ending,
    read: Result<(), CoreError>,
) -> Result<u64, CoreError> {
    let ended = ending.lock().unwrap_or_else(PoisonError::into_inner).take();
    let rows = match (ended, read) {
        (Some(Err(error)), _) | (_, Err(error)) => return Err(error),
        (Some(Ok(rows)), Ok(())) => rows,
        (None, Ok(())) => return Err(no_result()),
    };
    blocking(tasks, move || part.place()).await?;
    Ok(rows)
}

// Removed by whoever lets go of it last unless put in place, so a sink still finishing cannot leave it behind.
pub(crate) struct PartFile {
    path: PathBuf,
    target: PathBuf,
    placed: AtomicBool,
}

impl PartFile {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn target(&self) -> &Path {
        &self.target
    }

    pub(crate) fn beside(target: PathBuf) -> Result<Self, CoreError> {
        let name = target
            .file_name()
            .ok_or_else(|| bad_path(&target))?
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            path: target.with_file_name(format!(".{name}.{}.part", Uuid::new_v4().simple())),
            target,
            placed: AtomicBool::new(false),
        })
    }

    // A rename replaces the file that was there in one step.
    pub(crate) fn place(&self) -> Result<(), CoreError> {
        tablepro_core::rename_over(&self.path, &self.target).map_err(|error| io_error(&self.target, &error))?;
        self.placed.store(true, Ordering::Release);
        Ok(())
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if *self.placed.get_mut() {
            return;
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(%error, "could not remove an unfinished export"),
        }
    }
}

// A file a store's export writes whole, beside its place and renamed over it once synced. Blocking.
pub(crate) fn write_whole_file(path: &str, bytes: &[u8]) -> Result<(), CoreError> {
    let part = PartFile::beside(destination(path)?)?;
    let mut file = File::create(&part.path).map_err(|error| io_error(&part.target, &error))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error(&part.target, &error))?;
    drop(file);
    part.place()
}

pub(crate) async fn blocking<T, F>(tasks: &Tasks, work: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    tasks
        .spawn_blocking_task(work)
        .await
        .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))?
}

pub(crate) fn destination(path: &str) -> Result<PathBuf, CoreError> {
    let target = PathBuf::from(path);
    match target.is_absolute() && target.file_name().is_some() {
        true => Ok(target),
        false => Err(bad_path(&target)),
    }
}

fn title(table: Option<&TableRef>, target: &Path) -> String {
    match table {
        Some(table) => table.name.clone(),
        None => target
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

pub(crate) fn io_error(path: &Path, error: &std::io::Error) -> CoreError {
    let mut failed = CoreError::failed("ffi.export_io", format!("{}: {error}", path.display()));
    if let CoreError::Failed { info } = &mut failed {
        info.path = Some(path.display().to_string());
    }
    failed
}

fn render_error(error: RenderError) -> CoreError {
    let code = match &error {
        RenderError::TooManyRows { .. } => "ffi.export_sheet_full",
        RenderError::TooManyColumns { .. } => "ffi.export_sheet_too_wide",
        RenderError::TextTooLong { .. } => "ffi.export_cell_too_long",
        RenderError::Encode(encode) => return encode_error(encode.clone()),
        RenderError::Csv(_) | RenderError::Flush(_) | RenderError::Utf8(_) | RenderError::Xlsx(_) => {
            "ffi.export_failed"
        }
    };
    CoreError::failed(code, error.to_string())
}

fn encode_error(error: EncodeError) -> CoreError {
    let code = match &error {
        EncodeError::Undecodable { .. } => "ffi.export_undecodable",
        EncodeError::NotXmlText { .. } => "ffi.export_not_xml_text",
    };
    CoreError::failed(code, error.to_string())
}

fn bad_path(path: &Path) -> CoreError {
    CoreError::failed(
        "ffi.export_bad_path",
        format!("{} is not an absolute file path", path.display()),
    )
}

fn needs_table() -> CoreError {
    CoreError::failed(
        "ffi.export_needs_table",
        "SQL INSERT needs the table the rows came from",
    )
}

fn sheet_full() -> CoreError {
    CoreError::failed(
        "ffi.export_sheet_full",
        format!("a sheet holds {XLSX_MAX_DATA_ROWS} rows"),
    )
}

fn no_result() -> CoreError {
    CoreError::failed("ffi.export_no_result", "the read ended before its result did")
}

fn file_gone() -> CoreError {
    CoreError::failed("ffi.export_failed", "the export's file was closed early")
}

fn not_connected() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{IntegerKind, IntegerWidth, ReadForm, TextLength};
    use tablepro_core::export::{ResultExtent, build_snapshot};

    use super::*;
    use crate::results::ResultStore;

    #[test]
    fn csv_export_options_round_trip_every_field_and_take_the_cores_defaults() {
        assert_eq!(CsvOptions::from(CsvExportOptions::default()), CsvOptions::default());
        let options = CsvOptions {
            null_to_empty: false,
            line_break_to_space: true,
            header_row: false,
            sanitize_formulas: true,
            delimiter: CsvDelimiter::Pipe,
            quote: CsvQuote::Never,
            line_break: CsvLineBreak::Cr,
            decimal: CsvDecimal::Comma,
        };

        assert_eq!(CsvOptions::from(CsvExportOptions::from(options.clone())), options);
    }

    fn array_of(name: &str, element: ColumnKind) -> ResultColumn {
        ResultColumn::new(
            name,
            ColumnType {
                name: format!("{name}[]"),
                kind: ColumnKind::Array {
                    element: Box::new(element),
                },
                catalog: None,
                dynamic_storage: false,
                read_form: ReadForm::Native,
            },
        )
    }

    fn bigint() -> ColumnKind {
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        })
    }

    #[test]
    fn two_names_that_differ_only_in_case_are_one_column_where_the_engine_reads_them_so() {
        let named = |name: &str| array_of(name, bigint());

        assert!(repeats_a_name(&[named("a"), named("A")], SqlGrammar::Sqlite));
        assert!(!repeats_a_name(&[named("a"), named("A")], SqlGrammar::PostgreSql));
        assert!(repeats_a_name(
            &[named("id"), named("name"), named("id")],
            SqlGrammar::PostgreSql
        ));
        assert!(!repeats_a_name(&[named("id"), named("name")], SqlGrammar::MySql));
    }

    #[test]
    fn an_array_comes_back_element_by_element_as_a_streamed_read_gives_it() {
        let columns: Arc<[ResultColumn]> = vec![
            array_of("ids", bigint()),
            array_of(
                "blobs",
                ColumnKind::Bytes {
                    length: TextLength::Unbounded,
                },
            ),
            array_of("grid", bigint()),
        ]
        .into();
        let row = vec![
            Value::Array(vec![Value::Int(1), Value::Int(9_007_199_254_740_993), Value::Null]),
            Value::Array(vec![Value::Bytes(vec![0xca, 0xfe])]),
            Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Int(3), Value::Int(4)]),
            ]),
        ];
        let store = Arc::new(ResultStore::new(columns.clone()));
        store.append_rows(vec![row.clone()]);
        store.finish();
        let set = ResultSet::new(0, store);

        let held = held_row(&set, 0, &columns);
        let snapshot = build_snapshot(&columns, [held.clone()], ResultExtent::complete(1), 10).expect("a snapshot");

        assert_eq!(held, row);
        let cells: Vec<&str> = snapshot.rows[0].iter().map(|cell| cell.get()).collect();
        assert_eq!(
            cells,
            ["[1,9007199254740993,null]", r#"["(binary, 2 bytes)"]"#, "[[1,2],[3,4]]"]
        );
    }

    #[test]
    fn an_array_whose_text_does_not_read_back_stays_its_text() {
        let column = array_of("odd", bigint());

        let value = array_value("{1,2,3}", &column.column_type);

        assert_eq!(value, None);
    }
}
