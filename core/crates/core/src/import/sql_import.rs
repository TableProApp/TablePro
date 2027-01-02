use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::bytes::Bytes;
use tokio_util::sync::CancellationToken;

use crate::call_options::CallOptions;
use crate::copy_in::{CopyInPiece, CopyInSummary};
use crate::dialect::SqlDialect;
use crate::dump::DumpDialect;
use crate::editor_session::EditorSession;
use crate::error::DriverError;
use crate::result_event::{ResultEvent, RunEnd};
use crate::result_sink::{ResultSink, SinkFlow};
use crate::row_limit::RowLimit;
use crate::run_options::RunOptions;
use crate::sql_syntax::script::{
    LexicalSettings, RefusedUnit, ScriptPlan, ScriptTokenKind, ScriptUnit, ScriptUnitKind, TransactionControl,
    transaction_control,
};
use crate::sql_syntax::{SqlGrammar, with_ascii_letters};
use crate::timeout_phase::TimeoutPhase;
use crate::transaction_state::TransactionState;
use crate::user_sql::UserSql;
use crate::value::Value;

use super::sql_file::{SqlFileError, SqlFileReader};

/// Failures a report keeps with their text. A run that continues past
/// errors counts the rest.
pub const MAX_KEPT_FAILURES: usize = 1_000;

/// Characters of a failed statement a report keeps.
const KEPT_STATEMENT_CHARS: usize = 2_000;

/// Units read ahead of the one running.
const UNITS_AHEAD: usize = 8;

/// Pieces of COPY rows handed to the session ahead of the one it sends.
const PIECES_AHEAD: usize = 2;

/// How long a rollback or commit after the file may take.
const FINISH_DEADLINE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqlImportErrorPolicy {
    /// Stop at the first statement that fails, as the mysql client and
    /// psql with `ON_ERROR_STOP` do.
    Stop,
    /// Note it and go on, as `mysql --force` does.
    Continue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqlImportOptions {
    pub on_error: SqlImportErrorPolicy,
    /// Run the whole file as one transaction, on an engine whose DDL rolls
    /// back. Only with `Stop`: a statement that failed leaves a
    /// PostgreSQL transaction refusing the rest.
    pub one_transaction: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SqlImportProgress {
    /// Bytes of the file read, before any gunzip.
    pub bytes_read: u64,
    pub statements: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SqlImportFailure {
    pub line: u64,
    pub statement: String,
    pub fault: SqlImportFault,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SqlImportFault {
    /// The server refused the statement.
    Statement(DriverError),
    /// A line nothing here can run.
    Refused(RefusedUnit),
    /// The file ends the transaction the import runs it in, with a
    /// ROLLBACK that would undo everything before it, or a SQL Server
    /// COMMIT or ROLLBACK that leaves the rest outside it.
    FileEndsTransaction,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SqlImportEnd {
    Completed,
    /// A statement failed and the import stopped there.
    Stopped,
    Cancelled,
    File(SqlFileError),
    /// The editor session itself failed, as on a lost connection.
    Session(DriverError),
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransactionOutcome {
    /// Every statement committed as it ran, or the file's own
    /// transactions decided.
    AsWritten,
    Committed,
    RolledBack,
    /// The file left a transaction of its own open, and it was rolled
    /// back, as a client closing its connection does.
    OpenRolledBack,
    /// The commit or rollback failed, so what the server kept is unknown.
    Unknown(DriverError),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SqlImportReport {
    pub end: SqlImportEnd,
    /// Statements the server ran, each `GO n` repeat counted.
    pub statements: u64,
    /// Lines passed over: psql-only lines, and the file's own transaction
    /// statements inside the import's transaction.
    pub skipped: u64,
    pub failures: Vec<SqlImportFailure>,
    pub failed: u64,
    pub transaction: TransactionOutcome,
    pub elapsed: Duration,
}

/// Run a SQL file on `editor`, a unit at a time, as the engine's own
/// client would.
///
/// The file is read on a blocking thread a piece at a time and never held
/// whole. `editor` should be a session of the import's own, so what the
/// file sets on its session stays there.
pub async fn run_sql_import(
    editor: &dyn EditorSession,
    dialect: &dyn SqlDialect,
    file: Box<dyn Read + Send>,
    options: SqlImportOptions,
    progress: &mut (dyn FnMut(SqlImportProgress) + Send),
    cancel: &CancellationToken,
) -> SqlImportReport {
    let started = Instant::now();
    let grammar = dialect.grammar();
    let settings = session_settings(editor, grammar, cancel).await;
    let reader = SqlFileReader::new(file, grammar).with_settings(settings);
    let mut file = FileUnits::start(reader);
    let transaction = dialect.dump().filter(|dump| {
        options.one_transaction && dump.transactional_ddl() && options.on_error == SqlImportErrorPolicy::Stop
    });
    let mut run = Run::new(editor, grammar, options.on_error, transaction.is_some());
    let confined = run.confine(dialect.untrusted_script_preamble(), cancel).await;
    let opening = match transaction {
        _ if !confined => Opening {
            opened: false,
            began: false,
            first: None,
        },
        Some(dump) => run.open(dump, &mut file.units, cancel).await,
        None => Opening {
            opened: true,
            began: false,
            first: None,
        },
    };
    if opening.opened {
        run.units(&mut file, opening.first, progress, cancel).await;
    }
    let bytes_read = file.finish().await;
    // Stop pressed as the last statement finished can lose the race with
    // the end of the file, and must not commit.
    if cancel.is_cancelled() && matches!(run.report.end, SqlImportEnd::Completed) {
        run.report.end = SqlImportEnd::Cancelled;
    }
    run.report.transaction = run.close(transaction, opening.began, dialect).await;
    run.report.elapsed = started.elapsed();
    progress(SqlImportProgress {
        bytes_read,
        statements: run.report.statements,
        failed: run.report.failed,
    });
    run.report
}

type FileUnit = Result<ScriptUnit, SqlFileError>;

/// The file's units as a blocking thread reads them, a few ahead of the
/// statement running.
struct FileUnits {
    units: mpsc::Receiver<FileUnit>,
    consumed: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    reading: tokio::task::JoinHandle<()>,
}

impl FileUnits {
    fn start(reader: SqlFileReader) -> Self {
        let consumed = reader.consumed();
        let stop = reader.stop();
        let (sender, units) = mpsc::channel(UNITS_AHEAD);
        let reading = tokio::task::spawn_blocking(move || {
            for unit in reader {
                if sender.blocking_send(unit).is_err() {
                    return;
                }
            }
        });
        Self {
            units,
            consumed,
            stop,
            reading,
        }
    }

    fn progress(&self, report: &SqlImportReport) -> SqlImportProgress {
        SqlImportProgress {
            bytes_read: self.consumed.load(Ordering::Relaxed),
            statements: report.statements,
            failed: report.failed,
        }
    }

    /// Stop the reading thread, wait for it, and give the bytes it read.
    async fn finish(self) -> u64 {
        let Self {
            units,
            consumed,
            stop,
            reading,
        } = self;
        stop.store(true, Ordering::Relaxed);
        drop(units);
        let _ = reading.await;
        consumed.load(Ordering::Relaxed)
    }
}

/// Whether the import's transaction opened, and a unit read to decide
/// that, still to run.
struct Opening {
    opened: bool,
    began: bool,
    first: Option<FileUnit>,
}

struct Run<'a> {
    editor: &'a dyn EditorSession,
    grammar: SqlGrammar,
    policy: SqlImportErrorPolicy,
    wrapped: bool,
    /// The file's own code closed the import's transaction, so what ran
    /// before is kept.
    ended_by_file: bool,
    /// A SQL Server batch that ran a procedure or a string failed: it may
    /// have committed before the error rolled back what followed.
    uncertain: Option<DriverError>,
    report: SqlImportReport,
}

enum Fault {
    Statement(DriverError),
    Cancelled,
    Session(DriverError),
}

impl<'a> Run<'a> {
    fn new(editor: &'a dyn EditorSession, grammar: SqlGrammar, policy: SqlImportErrorPolicy, wrapped: bool) -> Self {
        Self {
            editor,
            grammar,
            policy,
            wrapped,
            ended_by_file: false,
            uncertain: None,
            report: SqlImportReport {
                end: SqlImportEnd::Completed,
                statements: 0,
                skipped: 0,
                failures: Vec::new(),
                failed: 0,
                transaction: TransactionOutcome::AsWritten,
                elapsed: Duration::ZERO,
            },
        }
    }

    // Nothing of the file runs unless every statement took.
    async fn confine(&mut self, preamble: &[&str], cancel: &CancellationToken) -> bool {
        for statement in preamble {
            if let Err(fault) = self.execute(statement, cancel).await {
                self.fail_on_setup(statement, fault);
                return false;
            }
        }
        true
    }

    /// Open the import's transaction. SQLite takes `foreign_keys` only
    /// outside a transaction, so a file that opens with it off, as a dump
    /// does, has it run first; another first unit is handed back.
    async fn open(
        &mut self,
        dump: &dyn DumpDialect,
        units: &mut mpsc::Receiver<FileUnit>,
        cancel: &CancellationToken,
    ) -> Opening {
        let mut first = None;
        if self.grammar == SqlGrammar::Sqlite {
            first = units.recv().await;
            if let Some(Ok(unit)) = &first
                && foreign_keys_off(&unit.text)
            {
                match self.execute(&unit.text, cancel).await {
                    Ok(()) => {
                        self.report.statements += 1;
                        first = None;
                    }
                    Err(fault) => {
                        self.fail_on_setup(&unit.text, fault);
                        return Opening {
                            opened: false,
                            began: false,
                            first: None,
                        };
                    }
                }
            }
        }
        let mut began = false;
        for statement in std::iter::once(dump.begin()).chain(dump.after_begin().iter().copied()) {
            if let Err(fault) = self.execute(statement, cancel).await {
                self.fail_on_setup(statement, fault);
                return Opening {
                    opened: false,
                    began,
                    first,
                };
            }
            began = true;
        }
        Opening {
            opened: true,
            began,
            first,
        }
    }

    /// Run the file's units until it ends, a unit stops the import or
    /// Stop is pressed.
    async fn units(
        &mut self,
        file: &mut FileUnits,
        mut first: Option<FileUnit>,
        progress: &mut (dyn FnMut(SqlImportProgress) + Send),
        cancel: &CancellationToken,
    ) {
        while matches!(self.report.end, SqlImportEnd::Completed) {
            let next = match first.take() {
                Some(unit) => Some(unit),
                None => tokio::select! {
                    () = cancel.cancelled() => {
                        self.report.end = SqlImportEnd::Cancelled;
                        break;
                    }
                    next = file.units.recv() => next,
                },
            };
            let Some(next) = next else {
                break;
            };
            match next {
                Ok(unit) if unit.kind == ScriptUnitKind::CopyFromStdin => {
                    first = self.copy(unit, file, progress, cancel).await.map(Ok);
                }
                Ok(unit) => self.unit(unit, cancel).await,
                Err(error) => self.report.end = SqlImportEnd::File(error),
            }
            progress(file.progress(&self.report));
        }
    }

    /// Run a `COPY ... FROM STDIN` with the rows after it, sent on as the
    /// file is read. It counts as one statement, and one that fails loses
    /// its whole block, as in psql. Returns a unit it read past its rows,
    /// which runs next.
    async fn copy(
        &mut self,
        unit: ScriptUnit,
        file: &mut FileUnits,
        progress: &mut (dyn FnMut(SqlImportProgress) + Send),
        cancel: &CancellationToken,
    ) -> Option<ScriptUnit> {
        if cancel.is_cancelled() {
            self.report.end = SqlImportEnd::Cancelled;
            return None;
        }
        let (sender, rows) = mpsc::channel(PIECES_AHEAD);
        let editor = self.editor;
        let copying = editor.copy_in(
            UserSql::new(unit.text.as_str()),
            rows,
            RunOptions::new(cancel.child_token()),
        );
        let feeding = feed(file, sender, &self.report, progress, cancel);
        let (copied, fed) = tokio::join!(copying, feeding);
        let (rows_left, past_rows) = match fed {
            Fed::Cancelled => {
                self.report.end = SqlImportEnd::Cancelled;
                return None;
            }
            Fed::File(error) => {
                self.report.end = SqlImportEnd::File(error);
                return None;
            }
            Fed::Ended => (false, None),
            Fed::Refused { rows_left } => (rows_left, None),
            Fed::Unfinished(past_rows) => (false, past_rows),
        };
        match copy_answer(copied) {
            CopyAnswer::Done => self.report.statements += 1,
            CopyAnswer::Failed(error) => {
                self.failure(&unit, SqlImportFault::Statement(error));
                if rows_left && matches!(self.report.end, SqlImportEnd::Completed) {
                    return self.skip_rows(file, progress, cancel).await;
                }
            }
            CopyAnswer::Ends(end) => self.report.end = end,
        }
        past_rows
    }

    /// Pass over the rest of the rows of a COPY that failed before it
    /// took them all, up to their end. Returns a unit that is not one of
    /// them.
    async fn skip_rows(
        &mut self,
        file: &mut FileUnits,
        progress: &mut (dyn FnMut(SqlImportProgress) + Send),
        cancel: &CancellationToken,
    ) -> Option<ScriptUnit> {
        loop {
            let next = tokio::select! {
                () = cancel.cancelled() => {
                    self.report.end = SqlImportEnd::Cancelled;
                    return None;
                }
                next = file.units.recv() => next,
            };
            progress(file.progress(&self.report));
            match next {
                Some(Ok(unit)) if unit.kind == ScriptUnitKind::CopyData => {}
                Some(Ok(unit)) if unit.kind == ScriptUnitKind::CopyEnd => return None,
                Some(Ok(unit)) => return Some(unit),
                None => return None,
                Some(Err(error)) => {
                    self.report.end = SqlImportEnd::File(error);
                    return None;
                }
            }
        }
    }

    /// Commit or roll back the import's transaction, as the run ended, or
    /// roll back one the file left open.
    async fn close(
        &mut self,
        transaction: Option<&dyn DumpDialect>,
        began: bool,
        dialect: &dyn SqlDialect,
    ) -> TransactionOutcome {
        match transaction {
            Some(_) if self.ended_by_file => TransactionOutcome::AsWritten,
            Some(dump) if began => match self.report.end {
                SqlImportEnd::Completed => match self.finish(dump.commit(), TransactionOutcome::Committed).await {
                    // A SQL Server file that opened a transaction of its own
                    // and never committed it leaves one open past the
                    // import's COMMIT, which closing the session would roll
                    // back.
                    TransactionOutcome::Committed if self.open_state().await == Some(true) => {
                        self.report.end = SqlImportEnd::Stopped;
                        self.finish(dump.rollback(), TransactionOutcome::OpenRolledBack).await
                    }
                    outcome => outcome,
                },
                // SQL Server's XACT_ABORT has already rolled back after an
                // error, and a ROLLBACK then would fail for want of one.
                _ => match self.open_state().await {
                    Some(false) => match self.uncertain.take() {
                        Some(error) => TransactionOutcome::Unknown(error),
                        None => TransactionOutcome::RolledBack,
                    },
                    Some(true) | None => self.finish(dump.rollback(), TransactionOutcome::RolledBack).await,
                },
            },
            Some(_) => TransactionOutcome::AsWritten,
            None => match self.open_state().await == Some(true) {
                true => {
                    let rollback = dialect.dump().map_or("ROLLBACK", |dump| dump.rollback());
                    match self.finish(rollback, TransactionOutcome::OpenRolledBack).await {
                        TransactionOutcome::OpenRolledBack if matches!(self.report.end, SqlImportEnd::Completed) => {
                            self.report.end = SqlImportEnd::Stopped;
                            TransactionOutcome::OpenRolledBack
                        }
                        outcome => outcome,
                    }
                }
                false => TransactionOutcome::AsWritten,
            },
        }
    }

    async fn unit(&mut self, unit: ScriptUnit, cancel: &CancellationToken) {
        let refused = match &unit.kind {
            ScriptUnitKind::ClientOnly => {
                self.report.skipped += 1;
                return;
            }
            ScriptUnitKind::Refused(refused) => Some(refused.clone()),
            ScriptUnitKind::Run => None,
            // Rows come only after their COPY, which `copy` reads to their
            // end.
            ScriptUnitKind::CopyFromStdin | ScriptUnitKind::CopyData | ScriptUnitKind::CopyEnd => return,
        };
        if let Some(refused) = refused {
            self.failure(&unit, SqlImportFault::Refused(refused));
            return;
        }
        if self.wrapped
            && matches!(
                self.grammar.lexes_like(),
                SqlGrammar::PostgreSql | SqlGrammar::Sqlite | SqlGrammar::DuckDb
            )
        {
            match transaction_control(&unit.text, self.grammar) {
                Some(TransactionControl::Begin | TransactionControl::Commit) => {
                    self.report.skipped += 1;
                    return;
                }
                Some(TransactionControl::Rollback) => {
                    self.failure(&unit, SqlImportFault::FileEndsTransaction);
                    self.report.end = SqlImportEnd::Stopped;
                    return;
                }
                None => {}
            }
        }
        // A SQL Server batch can hold a COMMIT or ROLLBACK among other
        // statements, or run one from a string; either would end the
        // import's transaction and leave what came before it kept. A
        // PostgreSQL PREPARE TRANSACTION hands it to two-phase commit.
        let ends = |text: &str| ends_transaction(text, self.grammar) || two_phase(text, self.grammar);
        if self.wrapped
            && (ends(&unit.text) || with_ascii_letters(&unit.text, self.grammar).is_some_and(|read| ends(&read)))
        {
            self.failure(&unit, SqlImportFault::FileEndsTransaction);
            self.report.end = SqlImportEnd::Stopped;
            return;
        }
        for _ in 0..unit.repeat.max(1) {
            match self.execute(&unit.text, cancel).await {
                Ok(()) => self.report.statements += 1,
                Err(Fault::Statement(error)) => {
                    if self.wrapped && runs_other_code(&unit.text, self.grammar) {
                        self.uncertain = Some(error.clone());
                    }
                    self.failure(&unit, SqlImportFault::Statement(error));
                    return;
                }
                Err(Fault::Cancelled) => {
                    self.report.end = SqlImportEnd::Cancelled;
                    return;
                }
                Err(Fault::Session(error)) => {
                    self.report.end = SqlImportEnd::Session(error);
                    return;
                }
            }
        }
        // A procedure or a string the batch runs can COMMIT where the
        // batch's text does not show it. The session says whether the
        // import's transaction is still there.
        if self.wrapped && runs_other_code(&unit.text, self.grammar) && self.open_state().await == Some(false) {
            self.ended_by_file = true;
            self.failure(&unit, SqlImportFault::FileEndsTransaction);
            self.report.end = SqlImportEnd::Stopped;
        }
    }

    fn failure(&mut self, unit: &ScriptUnit, fault: SqlImportFault) {
        self.report.failed += 1;
        if self.report.failures.len() < MAX_KEPT_FAILURES {
            self.report.failures.push(SqlImportFailure {
                line: unit.line,
                statement: unit.text.chars().take(KEPT_STATEMENT_CHARS).collect(),
                fault,
            });
        }
        if self.policy == SqlImportErrorPolicy::Stop {
            self.report.end = SqlImportEnd::Stopped;
        }
    }

    fn fail_on_setup(&mut self, statement: &str, fault: Fault) {
        self.report.end = match fault {
            Fault::Statement(error) => {
                self.report.failed += 1;
                self.report.failures.push(SqlImportFailure {
                    line: 0,
                    statement: statement.to_owned(),
                    fault: SqlImportFault::Statement(error),
                });
                SqlImportEnd::Stopped
            }
            Fault::Cancelled => SqlImportEnd::Cancelled,
            Fault::Session(error) => SqlImportEnd::Session(error),
        };
    }

    async fn execute(&self, sql: &str, cancel: &CancellationToken) -> Result<(), Fault> {
        if cancel.is_cancelled() {
            return Err(Fault::Cancelled);
        }
        // The rows go nowhere, but a limit would stop a statement early on
        // an engine that reads through a cursor, and with it what it does.
        let options = RunOptions::new(cancel.child_token()).with_row_limit(RowLimit::LARGEST);
        match self.editor.run(UserSql::new(sql), options, Box::new(Discard)).await {
            Ok(summary) => match summary.end {
                RunEnd::Completed => Ok(()),
                RunEnd::Failed(error) => Err(Fault::Statement(error)),
                RunEnd::Cancelled => Err(Fault::Cancelled),
                RunEnd::TimedOut { server_cancelled } => Err(Fault::Statement(DriverError::Timeout {
                    phase: TimeoutPhase::Statement,
                    server_cancelled,
                })),
            },
            Err(error) => Err(Fault::Session(error)),
        }
    }

    /// Run the commit or rollback that closes the import, past a stop.
    async fn finish(&mut self, sql: &str, done: TransactionOutcome) -> TransactionOutcome {
        let cancel = CancellationToken::new();
        let watchdog = cancel.clone();
        let deadline = tokio::time::sleep(FINISH_DEADLINE);
        let outcome = tokio::select! {
            outcome = self.execute(sql, &cancel) => outcome,
            () = deadline => {
                watchdog.cancel();
                Err(Fault::Cancelled)
            }
        };
        match outcome {
            Ok(()) => done,
            Err(Fault::Statement(error) | Fault::Session(error)) => {
                if matches!(self.report.end, SqlImportEnd::Completed) {
                    self.report.end = SqlImportEnd::Stopped;
                }
                TransactionOutcome::Unknown(error)
            }
            Err(Fault::Cancelled) => {
                if matches!(self.report.end, SqlImportEnd::Completed) {
                    self.report.end = SqlImportEnd::Stopped;
                }
                TransactionOutcome::Unknown(DriverError::Cancelled)
            }
        }
    }

    /// Whether a transaction is open on the session, where the engine
    /// can tell.
    async fn open_state(&self) -> Option<bool> {
        let options = CallOptions::new(
            Some(tokio::time::Instant::now() + FINISH_DEADLINE),
            CancellationToken::new(),
        );
        match self.editor.transaction_state(options).await {
            Ok(TransactionState::InTransaction | TransactionState::Failed) => Some(true),
            Ok(TransactionState::Idle) => Some(false),
            Ok(TransactionState::Unknown) | Err(_) => None,
        }
    }
}

/// How handing a COPY its rows ended.
enum Fed {
    /// Every row went, and then the end.
    Ended,
    /// The session stopped taking rows. `rows_left` once the file still
    /// holds some of them, false when the refused piece was their end.
    Refused {
        rows_left: bool,
    },
    Cancelled,
    File(SqlFileError),
    /// The file's units stopped short of the end of the rows, with the
    /// unit read in their place.
    Unfinished(Option<ScriptUnit>),
}

/// Hand the session the rows that follow a COPY, a piece at a time, up to
/// their end. Dropping `sender` before the end abandons the copy.
async fn feed(
    file: &mut FileUnits,
    sender: mpsc::Sender<CopyInPiece>,
    report: &SqlImportReport,
    progress: &mut (dyn FnMut(SqlImportProgress) + Send),
    cancel: &CancellationToken,
) -> Fed {
    loop {
        let next = tokio::select! {
            biased;
            () = cancel.cancelled() => return Fed::Cancelled,
            next = file.units.recv() => next,
        };
        let piece = match next {
            Some(Ok(unit)) if unit.kind == ScriptUnitKind::CopyData => CopyInPiece::Data(Bytes::from(unit.text)),
            Some(Ok(unit)) if unit.kind == ScriptUnitKind::CopyEnd => CopyInPiece::End,
            Some(Ok(unit)) => return Fed::Unfinished(Some(unit)),
            None => return Fed::Unfinished(None),
            Some(Err(error)) => return Fed::File(error),
        };
        let last = piece == CopyInPiece::End;
        let sent = tokio::select! {
            biased;
            () = cancel.cancelled() => return Fed::Cancelled,
            sent = sender.send(piece) => sent,
        };
        progress(file.progress(report));
        match (sent, last) {
            (Err(_), last) => return Fed::Refused { rows_left: !last },
            (Ok(()), true) => return Fed::Ended,
            (Ok(()), false) => {}
        }
    }
}

/// What a copy's answer means to the import.
enum CopyAnswer {
    Done,
    /// A failure the error policy decides on.
    Failed(DriverError),
    Ends(SqlImportEnd),
}

fn copy_answer(copied: Result<CopyInSummary, DriverError>) -> CopyAnswer {
    match copied {
        Ok(summary) => match summary.end {
            RunEnd::Completed => CopyAnswer::Done,
            RunEnd::Failed(error) => CopyAnswer::Failed(error),
            RunEnd::TimedOut { server_cancelled } => CopyAnswer::Failed(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled,
            }),
            RunEnd::Cancelled => CopyAnswer::Ends(SqlImportEnd::Cancelled),
        },
        // The session cannot send COPY data, which fails this statement,
        // not the session.
        Err(error @ DriverError::Unsupported { .. }) => CopyAnswer::Failed(error),
        Err(error) => CopyAnswer::Ends(SqlImportEnd::Session(error)),
    }
}

/// How the session reads a backslash in a string as the import starts.
/// The server's configuration decides it, and a file need not set it:
/// MySQL's `NO_BACKSLASH_ESCAPES` and PostgreSQL's
/// `standard_conforming_strings`. The default when the read fails.
async fn session_settings(
    editor: &dyn EditorSession,
    grammar: SqlGrammar,
    cancel: &CancellationToken,
) -> LexicalSettings {
    let default = LexicalSettings::default_for(grammar);
    let (query, escapes): (&str, fn(&str) -> bool) = match grammar.lexes_like() {
        SqlGrammar::MySql => ("SELECT @@SESSION.sql_mode", |mode| {
            !mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES")
        }),
        SqlGrammar::PostgreSql => ("SHOW standard_conforming_strings", |value| {
            value.trim().eq_ignore_ascii_case("off")
        }),
        _ => return default,
    };
    let seen = Arc::new(Mutex::new(None));
    let sink = FirstText {
        seen: Arc::clone(&seen),
    };
    let options = RunOptions::new(cancel.child_token());
    let ran = editor.run(UserSql::new(query), options, Box::new(sink)).await;
    if !matches!(ran.map(|summary| summary.end), Ok(RunEnd::Completed)) {
        return default;
    }
    let value = seen.lock().ok().and_then(|mut seen| seen.take());
    match value {
        Some(value) => LexicalSettings {
            backslash_escapes: escapes(&value),
        },
        None => default,
    }
}

/// The first value of the first row, as text.
struct FirstText {
    seen: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ResultSink for FirstText {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        if let ResultEvent::Rows(batch) = event {
            let text = (!batch.is_empty())
                .then(|| batch.value(0, 0))
                .and_then(|value| match value {
                    Value::Text(text) => Some(text),
                    Value::Bytes(bytes) => String::from_utf8(bytes).ok(),
                    _ => None,
                });
            if let (Some(text), Ok(mut seen)) = (text, self.seen.lock())
                && seen.is_none()
            {
                *seen = Some(text);
            }
        }
        SinkFlow::Continue
    }
}

/// `PRAGMA foreign_keys = OFF`, however it is spelled.
fn foreign_keys_off(text: &str) -> bool {
    let compact: String = text
        .chars()
        .filter(|character| !character.is_whitespace() && *character != ';')
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        compact.as_str(),
        "pragmaforeign_keys=off" | "pragmaforeign_keys=0" | "pragmaforeign_keys=false" | "pragmaforeign_keys=no"
    )
}

/// Whether a SQL Server batch runs a COMMIT or ROLLBACK. A batch that
/// makes a procedure, function or trigger only stores its body. One that
/// builds the statement in a string and runs it is not seen here.
/// PostgreSQL, SQLite and DuckDB send a statement at a time, each told
/// apart by `transaction_control` before it runs.
fn ends_transaction(text: &str, grammar: SqlGrammar) -> bool {
    if grammar.lexes_like() != SqlGrammar::MsSql {
        return false;
    }
    let plan = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    let words: Vec<String> = plan
        .tokens(0..text.len())
        .filter(|token| token.kind == ScriptTokenKind::Word)
        .filter_map(|token| text.get(token.range).map(str::to_ascii_uppercase))
        .collect();
    let module = words.first().is_some_and(|word| word == "CREATE" || word == "ALTER")
        && words
            .iter()
            .skip(1)
            .take(3)
            .any(|word| matches!(word.as_str(), "PROC" | "PROCEDURE" | "FUNCTION" | "TRIGGER"));
    !module && words.iter().any(|word| word == "COMMIT" || word == "ROLLBACK")
}

/// Whether a SQL Server batch runs a procedure or a string, whose code
/// the batch's text does not hold.
fn runs_other_code(text: &str, grammar: SqlGrammar) -> bool {
    if grammar.lexes_like() != SqlGrammar::MsSql {
        return false;
    }
    let plan = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    plan.tokens(0..text.len())
        .filter(|token| token.kind == ScriptTokenKind::Word)
        .filter_map(|token| text.get(token.range))
        .any(|word| {
            ["EXEC", "EXECUTE", "sp_executesql"]
                .iter()
                .any(|wanted| word.eq_ignore_ascii_case(wanted))
        })
}

/// PostgreSQL's PREPARE TRANSACTION, COMMIT PREPARED or ROLLBACK
/// PREPARED, which take a transaction out of the session.
fn two_phase(text: &str, grammar: SqlGrammar) -> bool {
    if grammar.lexes_like() != SqlGrammar::PostgreSql {
        return false;
    }
    let plan = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    let words: Vec<String> = plan
        .tokens(0..text.len())
        .filter(|token| !token.kind.is_trivia())
        .take(2)
        .filter_map(|token| text.get(token.range).map(str::to_ascii_uppercase))
        .collect();
    matches!(
        words.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
        ["PREPARE", "TRANSACTION"] | ["COMMIT" | "ROLLBACK", "PREPARED"]
    )
}

/// The import keeps no rows: a dump's SELECTs, such as `setval`, are run
/// for what they do.
struct Discard;

#[async_trait]
impl ResultSink for Discard {
    async fn accept(&mut self, _event: ResultEvent) -> SinkFlow {
        SinkFlow::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_turning_foreign_keys_off_is_told_from_other_pragmas() {
        assert!(foreign_keys_off("PRAGMA foreign_keys=OFF"));
        assert!(foreign_keys_off("pragma foreign_keys = 0;"));
        assert!(!foreign_keys_off("PRAGMA foreign_keys=ON"));
        assert!(!foreign_keys_off("PRAGMA defer_foreign_keys=OFF"));
    }

    #[test]
    fn a_batch_that_runs_a_procedure_or_a_string_is_found() {
        let ms = SqlGrammar::MsSql;

        assert!(runs_other_code(
            "INSERT INTO t VALUES (1); EXEC(N'COMMIT TRANSACTION')",
            ms
        ));
        assert!(runs_other_code("execute app.load_rows", ms));
        assert!(runs_other_code("EXEC sys.sp_executesql N'COMMIT'", ms));
        assert!(!runs_other_code("INSERT INTO t VALUES (N'EXEC')", ms));
        assert!(!runs_other_code("EXEC p", SqlGrammar::PostgreSql));
    }

    #[test]
    fn a_commit_in_letters_a_server_folds_is_a_commit() {
        let control = |text| transaction_control(text, SqlGrammar::CockroachDb);

        assert_eq!(control("COMM\u{131}T"), Some(TransactionControl::Commit));
        assert_eq!(control("BEG\u{130}N"), Some(TransactionControl::Begin));
        assert_eq!(control("ROLLBAC\u{212a}"), Some(TransactionControl::Rollback));
        assert_eq!(control("SELECT 'COMM\u{131}T'"), None);
    }

    #[test]
    fn a_two_phase_command_is_told_from_a_prepared_statement() {
        let pg = SqlGrammar::PostgreSql;

        assert!(two_phase("PREPARE TRANSACTION 'load'", pg));
        assert!(two_phase("commit prepared 'load'", pg));
        assert!(two_phase("ROLLBACK PREPARED 'load'", pg));
        assert!(!two_phase("PREPARE fetch_one AS SELECT 1", pg));
        assert!(!two_phase("COMMIT", pg));
        assert!(!two_phase("PREPARE TRANSACTION 'load'", SqlGrammar::MySql));
    }

    #[test]
    fn a_sql_server_batch_that_ends_a_transaction_is_found_before_it_runs() {
        let ms = SqlGrammar::MsSql;

        assert!(ends_transaction("DELETE FROM t; COMMIT; BEGIN TRANSACTION;", ms));
        assert!(ends_transaction("rollback tran", ms));
        assert!(!ends_transaction("INSERT INTO t VALUES (N'commitment', N'COMMIT')", ms));
        assert!(!ends_transaction("CREATE PROCEDURE p AS BEGIN COMMIT END", ms));
        assert!(!ends_transaction(
            "CREATE OR ALTER TRIGGER t ON x AFTER INSERT AS ROLLBACK",
            ms
        ));
        assert!(!ends_transaction("COMMIT", SqlGrammar::PostgreSql));
    }
}
