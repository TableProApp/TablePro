use std::sync::{Mutex, MutexGuard, PoisonError};

use tablepro_core::script_run::SessionHold;
use tablepro_core::sql_syntax::{SessionStateKind, SqlGrammar};
use tablepro_core::{DriverError, RunSummary, TransactionState};

/// What an editor's connection held when it went. Kinds only: no name, no value and no SQL crosses.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionLoss {
    /// The server rolled back a transaction that was open.
    pub in_transaction: bool,
    pub kinds: Vec<SessionStateTag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionStateTag {
    TemporaryObjects,
    SessionSettings,
    UserVariables,
    PreparedStatements,
    HeldCursors,
    SessionLocks,
    Listeners,
}

impl From<SessionStateKind> for SessionStateTag {
    fn from(kind: SessionStateKind) -> Self {
        match kind {
            SessionStateKind::TemporaryObjects => Self::TemporaryObjects,
            SessionStateKind::SessionSettings => Self::SessionSettings,
            SessionStateKind::UserVariables => Self::UserVariables,
            SessionStateKind::PreparedStatements => Self::PreparedStatements,
            SessionStateKind::HeldCursors => Self::HeldCursors,
            SessionStateKind::SessionLocks => Self::SessionLocks,
            SessionStateKind::Listeners => Self::Listeners,
        }
    }
}

// What the runs of one editor left on its connection, kept here so the app never passes it back.
#[derive(Debug, Default)]
pub(crate) struct EditorHold(Mutex<SessionHold>);

impl EditorHold {
    pub(crate) fn held(&self) -> SessionHold {
        self.lock().clone()
    }

    pub(crate) fn after_script(&self, after: &SessionHold) {
        let mut held = self.lock();
        held.state.clone_from(&after.state);
        heard(&mut held, after.transaction);
    }

    // An error of the session itself, such as one still busy, comes before the server gets the text.
    pub(crate) fn after_run(&self, sql: &str, grammar: SqlGrammar, ran: &Result<RunSummary, DriverError>) {
        if let Ok(summary) = ran {
            let mut held = self.lock();
            held.sent(sql, grammar, summary.succeeded());
            heard(&mut held, Some(summary.transaction_state));
        }
    }

    pub(crate) fn kinds(&self) -> Vec<SessionStateTag> {
        kinds(&self.lock())
    }

    pub(crate) fn loss(&self) -> SessionLoss {
        let held = self.lock();
        SessionLoss {
            in_transaction: held.in_transaction(),
            kinds: kinds(&held),
        }
    }

    fn lock(&self) -> MutexGuard<'_, SessionHold> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn kinds(held: &SessionHold) -> Vec<SessionStateTag> {
    held.state.iter().copied().map(Into::into).collect()
}

// A run that could not ask leaves the transaction where it last stood.
fn heard(held: &mut SessionHold, transaction: Option<TransactionState>) {
    if let Some(state) = transaction.filter(|state| *state != TransactionState::Unknown) {
        held.transaction = Some(state);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tablepro_core::{LossPhase, RunEnd};
    use tablepro_session::runtime::Tasks;
    use tablepro_test_support::{FakeEditorSession, FakeRun, Replies};

    use super::*;
    use crate::editor::{QueryEditor, RunSettings};
    use crate::run::RunListener;
    use crate::script::{BatchErrorPolicyTag, ScriptBatch, ScriptEntryInfo, ScriptRunEvent};

    struct Quiet;

    impl RunListener for Quiet {
        fn events_pending(&self) {}
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a test is already inside its own runtime; production code takes the handle from AppRuntime"
    )]
    fn opened(replies: Vec<FakeRun>) -> (QueryEditor, Arc<FakeEditorSession>) {
        let mut runs = Replies::default();
        for reply in replies {
            runs.once(reply);
        }
        let fake = Arc::new(FakeEditorSession::new(runs));
        let tasks = Tasks::new(tokio::runtime::Handle::current());
        let editor = QueryEditor::new(fake.clone(), tasks, &[], SqlGrammar::PostgreSql);
        (editor, fake)
    }

    async fn run(editor: &QueryEditor, sql: &str) {
        let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
        run.outcome().await.expect("an outcome");
    }

    fn batch(text: &str) -> ScriptBatch {
        ScriptBatch {
            text: text.to_owned(),
            repeat: 1,
            error_base: 0,
            refused: false,
        }
    }

    fn dropped() -> FakeRun {
        FakeRun::session_error(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        })
    }

    fn done() -> FakeRun {
        FakeRun::completed(Vec::new())
    }

    #[tokio::test]
    async fn a_lost_editor_says_what_its_runs_left_on_it() {
        let (editor, connection) = opened(vec![done(), done().leaving(TransactionState::InTransaction)]);
        run(&editor, "SET search_path = staging").await;
        run(&editor, "BEGIN").await;
        assert_eq!(editor.loss(), None, "the connection is still there");
        assert_eq!(editor.held(), [SessionStateTag::SessionSettings]);

        connection.lose();

        assert_eq!(
            editor.loss(),
            Some(SessionLoss {
                in_transaction: true,
                kinds: vec![SessionStateTag::SessionSettings],
            })
        );
    }

    #[tokio::test]
    async fn a_run_and_a_script_add_to_the_same_hold_and_a_stopped_discard_clears_nothing() {
        let (editor, connection) = opened(vec![
            done(),
            done(),
            done(),
            FakeRun {
                end: Ok(RunEnd::Cancelled),
                ..done()
            },
        ]);
        run(&editor, "CREATE TEMP TABLE picked (id int)").await;
        let script = editor.run_script(
            vec![batch("LISTEN jobs"), batch("SELECT 1")],
            BatchErrorPolicyTag::StopScript,
            RunSettings::default(),
            Box::new(Quiet),
        );
        script.outcome().await.expect("the script's end");
        run(&editor, "DISCARD ALL").await;

        connection.lose();

        assert_eq!(
            editor.loss().expect("a loss").kinds,
            [SessionStateTag::TemporaryObjects, SessionStateTag::Listeners]
        );
    }

    #[tokio::test]
    async fn a_script_that_loses_the_connection_says_so_in_its_error() {
        let (editor, _) = opened(vec![done(), done(), dropped()]);
        run(&editor, "SET search_path = staging").await;

        let script = editor.run_script(
            vec![batch("PREPARE p AS SELECT 1"), batch("SELECT pg_sleep(9)")],
            BatchErrorPolicyTag::StopScript,
            RunSettings::default(),
            Box::new(Quiet),
        );
        let summary = script.outcome().await.expect("the script's end");

        assert!(summary.lost && summary.loss_told, "{summary:?}");
        let kinds = vec![SessionStateTag::SessionSettings, SessionStateTag::PreparedStatements];
        let told = script.drain_events().into_iter().find_map(|event| match event {
            ScriptRunEvent::Batch {
                entries, lost: true, ..
            } => entries.into_iter().find_map(|entry| match entry {
                ScriptEntryInfo::Failed { session_state, .. } => Some(session_state),
                _ => None,
            }),
            _ => None,
        });
        assert_eq!(told.as_ref(), Some(&kinds));
        assert_eq!(editor.loss().expect("a loss").kinds, kinds);
    }

    #[tokio::test]
    async fn a_run_that_could_not_ask_leaves_the_transaction_where_it_stood() {
        let (editor, connection) = opened(vec![
            done().leaving(TransactionState::InTransaction),
            done().leaving(TransactionState::Unknown),
        ]);
        run(&editor, "BEGIN").await;
        run(&editor, "SELECT 1").await;

        connection.lose();

        assert!(editor.loss().expect("a loss").in_transaction);
    }

    #[tokio::test]
    async fn wait_for_loss_returns_at_once_when_already_lost() {
        let (editor, connection) = opened(vec![done().leaving(TransactionState::InTransaction)]);
        run(&editor, "BEGIN").await;
        connection.lose();

        let loss = tokio::time::timeout(std::time::Duration::from_secs(1), editor.wait_for_loss(None))
            .await
            .expect("wait_for_loss should return immediately")
            .expect("a session loss");

        assert!(loss.in_transaction);
    }

    #[tokio::test]
    async fn wait_for_loss_wakes_when_an_idle_editor_is_lost() {
        let (editor, connection) = opened(vec![done().leaving(TransactionState::InTransaction)]);
        run(&editor, "BEGIN").await;
        let editor = Arc::new(editor);
        let waiter = {
            let editor = editor.clone();
            tokio::spawn(async move { editor.wait_for_loss(None).await })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        connection.lose();

        let loss = tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("wait_for_loss should wake on lose")
            .expect("waiter task should succeed")
            .expect("a session loss");
        assert!(loss.in_transaction);
    }

    #[tokio::test]
    async fn wait_for_loss_returns_cancelled_when_token_cancels() {
        let (editor, _connection) = opened(vec![]);
        let editor = Arc::new(editor);
        let cancel = crate::cancel_token::CancelToken::new();
        let waiter = {
            let editor = editor.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move { editor.wait_for_loss(Some(cancel)).await })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        cancel.cancel();

        let result = tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("wait_for_loss should stop on cancel")
            .expect("waiter task should succeed");
        assert!(matches!(result, Err(crate::error::CoreError::Cancelled)));
    }

    #[tokio::test]
    async fn wait_for_loss_returns_cancelled_when_editor_closes() {
        let (editor, _connection) = opened(vec![done().leaving(TransactionState::InTransaction)]);
        run(&editor, "BEGIN").await;
        let editor = Arc::new(editor);
        let waiter = {
            let editor = editor.clone();
            tokio::spawn(async move { editor.wait_for_loss(None).await })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        editor.close().await.expect("close succeeds");

        let result = tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("wait_for_loss should stop on close")
            .expect("waiter task should succeed");
        assert!(matches!(result, Err(crate::error::CoreError::Cancelled)));
    }
}
