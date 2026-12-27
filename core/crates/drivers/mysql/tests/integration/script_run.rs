//! Run All sends each statement of a script as its own run, and nothing of
//! the driver's may go between two: ROW_COUNT() and the warnings stay the
//! statement's before, as in one run of the whole text.

use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::column::ResultColumn;
use tablepro_core::script_run::{
    AfterRun, BatchErrorPolicy, BatchReporter, RUN_ROW_LIMIT, ReportFlow, ScriptBatchReport, ScriptEntry,
    ScriptResultStore, ScriptRun, plan_script, run_batches,
};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::{ByteLimit, EditorSession, RowLimit, TransactionState, Value};
use tablepro_test_fixtures::MysqlFlavour;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, FLAVOURS, connect, session, setup, start, text, within};

#[derive(Default)]
struct Kept {
    sets: Mutex<Vec<Vec<Vec<Value>>>>,
}

impl Kept {
    fn first_cells(&self, set_index: usize) -> Vec<String> {
        let sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
        sets.get(set_index)
            .map(|rows| rows.iter().filter_map(|row| row.first()).map(text).collect())
            .unwrap_or_default()
    }

    fn second_cells(&self, set_index: usize) -> Vec<String> {
        let sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
        sets.get(set_index)
            .map(|rows| rows.iter().filter_map(|row| row.get(1)).map(text).collect())
            .unwrap_or_default()
    }
}

impl ScriptResultStore for Kept {
    fn start_set(&self, _columns: Arc<[ResultColumn]>) -> usize {
        let mut sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
        sets.push(Vec::new());
        sets.len() - 1
    }

    fn resolve_columns(&self, _set_index: usize, _columns: Arc<[ResultColumn]>) {}

    fn append(&self, set_index: usize, rows: Vec<Vec<Value>>) {
        if let Some(set) = self
            .sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(set_index)
        {
            set.extend(rows);
        }
    }

    fn finish_set(&self, _set_index: usize, _total_rows: Option<u64>, _cut: bool) {}
}

#[derive(Default)]
struct Reports(Vec<ScriptBatchReport>);

impl BatchReporter for Reports {
    fn report<'a>(&'a mut self, report: ScriptBatchReport) -> Pin<Box<dyn Future<Output = ReportFlow> + Send + 'a>> {
        self.0.push(report);
        Box::pin(ready(ReportFlow::Continue))
    }
}

struct Ran {
    reports: Vec<ScriptBatchReport>,
    kept: Arc<Kept>,
    after: AfterRun,
}

impl Ran {
    // The set the last batch returned.
    fn last_set(&self) -> usize {
        self.reports
            .last()
            .and_then(|report| {
                report.entries.iter().find_map(|entry| match entry {
                    ScriptEntry::ResultSet { set_index, .. } => Some(*set_index),
                    _ => None,
                })
            })
            .expect("a result set from the last statement")
    }
}

// A MySQL login that cannot read performance_schema hears Unknown, as the editor session tests show.
fn said(flavour: MysqlFlavour, state: TransactionState) -> TransactionState {
    match flavour {
        MysqlFlavour::Mysql => TransactionState::Unknown,
        MysqlFlavour::Mariadb => state,
    }
}

async fn run_as_script(editor: &Arc<dyn EditorSession>, sql: &str, refused: &[usize]) -> Ran {
    let mut planned = plan_script(sql, SqlGrammar::MySql, 0);
    for index in refused {
        if let Some(planned) = planned.batches.get_mut(*index) {
            planned.batch.refused = true;
        }
    }
    let run = ScriptRun {
        batches: planned.batches.into_iter().map(|planned| planned.batch).collect(),
        policy: BatchErrorPolicy::StopScript,
        grammar: SqlGrammar::MySql,
        statement_timeout: None,
        row_limit: RowLimit::EDITOR_DEFAULT,
        run_row_limit: RUN_ROW_LIMIT,
        byte_limit: ByteLimit::EDITOR_DEFAULT,
        explain: None,
    };
    let kept = Arc::new(Kept::default());
    let store: Arc<dyn ScriptResultStore> = kept.clone();
    let mut reports = Reports::default();
    let after = run_batches(
        editor,
        &run,
        &CancellationToken::new(),
        &store,
        &mut reports,
        TransactionState::Idle.into(),
    )
    .await;
    Ran {
        reports: reports.0,
        kept,
        after,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_script_keeps_row_count_and_warnings_between_its_statements() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, false).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE ws (id int PRIMARY KEY, code varchar(2))",
                "INSERT INTO ws VALUES (1, 'a'), (2, 'b'), (3, 'c')",
            ],
        )
        .await;
        let editor = session(connection.as_ref()).await;

        let counted = run_as_script(
            &editor,
            "UPDATE ws SET code = 'z' WHERE id < 3; SELECT ROW_COUNT()",
            &[],
        )
        .await;
        let truncated = run_as_script(&editor, "INSERT IGNORE INTO ws VALUES (4, 'long'); SHOW WARNINGS", &[]).await;
        // EXECUTE lifts the select limit, which the SELECT after it must not set again.
        let prepared = run_as_script(
            &editor,
            "PREPARE s FROM 'UPDATE ws SET code = ''y'' WHERE id = 3'; EXECUTE s; SELECT ROW_COUNT()",
            &[],
        )
        .await;
        let held = run_as_script(&editor, "BEGIN; UPDATE ws SET code = 'q' WHERE id = 1; SELECT 1", &[]).await;
        // INTO lifts the limit, which the first statement sets for the whole script.
        let saved = run_as_script(
            &editor,
            "UPDATE ws SET code = 'x' WHERE id < 3; SELECT ROW_COUNT() INTO @affected; SELECT @affected",
            &[],
        )
        .await;
        // USE INDEX reads as a USE, whose question waits for the script's end.
        let found = run_as_script(
            &editor,
            "SELECT SQL_CALC_FOUND_ROWS * FROM ws USE INDEX (PRIMARY) LIMIT 1; SELECT FOUND_ROWS()",
            &[],
        )
        .await;

        assert_eq!(counted.reports.len(), 2, "{flavour:?}");
        assert_eq!(counted.kept.first_cells(counted.last_set()), ["2"], "{flavour:?}");
        assert!(
            truncated
                .kept
                .second_cells(truncated.last_set())
                .contains(&"1265".to_owned()),
            "{flavour:?}"
        );
        assert_eq!(prepared.kept.first_cells(prepared.last_set()), ["1"], "{flavour:?}");
        assert_eq!(saved.kept.first_cells(saved.last_set()), ["2"], "{flavour:?}");
        assert_eq!(found.kept.first_cells(found.last_set()), ["4"], "{flavour:?}");
        assert_eq!(
            counted.after.held.transaction,
            Some(said(flavour, TransactionState::Idle)),
            "{flavour:?}"
        );
        assert_eq!(
            held.after.held.transaction,
            Some(said(flavour, TransactionState::InTransaction)),
            "{flavour:?}"
        );
        editor.close().await;
        connection.close().await.expect("a close");
    }
}

// At read-only each statement reads in a read-only transaction, which a script keeps open to its last.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_read_only_script_keeps_its_warnings_and_closes_its_transaction() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect(&fixture, true).await;
        let editor = session(connection.as_ref()).await;

        let warned = run_as_script(&editor, "SELECT CAST('1x' AS UNSIGNED); SHOW WARNINGS", &[]).await;
        // Kept back by Safe Mode, the second statement stops the script after the first left its transaction open.
        let stopped = run_as_script(&editor, "SELECT 1; DELETE FROM nowhere; SELECT 2", &[1]).await;

        assert!(
            warned.kept.second_cells(warned.last_set()).contains(&"1292".to_owned()),
            "{flavour:?}"
        );
        assert_eq!(
            warned.after.held.transaction,
            Some(said(flavour, TransactionState::Idle)),
            "{flavour:?}"
        );
        assert_eq!(stopped.reports.len(), 2, "{flavour:?}");
        assert_eq!(
            stopped.after.held.transaction,
            Some(said(flavour, TransactionState::Idle)),
            "{flavour:?}"
        );
        assert_eq!(
            editor.transaction_state(within(CALL)).await,
            Ok(said(flavour, TransactionState::Idle)),
            "{flavour:?}"
        );
        editor.close().await;
        connection.close().await.expect("a close");
    }
}
