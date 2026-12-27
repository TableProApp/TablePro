//! Maintenance operations through the FFI: the engine offers what it
//! can run, the session plans one against its Safe Mode, and the plan
//! runs its statements on an editor session of its own, one at a time
//! in autocommit, the way a SQL file import does. VACUUM and CLUSTER
//! refuse a transaction on PostgreSQL and SQLite, so no batch wraps
//! them, and the rows a check answers with come back as the run's
//! notes.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_core::ddl::{
    self as core_ddl, BuildDdlError, DdlOperation, MaintenanceInfo, MaintenanceKind, MaintenanceOptions,
    MaintenanceScope, MaintenanceTarget,
};
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::value::Value;
use tablepro_core::{
    EditorSession, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, SafeModeLevel, SinkFlow, UserSql,
};
use tablepro_session::Session;
use tablepro_session::runtime::Tasks;
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::catalog::ObjectKindTag;
use crate::catalog_change::catalog_gate;
use crate::error::{BoxedErrorInfo, CoreError};
use crate::row_edits::SaveGate;
use crate::runtime::on_runtime;
use crate::session::{DatabaseSession, editor_in};

/// The operation a maintenance run names, as the app words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MaintenanceOperationTag {
    Vacuum,
    Analyze,
    Reindex,
    Cluster,
    Optimize,
    Check,
    Repair,
    IntegrityCheck,
}

impl MaintenanceOperationTag {
    fn operation(self) -> DdlOperation {
        match self {
            Self::Vacuum => DdlOperation::Vacuum,
            Self::Analyze => DdlOperation::Analyze,
            Self::Reindex => DdlOperation::Reindex,
            Self::Cluster => DdlOperation::Cluster,
            Self::Optimize => DdlOperation::Optimize,
            Self::Check => DdlOperation::Check,
            Self::Repair => DdlOperation::Repair,
            Self::IntegrityCheck => DdlOperation::IntegrityCheck,
        }
    }

    fn of(operation: DdlOperation) -> Option<Self> {
        match operation {
            DdlOperation::Vacuum => Some(Self::Vacuum),
            DdlOperation::Analyze => Some(Self::Analyze),
            DdlOperation::Reindex => Some(Self::Reindex),
            DdlOperation::Cluster => Some(Self::Cluster),
            DdlOperation::Optimize => Some(Self::Optimize),
            DdlOperation::Check => Some(Self::Check),
            DdlOperation::Repair => Some(Self::Repair),
            DdlOperation::IntegrityCheck => Some(Self::IntegrityCheck),
            _ => None,
        }
    }
}

/// Where an operation can act, as the app offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MaintenanceScopeTag {
    Object,
    ObjectOrDatabase,
    Database,
}

/// One value an operation takes for the run. No choices is a toggle,
/// which holds `true` or `false`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MaintenanceOptionInfo {
    pub key: String,
    pub choices: Vec<String>,
    pub default: String,
}

/// What the engine offers for one operation. `applies_to` names the
/// object kinds the operation acts on, as the catalog names them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MaintenanceOpInfo {
    pub operation: MaintenanceOperationTag,
    pub scope: MaintenanceScopeTag,
    pub applies_to: Vec<ObjectKindTag>,
    pub options: Vec<MaintenanceOptionInfo>,
}

/// The object a run names, where a `table` with no `schema` is the
/// engine's default schema and a `schema` alone names a whole schema
/// where the engine has a form for one.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct MaintenanceTargetArg {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
}

/// How much a note says about the run. MySQL reports a failed REPAIR or
/// a corrupt table as rows, and PostgreSQL a skipped VACUUM as a
/// WARNING, both under a success, so the level is what tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MaintenanceNoteLevel {
    Info,
    Warning,
    Problem,
}

/// One thing the server answered beyond a clean run.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MaintenanceNote {
    pub level: MaintenanceNoteLevel,
    pub text: String,
}

/// What a run did. `Unknown` says the run may have landed in part: a
/// statement that never answered leaves the server's state unproven.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MaintenanceOutcome {
    Done { notes: Vec<MaintenanceNote> },
    Failed { error: BoxedErrorInfo },
    Unknown { error: BoxedErrorInfo },
}

fn build_error(error: BuildDdlError) -> CoreError {
    let code = match &error {
        BuildDdlError::Unsupported(_) => "catalog.unsupported",
        BuildDdlError::InvalidMaintenanceOption { .. } | BuildDdlError::InvalidOption { .. } => {
            "catalog.invalid_option"
        }
        _ => "catalog.refused",
    };
    CoreError::failed(code, error.to_string())
}

fn info_records(infos: Vec<MaintenanceInfo>) -> Vec<MaintenanceOpInfo> {
    infos.into_iter().filter_map(info_record).collect()
}

fn info_record(info: MaintenanceInfo) -> Option<MaintenanceOpInfo> {
    let operation = MaintenanceOperationTag::of(info.operation)?;
    Some(MaintenanceOpInfo {
        operation,
        scope: match info.scope {
            MaintenanceScope::Object => MaintenanceScopeTag::Object,
            MaintenanceScope::ObjectOrDatabase => MaintenanceScopeTag::ObjectOrDatabase,
            MaintenanceScope::Database => MaintenanceScopeTag::Database,
        },
        applies_to: info
            .applies_to
            .iter()
            .map(|kind| match kind {
                MaintenanceKind::Table => ObjectKindTag::Table,
                MaintenanceKind::PartitionedTable => ObjectKindTag::PartitionedTable,
                MaintenanceKind::MaterializedView => ObjectKindTag::MaterializedView,
                MaintenanceKind::ForeignTable => ObjectKindTag::ForeignTable,
                MaintenanceKind::View => ObjectKindTag::View,
            })
            .collect(),
        options: info
            .options
            .into_iter()
            .map(|option| MaintenanceOptionInfo {
                key: option.key.to_owned(),
                choices: option.choices.map_or_else(Vec::new, |choices| {
                    choices.iter().map(|choice| (*choice).to_owned()).collect()
                }),
                default: option.default.to_owned(),
            })
            .collect(),
    })
}

fn safe_mode_changed() -> CoreError {
    CoreError::failed(
        "catalog.safe_mode_changed",
        "the connection's Safe Mode changed after the run was planned",
    )
}

fn no_connection() -> CoreError {
    CoreError::failed("ffi.not_connected", "the session has no connection")
}

#[uniffi::export]
impl DatabaseSession {
    // What this engine offers, empty where it offers nothing, so a menu
    // has nothing to show rather than an error to word.
    pub fn maintenance_operations(&self) -> Vec<MaintenanceOpInfo> {
        let Some(dialect) = self.session().current_dialect() else {
            return Vec::new();
        };
        let Some(ddl) = dialect.ddl() else {
            return Vec::new();
        };
        info_records(ddl.maintenance_operations())
    }

    // The statements the operation runs, at the session's Safe Mode level now. An option the operation does not take,
    // or a target the engine has no statement form for, is refused here, before anything is shown.
    pub fn plan_maintenance(
        &self,
        operation: MaintenanceOperationTag,
        options: HashMap<String, String>,
        target: MaintenanceTargetArg,
    ) -> Result<Arc<MaintenancePlan>, CoreError> {
        let session = self.session().clone();
        let dialect = session.current_dialect().ok_or_else(no_connection)?;
        let ddl = dialect
            .ddl()
            .ok_or_else(|| CoreError::failed("catalog.unsupported", "this engine offers no maintenance"))?;
        let core_operation = operation.operation();
        let core_target = MaintenanceTarget {
            database: target.database,
            schema: target.schema,
            table: target.table,
        };
        let plan = core_ddl::plan_maintenance(ddl, core_operation, &options, &core_target).map_err(build_error)?;
        let level = session.safe_mode();
        Ok(Arc::new(MaintenancePlan {
            session,
            tasks: self.tasks().clone(),
            operation: core_operation,
            options,
            target: core_target,
            statements: plan.sql().into_iter().map(str::to_owned).collect(),
            level,
            started: AtomicBool::new(false),
        }))
    }
}

/// One planned maintenance run, which runs only the statements it was
/// planned with.
#[derive(uniffi::Object)]
pub struct MaintenancePlan {
    session: Arc<Session>,
    tasks: Tasks,
    operation: DdlOperation,
    options: MaintenanceOptions,
    target: MaintenanceTarget,
    statements: Vec<String>,
    level: SafeModeLevel,
    started: AtomicBool,
}

#[uniffi::export]
impl MaintenancePlan {
    pub fn statements(&self) -> Vec<String> {
        self.statements.clone()
    }

    // A run asks at every level but Read-only, which refuses; Safe Mode's silent level runs without a question, as an
    // editor run does.
    pub fn gate(&self) -> SaveGate {
        catalog_gate(self.level, StatementAccess::Write, self.session.read_only())
    }

    // Runs the statements shown, planned again on the session's dialect. `confirmed` says the user answered the
    // question the gate asks. Another level than the one planned at, or another plan, refuses before anything is sent.
    pub async fn run(
        &self,
        confirmed: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<MaintenanceOutcome, CoreError> {
        let planned_gate = self.gate();
        match planned_gate {
            SaveGate::Refuse => {
                return Err(CoreError::failed(
                    "edit.read_only_connection",
                    "the connection is read-only",
                ));
            }
            SaveGate::Confirm if !confirmed => {
                return Err(CoreError::failed(
                    "catalog.not_confirmed",
                    "Safe Mode asks before this run and it was not answered",
                ));
            }
            _ => {}
        }
        if catalog_gate(
            self.session.safe_mode(),
            StatementAccess::Write,
            self.session.read_only(),
        ) != planned_gate
        {
            return Err(safe_mode_changed());
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(CoreError::failed("catalog.already_run", "this run already ran"));
        }
        let session = self.session.clone();
        let cancel = token(cancel);
        let (operation, options, target) = (self.operation, self.options.clone(), self.target.clone());
        let statements = self.statements.clone();
        on_runtime(&self.tasks, async move {
            // A connection replaced since the plan can run other SQL than the user was shown.
            let dialect = session.current_dialect().ok_or_else(no_connection)?;
            let ddl = dialect
                .ddl()
                .ok_or_else(|| CoreError::failed("catalog.unsupported", "this engine offers no maintenance"))?;
            let replanned = core_ddl::plan_maintenance(ddl, operation, &options, &target).map_err(build_error)?;
            if replanned.sql().into_iter().map(str::to_owned).collect::<Vec<_>>() != statements {
                return Err(CoreError::failed(
                    "catalog.not_as_planned",
                    "the connection would run other statements than the ones planned",
                ));
            }
            let editor = editor_in(&session, target.database.clone(), &cancel).await?;
            // A level saved while the editor opened holds before the first statement.
            if catalog_gate(session.safe_mode(), StatementAccess::Write, session.read_only()) != planned_gate {
                editor.close().await;
                return Err(safe_mode_changed());
            }
            let mut notes = Vec::new();
            let stopped = run_statements(&*editor, &statements, &cancel, &mut notes).await;
            editor.close().await;
            match stopped? {
                Some(outcome) => Ok(outcome),
                None => Ok(MaintenanceOutcome::Done { notes }),
            }
        })
        .await
    }
}

// One statement at a time, each in autocommit on the editor's own connection. The first refusal ends the run; a
// statement that never answered leaves the rest unrun and their fate unknown. `None` says every statement completed.
async fn run_statements(
    editor: &dyn EditorSession,
    statements: &[String],
    cancel: &CancellationToken,
    notes: &mut Vec<MaintenanceNote>,
) -> Result<Option<MaintenanceOutcome>, CoreError> {
    for statement in statements {
        let collected = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Notes::new(collected.clone());
        let ran = editor
            .run(
                UserSql::new(statement.clone()),
                RunOptions::new(cancel.child_token()).with_row_limit(RowLimit::LARGEST),
                Box::new(sink),
            )
            .await;
        if let Ok(seen) = collected.lock() {
            notes.extend(seen.iter().cloned());
        }
        match ran {
            Ok(summary) => match summary.end {
                RunEnd::Completed => {}
                RunEnd::Failed(error) => {
                    return Ok(Some(MaintenanceOutcome::Failed {
                        error: CoreError::from(error).into_info(),
                    }));
                }
                RunEnd::Cancelled => {
                    return Ok(Some(MaintenanceOutcome::Unknown {
                        error: CoreError::Cancelled.into_info(),
                    }));
                }
                RunEnd::TimedOut { .. } => {
                    return Ok(Some(MaintenanceOutcome::Unknown {
                        error: CoreError::failed("driver.timeout", "the statement ran past its deadline").into_info(),
                    }));
                }
            },
            Err(error) => {
                // The editor session failed under the run, so what the
                // statements before it did is unproven.
                return Ok(Some(MaintenanceOutcome::Unknown {
                    error: CoreError::from(error).into_info(),
                }));
            }
        }
    }
    Ok(None)
}

/// The result columns whose rows are the note a dialog shows: what
/// MySQL's CHECK TABLE answers under, and what SQLite's integrity
/// pragma writes. A clean check answers `ok`, which is no news.
const NOTE_COLUMN: &str = "msg_text";
const INTEGRITY_COLUMNS: [&str; 2] = ["integrity_check", "quick_check"];
/// MySQL's word for each row: `error`, `warning`, `note`, `info` or `status`.
const MYSQL_LEVEL_COLUMN: &str = "msg_type";

/// Where a result set's notes and their levels sit.
#[derive(Default)]
struct NoteColumns {
    text: Option<usize>,
    level: Option<usize>,
    // Every row SQLite's integrity pragma writes but `ok` is damage it found.
    integrity: bool,
}

/// Keeps the notes a run's result sets and server notices carry, shared
/// with the caller, since the run owns the sink.
struct Notes {
    columns: NoteColumns,
    notes: Arc<std::sync::Mutex<Vec<MaintenanceNote>>>,
}

impl Notes {
    fn new(notes: Arc<std::sync::Mutex<Vec<MaintenanceNote>>>) -> Self {
        Self {
            columns: NoteColumns::default(),
            notes,
        }
    }

    fn push(&self, level: MaintenanceNoteLevel, text: String) {
        if let Ok(mut seen) = self.notes.lock() {
            seen.push(MaintenanceNote { level, text });
        }
    }
}

fn text_of(value: Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text),
        Value::Bytes(bytes) => String::from_utf8(bytes).ok(),
        _ => None,
    }
}

fn mysql_level(msg_type: Option<&str>) -> MaintenanceNoteLevel {
    match msg_type {
        Some(word) if word.eq_ignore_ascii_case("error") => MaintenanceNoteLevel::Problem,
        Some(word) if word.eq_ignore_ascii_case("warning") => MaintenanceNoteLevel::Warning,
        _ => MaintenanceNoteLevel::Info,
    }
}

fn notice_level(severity: &str) -> MaintenanceNoteLevel {
    match severity.to_ascii_uppercase().as_str() {
        "WARNING" => MaintenanceNoteLevel::Warning,
        "ERROR" | "FATAL" | "PANIC" => MaintenanceNoteLevel::Problem,
        _ => MaintenanceNoteLevel::Info,
    }
}

#[async_trait]
impl ResultSink for Notes {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        match event {
            ResultEvent::ResultSetStarted { columns } => {
                let find = |named: &str| {
                    columns
                        .iter()
                        .position(|column| column.name.eq_ignore_ascii_case(named))
                };
                let integrity = INTEGRITY_COLUMNS.iter().find_map(|named| find(named));
                self.columns = NoteColumns {
                    text: find(NOTE_COLUMN).or(integrity),
                    level: find(MYSQL_LEVEL_COLUMN),
                    integrity: integrity.is_some(),
                };
            }
            ResultEvent::Rows(batch) => {
                let Some(column) = self.columns.text else {
                    return SinkFlow::Continue;
                };
                for row in 0..batch.len() {
                    let Some(text) = text_of(batch.value(row, column)) else {
                        continue;
                    };
                    if text.is_empty() || text.eq_ignore_ascii_case("ok") {
                        continue;
                    }
                    let level = match (self.columns.integrity, self.columns.level) {
                        (true, _) => MaintenanceNoteLevel::Problem,
                        (false, Some(level)) => mysql_level(text_of(batch.value(row, level)).as_deref()),
                        (false, None) => MaintenanceNoteLevel::Info,
                    };
                    self.push(level, text);
                }
            }
            // PostgreSQL's VACUUM, ANALYZE and REINDEX say what they skipped, and what VERBOSE asked for, this way.
            ResultEvent::Notice(notice) if !notice.message.is_empty() => {
                self.push(notice_level(&notice.severity), notice.message);
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnType, ResultColumn};
    use tablepro_core::{ResultBatch, ServerNotice};

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    async fn notes_of(events: Vec<ResultEvent>) -> Vec<MaintenanceNote> {
        let collected = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut sink = Notes::new(collected.clone());
        for event in events {
            sink.accept(event).await;
        }
        collected.lock().map(|seen| seen.clone()).unwrap()
    }

    fn started(names: &[&str]) -> ResultEvent {
        ResultEvent::ResultSetStarted {
            columns: names
                .iter()
                .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
                .collect(),
        }
    }

    #[tokio::test]
    async fn a_failed_mysql_repair_reads_as_a_problem() {
        let notes = notes_of(vec![
            started(&["Table", "Op", "Msg_type", "Msg_text"]),
            ResultEvent::Rows(ResultBatch::from_rows(vec![
                vec![text("shop.orders"), text("repair"), text("error"), text("Corrupt")],
                vec![
                    text("shop.orders"),
                    text("repair"),
                    text("status"),
                    text("Operation failed"),
                ],
            ])),
        ])
        .await;

        assert_eq!(
            notes,
            [
                MaintenanceNote {
                    level: MaintenanceNoteLevel::Problem,
                    text: "Corrupt".to_owned()
                },
                MaintenanceNote {
                    level: MaintenanceNoteLevel::Info,
                    text: "Operation failed".to_owned()
                },
            ]
        );
    }

    #[tokio::test]
    async fn a_clean_check_is_no_news_and_sqlite_damage_is_a_problem() {
        let clean = notes_of(vec![
            started(&["Table", "Op", "Msg_type", "Msg_text"]),
            ResultEvent::Rows(ResultBatch::from_rows(vec![vec![
                text("shop.orders"),
                text("check"),
                text("status"),
                text("OK"),
            ]])),
        ])
        .await;
        let damaged = notes_of(vec![
            started(&["integrity_check"]),
            ResultEvent::Rows(ResultBatch::from_rows(vec![vec![text("row 3 missing from index i")]])),
        ])
        .await;

        assert!(clean.is_empty(), "{clean:?}");
        assert_eq!(damaged[0].level, MaintenanceNoteLevel::Problem);
    }

    #[tokio::test]
    async fn a_skipped_vacuum_reads_as_a_warning() {
        let notes = notes_of(vec![ResultEvent::Notice(ServerNotice {
            severity: "WARNING".to_owned(),
            message: "permission denied to vacuum \"orders\", skipping it".to_owned(),
            code: None,
            unit: None,
        })])
        .await;

        assert_eq!(notes[0].level, MaintenanceNoteLevel::Warning);
    }

    #[test]
    fn a_mysql_error_row_is_a_problem_and_a_status_row_is_info() {
        assert_eq!(mysql_level(Some("Error")), MaintenanceNoteLevel::Problem);
        assert_eq!(mysql_level(Some("warning")), MaintenanceNoteLevel::Warning);
        assert_eq!(mysql_level(Some("status")), MaintenanceNoteLevel::Info);
        assert_eq!(mysql_level(Some("note")), MaintenanceNoteLevel::Info);
        assert_eq!(mysql_level(None), MaintenanceNoteLevel::Info);
    }

    #[test]
    fn a_postgres_warning_is_a_warning_and_info_is_info() {
        assert_eq!(notice_level("WARNING"), MaintenanceNoteLevel::Warning);
        assert_eq!(notice_level("INFO"), MaintenanceNoteLevel::Info);
        assert_eq!(notice_level("NOTICE"), MaintenanceNoteLevel::Info);
    }
}
