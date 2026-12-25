//! PostgreSQL `EXPLAIN (FORMAT JSON)` execution, statement selection, and
//! plan rendering inside the SQL editor's results pane.

mod plan_view;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use gtk4::prelude::*;
use tablepro_core::export::value_to_text;
use tablepro_core::plan::{ExplainVariant, collect_plan_text, parse};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::ScriptTokenKind;
use tablepro_core::{
    DriverError, DriverRegistry, EditorSessionState, QueryTimeout, ResultEvent, ResultSink, RunEnd, RunOptions,
    SinkFlow, UserSql,
};
use tablepro_session::{MonitorSignal, Session};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) use self::plan_view::build_plan_page;
use super::editor_session_slot::{AcquireError, EditorSessionSlot, close_quietly, transaction_open};
use super::run_log::{BatchReport, EntryKind, RunEvent, TimeLimit, Verdict};
use super::statement_cursor;

/// Only PostgreSQL's non-executing `EXPLAIN (FORMAT JSON)` variant is exposed
/// in this slice; other engines and `EXPLAIN ANALYZE` come in follow-up PRs.
pub(crate) fn postgres_explain_variant(drivers: &DriverRegistry, driver_id: &str) -> Option<&'static ExplainVariant> {
    if driver_id != "postgres" {
        return None;
    }
    drivers
        .get(driver_id)?
        .explain_variants()
        .iter()
        .find(|variant| !variant.runs_statement())
}

/// The statement to explain: the non-blank selection, or the statement under
/// the cursor, with trailing semicolons trimmed.
pub(crate) fn statement_for_explain(buffer: &gtk4::TextBuffer, grammar: SqlGrammar) -> Option<String> {
    let raw = if let Some((start, end)) = buffer.selection_bounds() {
        let selected = buffer.text(&start, &end, false).to_string();
        if !selected.trim().is_empty() {
            selected
        } else {
            statement_at_cursor(buffer, grammar)?
        }
    } else {
        statement_at_cursor(buffer, grammar)?
    };
    let trimmed = trim_trailing_semicolons(&raw, grammar);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn trim_trailing_semicolons(sql: &str, grammar: SqlGrammar) -> &str {
    let trimmed = sql.trim();
    if !grammar.is_sql() {
        return trimmed;
    }
    let mut end = trimmed.len();
    let plan = statement_cursor::plan_for(trimmed, grammar);
    let tokens: Vec<_> = plan.tokens(0..trimmed.len()).collect();
    for token in tokens.iter().rev() {
        if token.kind.is_trivia() {
            continue;
        }
        if token.kind == ScriptTokenKind::Semicolon {
            end = token.range.start;
            continue;
        }
        break;
    }
    trimmed.get(..end).unwrap_or(trimmed).trim_end()
}

fn statement_at_cursor(buffer: &gtk4::TextBuffer, grammar: SqlGrammar) -> Option<String> {
    let text = super::buffer_text(buffer);
    let plan = statement_cursor::plan_for(&text, grammar);
    let cursor = usize::try_from(buffer.iter_at_mark(&buffer.get_insert()).offset()).unwrap_or_default();
    let (start, end) = statement_cursor::statement_bounds_at(buffer, &plan, &text, cursor)?;
    Some(buffer.text(&start, &end, false).to_string())
}

/// Inputs for running one EXPLAIN statement on the tab's editor session.
pub(crate) struct ExplainRequest {
    pub session: Arc<Session>,
    pub slot: Arc<EditorSessionSlot>,
    pub variant: &'static ExplainVariant,
    pub statement: String,
    pub statement_timeout: Option<Duration>,
    pub editor_timeout: QueryTimeout,
    pub close_timeout: Duration,
    pub cancel: CancellationToken,
    pub events: mpsc::Sender<RunEvent>,
}

/// Collected output from the first result set of an EXPLAIN run.
#[derive(Default)]
struct PlanCollected {
    rows: Vec<Vec<String>>,
    truncated: bool,
}

/// Collects the first result set as tab-separated cell text for plan parsers.
struct PlanSink {
    collected: Arc<Mutex<PlanCollected>>,
    in_first_set: bool,
    finished_first_set: bool,
}

impl PlanSink {
    fn new(collected: Arc<Mutex<PlanCollected>>) -> Self {
        Self {
            collected,
            in_first_set: false,
            finished_first_set: false,
        }
    }
}

#[async_trait]
impl ResultSink for PlanSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        match event {
            ResultEvent::ResultSetStarted { .. } => {
                if !self.finished_first_set && !self.in_first_set {
                    self.in_first_set = true;
                }
            }
            ResultEvent::Rows(batch) => {
                if self.in_first_set {
                    let mut out = self.collected.lock().unwrap_or_else(PoisonError::into_inner);
                    for row in batch.into_rows() {
                        let cells = row
                            .iter()
                            .map(|value| value_to_text(value).unwrap_or_default())
                            .collect();
                        out.rows.push(cells);
                    }
                }
            }
            ResultEvent::RowLimitReached { .. } | ResultEvent::ByteLimitReached { .. } => {
                if self.in_first_set {
                    self.collected.lock().unwrap_or_else(PoisonError::into_inner).truncated = true;
                }
            }
            ResultEvent::ResultSetFinished { .. } => {
                if self.in_first_set {
                    self.in_first_set = false;
                    self.finished_first_set = true;
                }
            }
            ResultEvent::ColumnsResolved { .. }
            | ResultEvent::CommandCompleted { .. }
            | ResultEvent::Notice(_)
            | ResultEvent::NoticeLimitReached { .. } => {}
        }
        SinkFlow::Continue
    }
}

/// Run an EXPLAIN variant on the tab's editor session and emit one results entry.
pub(crate) async fn run_explain_in_tab(request: ExplainRequest) {
    let ExplainRequest {
        session,
        slot,
        variant,
        statement,
        statement_timeout,
        editor_timeout,
        close_timeout,
        cancel,
        events,
    } = request;
    let editor = match slot.acquire(&session, statement_timeout, close_timeout, &cancel).await {
        Ok(editor) => editor,
        Err(AcquireError::Cancelled) => {
            let _ = events.send(RunEvent::Finished).await;
            return;
        }
        Err(AcquireError::TransactionRolledBack) => {
            let message = crate::i18n::gettext(
                "This tab’s connection was lost, so the server rolled back its open transaction. Nothing was run; run again to open a new connection.",
            );
            send_failure(&events, message, true).await;
            return;
        }
        Err(AcquireError::Moved { database, reason }) => {
            let message = crate::i18n::gettext_f(
                "Could not move this tab to the database “{database}”: {reason}",
                &[("database", &database), ("reason", &reason)],
            );
            send_failure(&events, message, false).await;
            return;
        }
        Err(AcquireError::Failed(message)) => {
            send_failure(&events, message, false).await;
            return;
        }
    };
    let in_transaction = transaction_open(slot.transaction(&editor));
    let collected = Arc::new(Mutex::new(PlanCollected::default()));
    let options = RunOptions::new(cancel).with_deadline(statement_timeout);
    let started = Instant::now();
    let outcome = editor
        .explain_plan(
            variant,
            UserSql::new(statement),
            options,
            Box::new(PlanSink::new(collected.clone())),
        )
        .await;
    let elapsed_ms = started.elapsed().as_millis();
    slot.follow(&editor);
    let lost = editor.state() == EditorSessionState::Lost;
    let meta = ExplainOutcomeMeta {
        variant,
        lost,
        in_transaction,
        editor_timeout,
        statement_timeout,
        elapsed_ms,
    };
    let report = build_report(meta, outcome, &collected);
    let tx = report.transaction;
    let _ = events.send(RunEvent::Batch(report)).await;
    if !lost {
        slot.note_transaction(&editor, tx);
        if let Some(state) = tx {
            let _ = events.send(RunEvent::Settled(state)).await;
        }
        let _ = events.send(RunEvent::Finished).await;
        return;
    }
    let generation = *session.link_changes().borrow();
    session.signal(MonitorSignal::ProbeRequested { generation });
    let forgotten = slot.forget(&editor, transaction_open(tx) && !in_transaction);
    let _ = events.send(RunEvent::Finished).await;
    if forgotten {
        close_quietly(editor, close_timeout).await;
    }
}

struct ExplainOutcomeMeta<'a> {
    variant: &'a ExplainVariant,
    lost: bool,
    in_transaction: bool,
    editor_timeout: QueryTimeout,
    statement_timeout: Option<Duration>,
    elapsed_ms: u128,
}

fn build_report(
    meta: ExplainOutcomeMeta<'_>,
    outcome: Result<tablepro_core::RunSummary, DriverError>,
    collected: &Arc<Mutex<PlanCollected>>,
) -> BatchReport {
    let limit = TimeLimit::behind(meta.editor_timeout, meta.statement_timeout, meta.elapsed_ms);
    let (entries, verdict, transaction) = match outcome {
        Ok(summary) => {
            let (entry, verdict) = match summary.end {
                RunEnd::Completed => {
                    let data = collected.lock().unwrap_or_else(PoisonError::into_inner);
                    let raw_text = collect_plan_text(&data.rows);
                    let plan = parse(meta.variant.format.as_str(), &raw_text);
                    (
                        EntryKind::QueryPlan {
                            plan,
                            raw_text,
                            variant_label: meta.variant.label.to_owned(),
                            truncated: data.truncated,
                        },
                        Verdict::Completed,
                    )
                }
                RunEnd::Failed(error) => (failed_entry(&error, meta.lost, meta.in_transaction), Verdict::Failed),
                RunEnd::Cancelled => (EntryKind::Cancelled, Verdict::Stopped),
                RunEnd::TimedOut { server_cancelled } => (
                    EntryKind::TimedOut {
                        limit,
                        server_cancelled,
                    },
                    Verdict::Stopped,
                ),
            };
            (vec![entry], verdict, Some(summary.transaction_state))
        }
        Err(error) if matches!(error, DriverError::Cancelled) => (vec![EntryKind::Cancelled], Verdict::Stopped, None),
        Err(error) => (
            vec![failed_entry(&error, meta.lost, meta.in_transaction)],
            Verdict::Stopped,
            None,
        ),
    };
    BatchReport {
        batch: 0,
        entries,
        verdict,
        transaction,
        lost: meta.lost,
        elapsed_ms: meta.elapsed_ms,
    }
}

fn failed_entry(error: &DriverError, lost: bool, in_transaction: bool) -> EntryKind {
    let mut message = crate::ui::error_text::driver_message(error);
    if lost && in_transaction {
        message = crate::i18n::gettext_f(
            "{error} This tab’s connection was lost, so the server rolled back its open transaction.",
            &[("error", &message)],
        );
    } else if lost {
        message = crate::i18n::gettext_f(
            "{error} This tab’s connection was lost; the next run opens a new one.",
            &[("error", &message)],
        );
    }
    EntryKind::Failed {
        file_access_off: matches!(error.cause(), DriverError::FileAccessOff { .. }),
        message,
        error_char: None,
    }
}

async fn send_failure(events: &mpsc::Sender<RunEvent>, message: String, lost: bool) {
    let report = BatchReport {
        batch: 0,
        entries: vec![EntryKind::Failed {
            message,
            error_char: None,
            file_access_off: false,
        }],
        verdict: Verdict::Stopped,
        transaction: None,
        lost,
        elapsed_ms: 0,
    };
    let _ = events.send(RunEvent::Batch(report)).await;
    let _ = events.send(RunEvent::Finished).await;
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnType, ResultColumn};
    use tablepro_core::{ResultBatch, Value};

    use super::*;

    #[test]
    fn only_postgres_non_executing_variant_is_offered() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_postgres::PgDriver));
        drivers.register(Arc::new(tablepro_driver_mysql::MysqlDriver));
        drivers.register(Arc::new(tablepro_driver_sqlite::SqliteDriver));

        let pg = postgres_explain_variant(&drivers, "postgres").expect("postgres explain variant");
        assert!(!pg.runs_statement());
        assert_eq!(pg.id, "explain");
        assert!(postgres_explain_variant(&drivers, "mysql").is_none());
        assert!(postgres_explain_variant(&drivers, "sqlite").is_none());
        assert!(postgres_explain_variant(&drivers, "mssql").is_none());
        assert!(postgres_explain_variant(&drivers, "unknown").is_none());
    }

    #[gtk4::test]
    fn statement_for_explain_prefers_selection_and_trims_semicolon() {
        let buffer = gtk4::TextBuffer::new(None);
        buffer.set_text("SELECT 1;\nSELECT id FROM orders;;\nSELECT 3;");
        buffer.place_cursor(&buffer.iter_at_offset(14));

        assert_eq!(
            statement_for_explain(&buffer, SqlGrammar::PostgreSql).as_deref(),
            Some("SELECT id FROM orders")
        );

        buffer.select_range(&buffer.iter_at_offset(10), &buffer.iter_at_offset(24));
        assert_eq!(
            statement_for_explain(&buffer, SqlGrammar::PostgreSql).as_deref(),
            Some("SELECT id FROM")
        );

        buffer.set_text("SELECT 1 -- keep;");
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        assert_eq!(
            statement_for_explain(&buffer, SqlGrammar::PostgreSql).as_deref(),
            Some("SELECT 1 -- keep;")
        );

        buffer.set_text("  \n  ;  ");
        assert_eq!(statement_for_explain(&buffer, SqlGrammar::PostgreSql), None);
    }

    #[tokio::test]
    async fn plan_sink_collects_only_first_result_set_and_tracks_truncation() {
        let collected = Arc::new(Mutex::new(PlanCollected::default()));
        let mut sink = PlanSink::new(collected.clone());
        let cols: Arc<[ResultColumn]> = Arc::from([ResultColumn::new("QUERY PLAN", ColumnType::untyped_text("json"))]);

        assert_eq!(
            sink.accept(ResultEvent::ResultSetStarted { columns: cols.clone() })
                .await,
            SinkFlow::Continue
        );
        sink.accept(ResultEvent::Rows(ResultBatch::from_rows(vec![vec![Value::Text(
            "[{\"Plan\": {\"Node Type\": \"Result\"}}]".to_owned(),
        )]])))
        .await;
        sink.accept(ResultEvent::ByteLimitReached { retained: 1 }).await;
        sink.accept(ResultEvent::ResultSetFinished {
            retained: 1,
            total_rows: Some(1),
            truncation: tablepro_core::Truncation::Complete,
        })
        .await;
        sink.accept(ResultEvent::ResultSetStarted { columns: cols }).await;
        sink.accept(ResultEvent::Rows(ResultBatch::from_rows(vec![vec![Value::Text(
            "ignored".to_owned(),
        )]])))
        .await;

        let data = collected.lock().unwrap();
        assert_eq!(data.rows.len(), 1);
        assert!(data.truncated);
        assert_eq!(
            collect_plan_text(&data.rows),
            "[{\"Plan\": {\"Node Type\": \"Result\"}}]"
        );
    }
}
