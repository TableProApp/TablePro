//! The batch loop against a fake editor session. The collector and
//! budget have their own unit tests next to the module; this drives whole
//! scripts, where only the public API and the test fakes reach.

use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use tokio_util::sync::CancellationToken;

use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::script_run::{
    AfterRun, BatchReporter, RUN_ROW_LIMIT, ReportFlow, RunBatch, ScriptBatchReport, ScriptEntry, ScriptResultStore,
    ScriptRun, SessionHold, run_batches,
};
use tablepro_core::sql_syntax::script::text_offsets::CharCounter;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SessionStateKind, SqlGrammar};
use tablepro_core::value::Value;
use tablepro_core::{
    ByteLimit, DriverError, EditorSession, LossPhase, ResultBatch, ResultEvent, RowLimit, RunEnd, ServerDiagnostics,
    TransactionState, Truncation,
};
use tablepro_test_support::{FakeEditorSession, FakeRun, Replies};

#[derive(Default)]
struct TestStore {
    sets: Mutex<Vec<Vec<Vec<Value>>>>,
}

impl TestStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Vec<Vec<Value>>>> {
        self.sets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn row_count(&self, set_index: usize) -> usize {
        self.lock().get(set_index).map_or(0, Vec::len)
    }
}

impl ScriptResultStore for TestStore {
    fn start_set(&self, _columns: Arc<[ResultColumn]>) -> usize {
        let mut sets = self.lock();
        sets.push(Vec::new());
        sets.len() - 1
    }

    fn resolve_columns(&self, _set_index: usize, _columns: Arc<[ResultColumn]>) {}

    fn append(&self, set_index: usize, rows: Vec<Vec<Value>>) {
        if let Some(set) = self.lock().get_mut(set_index) {
            set.extend(rows);
        }
    }

    fn finish_set(&self, _set_index: usize, _total_rows: Option<u64>, _cut: bool) {}
}

#[derive(Default)]
struct Collect {
    reports: Vec<ScriptBatchReport>,
}

impl BatchReporter for Collect {
    fn report<'a>(&'a mut self, report: ScriptBatchReport) -> Pin<Box<dyn Future<Output = ReportFlow> + Send + 'a>> {
        self.reports.push(report);
        Box::pin(ready(ReportFlow::Continue))
    }
}

struct Flat {
    entries: Vec<ScriptEntry>,
    transaction: Option<TransactionState>,
    lost: bool,
    not_run: usize,
}

impl Flat {
    fn of(reports: &[ScriptBatchReport], batches: usize) -> Self {
        let mut entries = Vec::new();
        let mut transaction = None;
        let mut lost = false;
        let mut next_batch = 0;
        for report in reports {
            entries.extend(report.entries.iter().cloned());
            next_batch = next_batch.max(report.batch + 1);
            if report.transaction.is_some() {
                transaction = report.transaction;
            }
            lost |= report.lost;
        }
        Self {
            entries,
            transaction,
            lost,
            not_run: batches.saturating_sub(next_batch),
        }
    }

    fn was_stopped(&self) -> bool {
        self.entries.iter().any(|entry| matches!(entry, ScriptEntry::Cancelled))
            || (self.not_run > 0 && !self.entries.iter().any(ScriptEntry::is_failure))
    }
}

fn plan(text: &str, grammar: SqlGrammar) -> (Vec<RunBatch>, ScriptPlan) {
    let built = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar));
    let mut chars = CharCounter::new(text);
    let batches = built
        .batches()
        .iter()
        .filter_map(|batch| {
            let slice = text.get(batch.range.clone())?;
            let slice = if grammar.is_sql() { slice.trim() } else { slice };
            (!slice.is_empty()).then(|| RunBatch {
                text: slice.to_owned(),
                repeat: batch.repeat.get(),
                error_base: chars.char_at(batch.range.start),
                refused: false,
            })
        })
        .collect();
    (batches, built)
}

fn script(text: &str, grammar: SqlGrammar) -> ScriptRun {
    let (batches, built) = plan(text, grammar);
    ScriptRun {
        batches,
        policy: built.batch_error_policy(),
        grammar,
        statement_timeout: None,
        row_limit: RowLimit::EDITOR_DEFAULT,
        run_row_limit: RUN_ROW_LIMIT,
        byte_limit: ByteLimit::EDITOR_DEFAULT,
        explain: None,
    }
}

fn answering() -> Replies<FakeRun> {
    let mut runs = Replies::default();
    runs.always(FakeRun::completed(Vec::new()));
    runs
}

async fn run(editor: &Arc<FakeEditorSession>, spec: &ScriptRun, cancel: &CancellationToken) -> (Flat, Arc<TestStore>) {
    let store = Arc::new(TestStore::default());
    let dyn_store: Arc<dyn ScriptResultStore> = store.clone();
    let editor_dyn: Arc<dyn EditorSession> = editor.clone();
    let mut reporter = Collect::default();
    run_batches(
        &editor_dyn,
        spec,
        cancel,
        &dyn_store,
        &mut reporter,
        SessionHold::default(),
    )
    .await;
    (Flat::of(&reporter.reports, spec.batches.len()), store)
}

async fn run_text(editor: &Arc<FakeEditorSession>, text: &str, grammar: SqlGrammar) -> (Flat, Arc<TestStore>) {
    run(editor, &script(text, grammar), &CancellationToken::new()).await
}

fn texts(editor: &FakeEditorSession) -> Vec<String> {
    editor.texts().iter().map(|sql| sql.as_str().to_owned()).collect()
}

#[tokio::test]
async fn pg_script_sends_one_statement_per_run() {
    let editor = Arc::new(FakeEditorSession::new(answering()));

    let (log, _) = run_text(&editor, "SELECT 1;\nSELECT 2;\n\nSELECT 3", SqlGrammar::PostgreSql).await;

    assert_eq!(texts(&editor), ["SELECT 1", "SELECT 2", "SELECT 3"]);
    assert_eq!(log.entries.len(), 3);
}

const EXPLAIN: ExplainVariant = ExplainVariant::prefix("explain", "EXPLAIN", "EXPLAIN", ExplainPlanFormat::PLAIN_TEXT);

fn refused_at(position: u32) -> Replies<FakeRun> {
    let mut diagnostics = ServerDiagnostics::new(None, "relation \"boom\" does not exist");
    diagnostics.position = Some(position);
    let mut runs = Replies::default();
    runs.always(FakeRun::failed(DriverError::Server(Box::new(diagnostics))));
    runs
}

async fn explain_after_two_chars(runs: Replies<FakeRun>) -> (Vec<String>, Vec<ScriptEntry>) {
    let editor = Arc::new(FakeEditorSession::new(runs));
    let mut spec = script("  SELECT * FROM boom", SqlGrammar::PostgreSql);
    spec.explain = Some(&EXPLAIN);
    let (log, _) = run(&editor, &spec, &CancellationToken::new()).await;
    (texts(&editor), log.entries)
}

#[tokio::test]
async fn an_explained_batch_asks_for_the_plan_and_finds_its_error_in_the_buffer() {
    let (sent, entries) = explain_after_two_chars(refused_at(23)).await;

    assert_eq!(sent, ["EXPLAIN SELECT * FROM boom"]);
    assert!(
        matches!(
            entries[..],
            [ScriptEntry::Failed {
                error_char: Some(16),
                ..
            }]
        ),
        "{entries:?}"
    );
}

#[tokio::test]
async fn an_error_in_the_words_before_an_explained_statement_is_nowhere_in_the_buffer() {
    let (_, entries) = explain_after_two_chars(refused_at(3)).await;

    assert!(
        matches!(entries[..], [ScriptEntry::Failed { error_char: None, .. }]),
        "{entries:?}"
    );
}

#[tokio::test]
async fn vacuum_then_select_sends_two_runs() {
    let editor = Arc::new(FakeEditorSession::new(answering()));

    run_text(&editor, "VACUUM;\nSELECT 1", SqlGrammar::PostgreSql).await;

    assert_eq!(texts(&editor), ["VACUUM", "SELECT 1"]);
}

#[tokio::test]
async fn failing_third_statement_keeps_first_two_and_marks_rest_not_run() {
    let mut runs = Replies::default();
    runs.when_sql_contains(
        "boom",
        FakeRun::failed(DriverError::server("relation \"boom\" does not exist")),
    );
    runs.always(FakeRun::completed(Vec::new()));
    let editor = Arc::new(FakeEditorSession::new(runs));

    let (log, _) = run_text(
        &editor,
        "SELECT 1; SELECT 2; SELECT * FROM boom; SELECT 4; SELECT 5",
        SqlGrammar::PostgreSql,
    )
    .await;

    assert_eq!(texts(&editor).len(), 3, "statements after the failure were not sent");
    assert!(matches!(log.entries[0], ScriptEntry::Command { .. }));
    assert!(matches!(log.entries[1], ScriptEntry::Command { .. }));
    assert!(
        matches!(&log.entries[2], ScriptEntry::Failed { error: DriverError::Server(diag), .. } if diag.message.contains("boom"))
    );
    assert_eq!(log.not_run, 2);
}

#[tokio::test]
async fn mssql_go_script_sends_two_batches_second_twice() {
    let editor = Arc::new(FakeEditorSession::new(answering()));

    run_text(
        &editor,
        "SELECT 1\nGO\nINSERT INTO t VALUES (1)\nSELECT 2\nGO 2\n",
        SqlGrammar::MsSql,
    )
    .await;

    let sent = texts(&editor);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(sent[0], "SELECT 1");
    assert!(
        sent[1].starts_with("INSERT") && sent[1].ends_with("SELECT 2"),
        "{sent:?}"
    );
    assert_eq!(sent[1], sent[2]);
}

#[tokio::test]
async fn a_failed_go_batch_does_not_stop_the_next_one() {
    let mut runs = Replies::default();
    runs.when_sql_contains(
        "boom",
        FakeRun::failed(DriverError::server("Invalid object name 'boom'.")),
    );
    runs.always(FakeRun::completed(Vec::new()));
    let editor = Arc::new(FakeEditorSession::new(runs));

    let (log, _) = run_text(&editor, "SELECT * FROM boom\nGO\nSELECT 2\nGO\n", SqlGrammar::MsSql).await;

    assert_eq!(texts(&editor).len(), 2, "SQL Server batches run on their own");
    assert!(matches!(log.entries[1], ScriptEntry::Command { .. }));
}

#[tokio::test]
async fn editor_session_busy_shows_failed_entry() {
    let mut runs = Replies::default();
    runs.always(FakeRun::session_error(DriverError::EditorSessionBusy));
    let editor = Arc::new(FakeEditorSession::new(runs));

    let (log, _) = run_text(&editor, "SELECT 1; SELECT 2", SqlGrammar::PostgreSql).await;

    assert!(
        matches!(
            &log.entries[0],
            ScriptEntry::Failed {
                error: DriverError::EditorSessionBusy,
                ..
            }
        ),
        "{:?}",
        log.entries
    );
    assert_eq!(texts(&editor).len(), 1, "the busy batch was not retried");
    assert_eq!(log.not_run, 1);
}

#[tokio::test]
async fn stop_cancels_run_token() {
    let mut runs = Replies::default();
    runs.always(FakeRun::until_stopped());
    let editor = Arc::new(FakeEditorSession::new(runs));
    let cancel = CancellationToken::new();
    let stopping = {
        let cancel = cancel.clone();
        async move {
            tokio::task::yield_now().await;
            cancel.cancel();
        }
    };

    let spec = script("SELECT pg_sleep(60); SELECT 2", SqlGrammar::PostgreSql);
    let ((log, _), ()) = tokio::join!(run(&editor, &spec, &cancel), stopping);

    assert!(matches!(log.entries[0], ScriptEntry::Cancelled), "{:?}", log.entries);
    assert_eq!(log.not_run, 1);
    assert_eq!(editor.stopped_runs(), 1);
    assert!(log.was_stopped());
}

#[tokio::test]
async fn the_last_run_says_where_the_transaction_stands() {
    let mut runs = Replies::default();
    runs.always(FakeRun::completed(Vec::new()).leaving(TransactionState::InTransaction));
    let editor = Arc::new(FakeEditorSession::new(runs));

    let (log, _) = run_text(&editor, "BEGIN; UPDATE t SET a = 1", SqlGrammar::PostgreSql).await;

    assert_eq!(log.transaction, Some(TransactionState::InTransaction));
}

#[tokio::test]
async fn a_lost_session_carries_the_loss_on_its_failure() {
    let mut runs = Replies::default();
    runs.always(FakeRun::session_error(DriverError::ConnectionLost {
        during: LossPhase::Statement,
    }));
    let editor = Arc::new(FakeEditorSession::new(runs));

    let (log, _) = run_text(&editor, "SELECT 1", SqlGrammar::PostgreSql).await;

    assert!(
        matches!(
            log.entries[0],
            ScriptEntry::Failed {
                lost: true,
                in_transaction: false,
                ..
            }
        ),
        "{:?}",
        log.entries
    );
    assert!(log.lost);
}

fn sixty_rows() -> FakeRun {
    let columns: Arc<[ResultColumn]> = vec![ResultColumn::new("n", ColumnType::untyped_text("int4"))].into();
    FakeRun::completed(vec![
        ResultEvent::ResultSetStarted { columns },
        ResultEvent::Rows(ResultBatch::from_rows((0..60).map(|n| vec![Value::Int(n)]).collect())),
        ResultEvent::ResultSetFinished {
            retained: 60,
            total_rows: None,
            truncation: Truncation::Complete,
        },
    ])
}

#[tokio::test]
async fn a_run_keeps_rows_up_to_its_limit_across_all_results() {
    let mut runs = Replies::default();
    runs.always(sixty_rows());
    let editor = Arc::new(FakeEditorSession::new(runs));
    let mut spec = script("SELECT 1; SELECT 2; SELECT 3", SqlGrammar::PostgreSql);
    spec.run_row_limit = 100;

    let (log, store) = run(&editor, &spec, &CancellationToken::new()).await;

    assert_eq!(texts(&editor).len(), 3, "a statement past the limit was still sent");
    let kept: Vec<(usize, Option<u64>)> = log
        .entries
        .iter()
        .filter_map(|entry| match entry {
            ScriptEntry::ResultSet { set_index, summary } => Some((store.row_count(*set_index), summary.run_limit)),
            _ => None,
        })
        .collect();
    assert_eq!(kept, [(60, None), (40, Some(100)), (0, Some(100))]);
}

async fn after_run(editor: &Arc<FakeEditorSession>, spec: &ScriptRun) -> (Vec<ScriptBatchReport>, AfterRun) {
    let store: Arc<dyn ScriptResultStore> = Arc::new(TestStore::default());
    let editor_dyn: Arc<dyn EditorSession> = editor.clone();
    let mut reporter = Collect::default();
    let after = run_batches(
        &editor_dyn,
        spec,
        &CancellationToken::new(),
        &store,
        &mut reporter,
        TransactionState::Idle.into(),
    )
    .await;
    (reporter.reports, after)
}

// ROW_COUNT() and the warnings belong to the statement before, so nothing of the driver's may run between two.
#[tokio::test]
async fn only_the_last_statement_lets_the_driver_ask_where_the_session_stands() {
    let mut runs = Replies::default();
    runs.always(FakeRun::completed(Vec::new()).leaving(TransactionState::InTransaction));
    let editor = Arc::new(FakeEditorSession::new(runs));
    editor.hold_back_inside_scripts();

    let (reports, after) = after_run(
        &editor,
        &script("BEGIN; UPDATE t SET a = 1; SELECT ROW_COUNT()", SqlGrammar::MySql),
    )
    .await;

    assert_eq!(editor.script_continues(), [true, true, false]);
    let said: Vec<Option<TransactionState>> = reports.iter().map(|report| report.transaction).collect();
    assert_eq!(
        said,
        [
            Some(TransactionState::Unknown),
            Some(TransactionState::Unknown),
            Some(TransactionState::InTransaction)
        ]
    );
    assert_eq!(after.held.transaction, Some(TransactionState::InTransaction));
    assert_eq!(editor.transaction_asks(), 0);
}

#[tokio::test]
async fn a_script_stopped_early_asks_once_where_it_left_the_session() {
    let mut runs = Replies::default();
    runs.when_sql_contains(
        "boom",
        FakeRun::failed(DriverError::server("no such table: boom")).leaving(TransactionState::Failed),
    );
    runs.always(FakeRun::completed(Vec::new()).leaving(TransactionState::InTransaction));
    let editor = Arc::new(FakeEditorSession::new(runs));
    editor.hold_back_inside_scripts();

    let (_, after) = after_run(
        &editor,
        &script("BEGIN; SELECT * FROM boom; SELECT 3", SqlGrammar::PostgreSql),
    )
    .await;

    assert_eq!(editor.script_continues(), [true, true]);
    assert_eq!(editor.transaction_asks(), 1);
    assert_eq!(after.held.transaction, Some(TransactionState::Failed));
}

async fn run_holding(runs: Replies<FakeRun>, spec: &ScriptRun, held: SessionHold) -> (Vec<ScriptEntry>, AfterRun) {
    let editor: Arc<dyn EditorSession> = Arc::new(FakeEditorSession::new(runs));
    let store: Arc<dyn ScriptResultStore> = Arc::new(TestStore::default());
    let mut reporter = Collect::default();
    let after = run_batches(&editor, spec, &CancellationToken::new(), &store, &mut reporter, held).await;
    let entries = reporter.reports.into_iter().flat_map(|report| report.entries);
    (entries.collect(), after)
}

fn settings_held() -> SessionHold {
    SessionHold {
        transaction: Some(TransactionState::Idle),
        state: [SessionStateKind::SessionSettings].into(),
    }
}

#[tokio::test]
async fn a_run_says_what_it_left_on_the_session() {
    let discard = script("DISCARD ALL", SqlGrammar::PostgreSql);
    let (_, cleared) = run_holding(answering(), &discard, settings_held()).await;
    assert!(cleared.held.state.is_empty());

    for end in [
        RunEnd::Failed(DriverError::server("cannot run inside a transaction block")),
        RunEnd::Cancelled,
    ] {
        let mut runs = Replies::default();
        runs.always(FakeRun {
            end: Ok(end),
            ..FakeRun::completed(Vec::new())
        });
        let (entries, kept) = run_holding(runs, &discard, settings_held()).await;
        assert_eq!(kept.held.state, settings_held().state, "{entries:?} cleared the state");
    }
}

#[tokio::test]
async fn a_statement_the_server_never_got_leaves_nothing() {
    let mut busy = Replies::default();
    busy.always(FakeRun::session_error(DriverError::EditorSessionBusy));
    let mut spec = script("SET search_path = staging", SqlGrammar::PostgreSql);
    let (_, after) = run_holding(busy, &spec, SessionHold::default()).await;
    assert!(after.held.state.is_empty());

    spec.batches[0].refused = true;
    let (_, after) = run_holding(answering(), &spec, SessionHold::default()).await;
    assert!(after.held.state.is_empty());
}

#[tokio::test]
async fn a_loss_is_told_by_an_error_and_not_by_a_timeout() {
    let spec = script("SELECT 1", SqlGrammar::PostgreSql);
    let mut lost = Replies::default();
    lost.always(FakeRun::session_error(DriverError::ConnectionLost {
        during: LossPhase::Statement,
    }));
    let (entries, after) = run_holding(lost, &spec, settings_held()).await;
    assert!(
        matches!(&entries[..], [ScriptEntry::Failed { lost: true, session_state, .. }] if *session_state == settings_held().state),
        "{entries:?}"
    );
    assert!(after.loss_told);

    let mut unanswered = Replies::default();
    unanswered.always(
        FakeRun {
            end: Ok(RunEnd::TimedOut {
                server_cancelled: false,
            }),
            ..FakeRun::completed(Vec::new())
        }
        .losing_the_session(),
    );
    let (_, after) = run_holding(unanswered, &spec, settings_held()).await;
    assert!(!after.loss_told);
    assert_eq!(after.held, settings_held());
}

#[tokio::test]
async fn a_loss_says_whether_what_was_sent_may_have_lasted() {
    let dropped = || {
        FakeRun::session_error(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        })
    };
    let refused = || FakeRun {
        end: Ok(RunEnd::Failed(DriverError::server("terminating connection"))),
        ..FakeRun::completed(Vec::new())
    };
    let open = || SessionHold::from(TransactionState::InTransaction);
    for (sql, held, reply, unknown) in [
        ("COMMIT", open(), dropped(), true),
        ("UPDATE t SET a = 1", open(), dropped(), false),
        ("UPDATE t SET a = 1", SessionHold::default(), dropped(), true),
        ("SELECT 1", SessionHold::default(), dropped(), false),
        ("COMMIT", open(), refused().losing_the_session(), false),
    ] {
        let mut runs = Replies::default();
        runs.always(reply);
        let (entries, _) = run_holding(runs, &script(sql, SqlGrammar::PostgreSql), held).await;
        assert!(
            matches!(entries[..], [ScriptEntry::Failed { lost: true, outcome_unknown, .. }] if outcome_unknown == unknown),
            "{sql}: {entries:?}"
        );
    }
}

struct StopAfterFirst {
    reports: Vec<ScriptBatchReport>,
    cancel: CancellationToken,
}

impl BatchReporter for StopAfterFirst {
    fn report<'a>(&'a mut self, report: ScriptBatchReport) -> Pin<Box<dyn Future<Output = ReportFlow> + Send + 'a>> {
        self.reports.push(report);
        self.cancel.cancel();
        Box::pin(ready(ReportFlow::Continue))
    }
}

// Each run of a GO n batch is listed, so a stop before the rest has to be too, or the script reads as done.
#[tokio::test]
async fn a_stop_between_two_runs_of_a_go_batch_says_the_batch_stopped() {
    let editor = Arc::new(FakeEditorSession::new(answering()));
    let editor_dyn: Arc<dyn EditorSession> = editor.clone();
    let store: Arc<dyn ScriptResultStore> = Arc::new(TestStore::default());
    let cancel = CancellationToken::new();
    let mut reporter = StopAfterFirst {
        reports: Vec::new(),
        cancel: cancel.clone(),
    };

    run_batches(
        &editor_dyn,
        &script("INSERT INTO t VALUES (1)\nGO 3\n", SqlGrammar::MsSql),
        &cancel,
        &store,
        &mut reporter,
        SessionHold::default(),
    )
    .await;

    assert_eq!(texts(&editor).len(), 1);
    let batches: Vec<usize> = reporter.reports.iter().map(|report| report.batch).collect();
    assert_eq!(batches, [0, 0]);
    assert!(matches!(
        reporter.reports[1].entries.as_slice(),
        [ScriptEntry::Cancelled]
    ));
}
