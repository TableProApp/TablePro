use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::dump::{
    self, DumpError, DumpObjectKind, DumpOutput, DumpOutputClosed, DumpReport, DumpRequest, DumpScope, DumpSkipReason,
    GzipChunks, write_dump,
};
use tablepro_session::OperationKind;
use tablepro_session::runtime::Tasks;

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::{CoreError, ErrorInfo};
use crate::export::{PartFile, blocking, destination, io_error};
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DumpScopeArg {
    // Every schema of the connection's database.
    Database,
    Schema { name: String },
}

impl From<DumpScopeArg> for DumpScope {
    fn from(scope: DumpScopeArg) -> Self {
        match scope {
            DumpScopeArg::Database => Self::Database,
            DumpScopeArg::Schema { name } => Self::Schema(name),
        }
    }
}

// What a dump wrote, for the summary the app shows, with each thing the file could not carry for the app to word.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DumpReportRecord {
    pub tables: u64,
    pub rows: u64,
    pub objects: u64,
    // Values with no SQL literal on the engine, written as NULL, a column at a time.
    pub omitted: Vec<DumpOmittedRecord>,
    // Objects the file leaves out, or carries without part of them, such as a table of no columns without its rows.
    pub skipped: Vec<DumpSkipRecord>,
    // Tables whose foreign keys point at each other, written in the order they were listed.
    pub unordered: Vec<TableName>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DumpOmittedRecord {
    pub table: TableName,
    pub column: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DumpSkipRecord {
    pub kind: DumpObjectKindTag,
    pub schema: Option<String>,
    pub name: String,
    pub reason: DumpSkipReasonTag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DumpObjectKindTag {
    Schema,
    Extension,
    Collation,
    Type,
    Sequence,
    Function,
    Procedure,
    Package,
    Table,
    Index,
    Constraint,
    ForeignKey,
    SequenceValue,
    Comment,
    View,
    MaterializedView,
    Trigger,
    Dictionary,
    // A kind this build does not name yet.
    Other,
}

impl From<DumpObjectKind> for DumpObjectKindTag {
    fn from(kind: DumpObjectKind) -> Self {
        match kind {
            DumpObjectKind::Schema => Self::Schema,
            DumpObjectKind::Extension => Self::Extension,
            DumpObjectKind::Collation => Self::Collation,
            DumpObjectKind::Type => Self::Type,
            DumpObjectKind::Sequence => Self::Sequence,
            DumpObjectKind::Function => Self::Function,
            DumpObjectKind::Procedure => Self::Procedure,
            DumpObjectKind::Package => Self::Package,
            DumpObjectKind::Table => Self::Table,
            DumpObjectKind::Index => Self::Index,
            DumpObjectKind::Constraint => Self::Constraint,
            DumpObjectKind::ForeignKey => Self::ForeignKey,
            DumpObjectKind::SequenceValue => Self::SequenceValue,
            DumpObjectKind::Comment => Self::Comment,
            DumpObjectKind::View => Self::View,
            DumpObjectKind::MaterializedView => Self::MaterializedView,
            DumpObjectKind::Trigger => Self::Trigger,
            DumpObjectKind::Dictionary => Self::Dictionary,
            _ => Self::Other,
        }
    }
}

// Why the file leaves an object out or carries it without part of it, as `DumpSkipReason` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DumpSkipReasonTag {
    NoDefinition,
    Encrypted,
    ClrRoutine,
    SplitsApart,
    HiddenSecret,
    // The dump writes no object of its kind; also a reason this build does not name yet.
    NotSupported,
    RowsNotCarried,
    RemoteRows,
    RowsFiltered,
    NotReadable,
    ExpressionNotCarried,
    VersioningNotCarried,
    PartitioningNotCarried,
    DefaultNotCarried,
    FormulaNotCarried,
}

impl From<DumpSkipReason> for DumpSkipReasonTag {
    fn from(reason: DumpSkipReason) -> Self {
        match reason {
            DumpSkipReason::NoDefinition => Self::NoDefinition,
            DumpSkipReason::Encrypted => Self::Encrypted,
            DumpSkipReason::ClrRoutine => Self::ClrRoutine,
            DumpSkipReason::SplitsApart => Self::SplitsApart,
            DumpSkipReason::HiddenSecret => Self::HiddenSecret,
            DumpSkipReason::RowsNotCarried => Self::RowsNotCarried,
            DumpSkipReason::RemoteRows => Self::RemoteRows,
            DumpSkipReason::RowsFiltered => Self::RowsFiltered,
            DumpSkipReason::NotReadable => Self::NotReadable,
            DumpSkipReason::ExpressionNotCarried => Self::ExpressionNotCarried,
            DumpSkipReason::VersioningNotCarried => Self::VersioningNotCarried,
            DumpSkipReason::PartitioningNotCarried => Self::PartitioningNotCarried,
            DumpSkipReason::DefaultNotCarried => Self::DefaultNotCarried,
            DumpSkipReason::FormulaNotCarried => Self::FormulaNotCarried,
            _ => Self::NotSupported,
        }
    }
}

impl From<DumpReport> for DumpReportRecord {
    fn from(report: DumpReport) -> Self {
        Self {
            tables: report.tables as u64,
            rows: report.rows,
            objects: report.objects as u64,
            omitted: report
                .omitted
                .into_iter()
                .map(|omitted| DumpOmittedRecord {
                    table: TableName::from(omitted.table),
                    column: omitted.column,
                    count: omitted.count,
                })
                .collect(),
            skipped: report
                .skipped
                .into_iter()
                .map(|skipped| DumpSkipRecord {
                    kind: skipped.kind.into(),
                    schema: skipped.schema,
                    name: skipped.name,
                    reason: skipped.reason.into(),
                })
                .collect(),
            unordered: report.unordered.into_iter().map(TableName::from).collect(),
        }
    }
}

// The driver's own codes and the server's message where the read failed on the server, and the browse rule's codes
// where a table's read could not be built, so the app words each as it words them elsewhere.
fn dump_error(error: DumpError) -> CoreError {
    match error {
        DumpError::Driver(driver) => CoreError::from(driver),
        DumpError::Read(browse) => {
            let mut codes = vec!["dump.read"];
            codes.extend(browse.codes());
            CoreError::Failed {
                info: ErrorInfo::plain(&codes, browse.to_string()).into(),
            }
        }
        DumpError::OutputClosed => CoreError::failed(error.code(), error.to_string()),
    }
}

// What a dump has written so far, which the app reads while it runs, as ExportProgress does for a row export.
#[derive(Debug, Default, uniffi::Object)]
pub struct DumpProgress {
    rows: AtomicU64,
    tables_done: AtomicU64,
    tables_total: AtomicU64,
}

#[uniffi::export]
impl DumpProgress {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn rows(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    pub fn tables_done(&self) -> u64 {
        self.tables_done.load(Ordering::Relaxed)
    }

    pub fn tables_total(&self) -> u64 {
        self.tables_total.load(Ordering::Relaxed)
    }
}

impl DumpProgress {
    fn set(&self, progress: dump::DumpProgress) {
        self.rows.store(progress.rows, Ordering::Relaxed);
        self.tables_done.store(progress.tables_done as u64, Ordering::Relaxed);
        self.tables_total.store(progress.tables_total as u64, Ordering::Relaxed);
    }
}

// The file's own error, kept so a dump that closed the output reports the disk's failure, not just "output closed".
type FileFailure = Arc<Mutex<Option<CoreError>>>;

#[uniffi::export]
impl DatabaseSession {
    // A whole database or schema written to one SQL file. `data` writes the tables' rows as INSERTs; false writes only
    // their structure. `gzip` writes the file gzipped, as a `.sql.gz`. The read is held back while the disk catches up.
    pub async fn dump_database(
        &self,
        scope: DumpScopeArg,
        data: bool,
        path: String,
        gzip: bool,
        progress: Option<Arc<DumpProgress>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<DumpReportRecord, CoreError> {
        let session = self.session().clone();
        let tasks = self.tasks().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let target = destination(&path)?;
            let part = Arc::new(PartFile::beside(target)?);
            let request = Arc::new(DumpRequest {
                scope: scope.into(),
                data,
            });
            let failure: FileFailure = Arc::new(Mutex::new(None));
            let written = session
                .run_cancellable(OperationKind::Export, &cancel, |lease, options| {
                    let (part, tasks, progress, failure, request) = (
                        part.clone(),
                        tasks.clone(),
                        progress.clone(),
                        failure.clone(),
                        request.clone(),
                    );
                    async move {
                        let mut output = match FileDumpOutput::open(part, tasks, gzip, progress, failure.clone()).await
                        {
                            Ok(output) => output,
                            Err(error) => {
                                store(&failure, error);
                                return Ok(Err(DumpError::OutputClosed));
                            }
                        };
                        let report = write_dump(lease.connection().as_ref(), &request, &mut output, options).await;
                        let ended = output.finish().await;
                        Ok(match (report, ended) {
                            (Ok(report), Ok(())) => Ok(report),
                            (Ok(_), Err(closed)) => Err(DumpError::from(closed)),
                            (Err(error), _) => Err(error),
                        })
                    }
                })
                .await?;
            let report = match written {
                Ok(report) => report,
                Err(error) => {
                    // The disk's own error explains a closed output better than the dump's wording of it.
                    if let Some(disk) = failure.lock().unwrap_or_else(PoisonError::into_inner).take() {
                        return Err(disk);
                    }
                    return Err(dump_error(error));
                }
            };
            blocking(&tasks, move || part.place()).await?;
            Ok(report.into())
        })
        .await
    }
}

fn store(failure: &FileFailure, error: CoreError) {
    let mut slot = failure.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.is_none() {
        *slot = Some(error);
    }
}

// Writes a dump's bytes to the part file on the blocking pool, so a slow disk never holds a runtime thread, and the
// dump's read is held back a write at a time. The file is placed only after `finish` syncs it.
struct FileDumpOutput {
    part: Arc<PartFile>,
    tasks: Tasks,
    file: Option<File>,
    gzip: Option<GzipChunks>,
    progress: Option<Arc<DumpProgress>>,
    failure: FileFailure,
}

impl FileDumpOutput {
    async fn open(
        part: Arc<PartFile>,
        tasks: Tasks,
        gzip: bool,
        progress: Option<Arc<DumpProgress>>,
        failure: FileFailure,
    ) -> Result<Self, CoreError> {
        let opened = part.clone();
        let file = blocking(&tasks, move || {
            File::create(opened.path()).map_err(|error| io_error(opened.target(), &error))
        })
        .await?;
        Ok(Self {
            part,
            tasks,
            file: Some(file),
            gzip: gzip.then(GzipChunks::new),
            progress,
            failure,
        })
    }

    async fn write_all(&mut self, bytes: Vec<u8>) -> Result<(), DumpOutputClosed> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut file = self.file.take().ok_or(DumpOutputClosed)?;
        let part = self.part.clone();
        let written = blocking(&self.tasks, move || {
            file.write_all(&bytes)
                .map_err(|error| io_error(part.target(), &error))?;
            Ok(file)
        })
        .await;
        match written {
            Ok(file) => {
                self.file = Some(file);
                Ok(())
            }
            Err(error) => {
                store(&self.failure, error);
                Err(DumpOutputClosed)
            }
        }
    }

    // The gzip trailer and a sync, so the name never points at a file still short of its bytes.
    async fn finish(mut self) -> Result<(), DumpOutputClosed> {
        if let Some(gzip) = self.gzip.take() {
            let tail = gzip.finish().map_err(|_| DumpOutputClosed)?;
            self.write_all(tail).await?;
        }
        let file = self.file.take().ok_or(DumpOutputClosed)?;
        let part = self.part.clone();
        let synced = blocking(&self.tasks, move || {
            file.sync_all().map_err(|error| io_error(part.target(), &error))
        })
        .await;
        synced.map_err(|error| {
            store(&self.failure, error);
            DumpOutputClosed
        })
    }
}

#[async_trait]
impl DumpOutput for FileDumpOutput {
    async fn write(&mut self, bytes: Vec<u8>) -> Result<(), DumpOutputClosed> {
        let bytes = match &mut self.gzip {
            Some(gzip) => gzip.compress(&bytes).map_err(|_| DumpOutputClosed)?,
            None => bytes,
        };
        self.write_all(bytes).await
    }

    fn progress(&mut self, progress: dump::DumpProgress) {
        if let Some(sink) = &self.progress {
            sink.set(progress);
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::meta::TableRef;

    use tablepro_core::DriverError;
    use tablepro_core::browse::BrowseSqlError;
    use tablepro_core::dump::{DumpSkip, OmittedValues};

    use super::*;

    #[test]
    fn the_report_carries_what_the_file_could_not_hold() {
        let report = DumpReport {
            tables: 2,
            rows: 10,
            objects: 5,
            omitted: vec![OmittedValues {
                table: TableRef::new(Some("app".to_owned()), "shapes"),
                column: "outline".to_owned(),
                count: 3,
            }],
            skipped: vec![DumpSkip {
                kind: DumpObjectKind::Function,
                schema: Some("app".to_owned()),
                name: "secret".to_owned(),
                reason: DumpSkipReason::Encrypted,
            }],
            unordered: vec![TableRef::new(None, "a"), TableRef::new(None, "b")],
        };

        let record = DumpReportRecord::from(report);

        assert_eq!(record.omitted[0].table.name, "shapes");
        assert_eq!(record.omitted[0].count, 3);
        assert_eq!(record.skipped[0].kind, DumpObjectKindTag::Function);
        assert_eq!(
            DumpObjectKindTag::from(DumpObjectKind::Package),
            DumpObjectKindTag::Package
        );
        assert_eq!(record.skipped[0].reason, DumpSkipReasonTag::Encrypted);
        assert_eq!(record.unordered.len(), 2);
    }

    #[test]
    fn a_failed_read_keeps_the_server_s_message_and_the_driver_s_codes() {
        let server = dump_error(DumpError::Driver(DriverError::server("permission denied for table t")));
        let read = dump_error(DumpError::Read(BrowseSqlError::NoColumns));
        let stopped = dump_error(DumpError::Driver(DriverError::Cancelled));

        let CoreError::Failed { info } = server else {
            panic!("a server error is a failure");
        };
        assert_eq!(info.code, "driver.server");
        assert_eq!(
            info.server.map(|server| server.message).as_deref(),
            Some("permission denied for table t")
        );
        assert_eq!(read.code(), "browse.no_columns");
        assert!(matches!(stopped, CoreError::Cancelled));
    }
}
