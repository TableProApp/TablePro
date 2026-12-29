use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tablepro_core::script_run::SessionHold;
use tablepro_core::sql_syntax::SessionStateKind;
use tablepro_core::{CallOptions, EditorSession, EditorSessionOptions, EditorSessionState};
use tablepro_session::{OperationError, Session};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

/// The editor tab's own connection, shared with the run on the runtime.
///
/// The run opens it and the tab closes it, possibly while a run is
/// still opening one, so the slot remembers it was closed and a session
/// opened after that is handed back to be closed rather than kept.
///
/// A session that held a transaction or anything a `SET` or a temporary
/// table left on it is never replaced on the same run: the next
/// statement would commit on its own, or run in the default schema.
/// Unless the run that lost it already said so, that run is refused with
/// the reason, and only the one after it opens a new session. A move that
/// would end such a session is told the same way, and picking the old
/// database again keeps it.
#[derive(Default)]
pub struct EditorSessionSlot {
    state: Mutex<SlotState>,
}

#[derive(Default)]
struct SlotState {
    open: Option<OpenEditor>,
    /// What went with a lost session that no run has been told of.
    untold: SessionHold,
    closed: bool,
    /// The database the tab works in once it left the connection's: picked
    /// from the editor bar, restored, or where a `USE` left its session.
    database: Option<String>,
    /// The server's name for the database of a connection opened without
    /// one.
    login_database: Option<String>,
    /// The session's end was told for the database picked now, so the next
    /// run may leave it.
    told_leaving: bool,
}

struct OpenEditor {
    /// The window session it was opened from. A tab outliving a switch
    /// to another database must not run on the old one.
    owner: Weak<Session>,
    editor: Arc<dyn EditorSession>,
    /// What the last run left on it.
    held: SessionHold,
}

impl SlotState {
    fn work_in(&mut self, database: Option<String>) {
        self.database = database;
        self.told_leaving = false;
    }
}

enum Lookup {
    Ready(Arc<dyn EditorSession>),
    /// None usable; `stale` is one to close before opening another.
    Missing {
        stale: Option<Arc<dyn EditorSession>>,
    },
    /// The session went with what it held; `stale` is it, when it is
    /// still to be closed.
    Lost {
        stale: Option<Arc<dyn EditorSession>>,
        held: SessionHold,
    },
    Closed,
}

/// Why a run got no editor session.
#[derive(Debug)]
pub enum AcquireError {
    /// The tab closed or the run was stopped while it opened.
    Cancelled,
    /// The session's connection was lost with what it held. Nothing was
    /// opened in its place.
    SessionLost(SessionHold),
    /// The engine opens `database` only on a new connection, and this is
    /// what goes with the one the tab has. Nothing was opened or closed.
    LeavesBehind {
        database: String,
        state: BTreeSet<SessionStateKind>,
    },
    /// The tab could not get to its database, so it stays where its
    /// session is.
    Moved {
        database: String,
        reason: String,
    },
    Failed(String),
}

impl EditorSessionSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tab's editor session, opening one first when the tab has
    /// none, or only one that was lost or belongs to a session the
    /// window has since replaced.
    pub async fn acquire(
        &self,
        session: &Arc<Session>,
        statement_timeout: Option<Duration>,
        close_timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, AcquireError> {
        let stale = match self.lookup(session) {
            Lookup::Ready(editor) => {
                return self
                    .reach_database(session, editor, (statement_timeout, close_timeout), cancel)
                    .await;
            }
            Lookup::Closed => return Err(AcquireError::Cancelled),
            Lookup::Lost { stale, held } => {
                if let Some(stale) = stale {
                    close_quietly(stale, close_timeout).await;
                }
                return Err(AcquireError::SessionLost(held));
            }
            Lookup::Missing { stale } => stale,
        };
        if let Some(stale) = stale {
            close_quietly(stale, close_timeout).await;
        }
        let options = EditorSessionOptions {
            statement_timeout,
            database: self.database(),
            ..EditorSessionOptions::default()
        };
        match session.open_editor_session(options, cancel).await {
            // Stopped too late to end the open: what the old session lost is
            // still to be said if the tab goes back.
            Ok(editor) if cancel.is_cancelled() && !lock(&self.state).untold.is_empty() => {
                close_quietly(editor, close_timeout).await;
                Err(AcquireError::Cancelled)
            }
            Ok(editor) => match self.adopt(session, editor.clone()) {
                Ok(()) => {
                    self.reach_database(session, editor, (statement_timeout, close_timeout), cancel)
                        .await
                }
                Err(orphan) => {
                    close_quietly(orphan, close_timeout).await;
                    Err(AcquireError::Cancelled)
                }
            },
            Err(OperationError::Cancelled) => Err(AcquireError::Cancelled),
            Err(error) => Err(AcquireError::Failed(crate::i18n::gettext_f(
                "Could not open a connection for this editor: {error}",
                &[("error", &crate::ui::error_text::operation_error_message(&error))],
            ))),
        }
    }

    /// Move the tab to `database` from its next run on.
    pub fn set_database(&self, database: String) {
        lock(&self.state).work_in(Some(database));
    }

    /// Learn the database a login that names none lands in.
    pub fn set_login_database(&self, database: Option<String>) {
        lock(&self.state).login_database = database;
    }

    /// The tab's database, `None` while it is the connection's.
    pub fn database(&self) -> Option<String> {
        lock(&self.state).database.clone()
    }

    /// Take where a run left `editor`, which a `USE` in it may have moved.
    pub fn follow(&self, editor: &Arc<dyn EditorSession>) {
        let mut state = lock(&self.state);
        let held = state.open.as_ref().is_some_and(|open| open.editor.id() == editor.id());
        if let Some(database) = editor.database().filter(|_| held) {
            state.database = Some(database);
        }
    }

    /// Put `editor` in the tab's database unless it is there. A session
    /// that cannot get there leaves the tab where the session is.
    async fn reach_database(
        &self,
        session: &Arc<Session>,
        editor: Arc<dyn EditorSession>,
        (statement_timeout, close_timeout): (Option<Duration>, Duration),
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, AcquireError> {
        let deadline = statement_timeout.map(|timeout| tokio::time::Instant::now() + timeout);
        let Some(wanted) = self.database() else {
            return Ok(editor);
        };
        let here = editor.database().or_else(|| session.database().map(str::to_owned));
        if here.as_deref() == Some(wanted.as_str()) {
            return Ok(editor);
        }
        match editor
            .use_database(&wanted, CallOptions::new(deadline, cancel.clone()))
            .await
        {
            Ok(()) => Ok(editor),
            Err(tablepro_core::DriverError::Cancelled) => Err(AcquireError::Cancelled),
            // The engine binds a session's database when it connects.
            Err(tablepro_core::DriverError::Unsupported { .. }) => {
                self.reopen_in(
                    session,
                    editor,
                    (wanted, here),
                    (statement_timeout, close_timeout),
                    cancel,
                )
                .await
            }
            Err(error) => {
                lock(&self.state).work_in(here);
                Err(AcquireError::Moved {
                    database: wanted,
                    reason: crate::ui::error_text::driver_message(&error),
                })
            }
        }
    }

    /// Give up `editor` for a session opened in `wanted`. One holding a
    /// transaction stays: closing it would roll the transaction back. One
    /// the tab had set up goes only once a run has said what goes with it.
    async fn reopen_in(
        &self,
        session: &Arc<Session>,
        editor: Arc<dyn EditorSession>,
        (wanted, here): (String, Option<String>),
        (statement_timeout, close_timeout): (Option<Duration>, Duration),
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, AcquireError> {
        let here = here.or_else(|| lock(&self.state).login_database.clone());
        if here.as_deref() == Some(wanted.as_str()) {
            return Ok(editor);
        }
        let held = self.held(&editor);
        if held.in_transaction() {
            lock(&self.state).work_in(here);
            return Err(AcquireError::Moved {
                database: wanted,
                reason: crate::i18n::gettext("Commit or roll back the transaction first."),
            });
        }
        let told = std::mem::replace(&mut lock(&self.state).told_leaving, true);
        if !told && !held.state.is_empty() {
            return Err(AcquireError::LeavesBehind {
                database: wanted,
                state: held.state,
            });
        }
        // The session in the old database stays until one opens in the
        // new, so a move that fails keeps what the tab built there.
        let options = EditorSessionOptions {
            statement_timeout,
            database: Some(wanted.clone()),
            ..EditorSessionOptions::default()
        };
        let opened = match session.open_editor_session(options, cancel).await {
            Ok(opened) => opened,
            // Stopped, the tab stays on the database picked, so a run again
            // never goes to the one it left.
            Err(OperationError::Cancelled) => return Err(AcquireError::Cancelled),
            Err(error) => {
                lock(&self.state).work_in(here);
                return Err(AcquireError::Moved {
                    database: wanted,
                    reason: crate::ui::error_text::operation_error_message(&error),
                });
            }
        };
        // Stopped too late to end the open: the move is not made.
        if cancel.is_cancelled() {
            close_quietly(opened, close_timeout).await;
            return Err(AcquireError::Cancelled);
        }
        match self.adopt(session, opened.clone()) {
            Ok(()) => {
                close_quietly(editor, close_timeout).await;
                Ok(opened)
            }
            Err(orphan) => {
                close_quietly(orphan, close_timeout).await;
                Err(AcquireError::Cancelled)
            }
        }
    }

    fn lookup(&self, owner: &Arc<Session>) -> Lookup {
        let mut state = lock(&self.state);
        if state.closed {
            return Lookup::Closed;
        }
        // Told, what a lost session held stays noted until the move is
        // made: going back to its database still has to say it.
        let told = state.told_leaving;
        let untold = if told {
            SessionHold::default()
        } else {
            std::mem::take(&mut state.untold)
        };
        if !untold.is_empty() {
            return Lookup::Lost {
                stale: state.open.take().map(|open| open.editor),
                held: untold,
            };
        }
        match state.open.take() {
            Some(open)
                if open.owner.ptr_eq(&Arc::downgrade(owner)) && open.editor.state() != EditorSessionState::Lost =>
            {
                let editor = open.editor.clone();
                state.open = Some(open);
                Lookup::Ready(editor)
            }
            Some(open) if told => {
                state.untold = open.held;
                Lookup::Missing {
                    stale: Some(open.editor),
                }
            }
            Some(open) if !open.held.is_empty() => Lookup::Lost {
                stale: Some(open.editor),
                held: open.held,
            },
            stale => Lookup::Missing {
                stale: stale.map(|open| open.editor),
            },
        }
    }

    /// Resolves as `EditorSession::lost` does, for the session the tab has.
    pub fn lost(&self) -> Option<WaitForCancellationFutureOwned> {
        lock(&self.state).open.as_ref().map(|open| open.editor.lost())
    }

    /// What the last run left on `editor`.
    pub fn held(&self, editor: &Arc<dyn EditorSession>) -> SessionHold {
        let state = lock(&self.state);
        let open = state.open.as_ref().filter(|open| open.editor.id() == editor.id());
        open.map(|open| open.held.clone()).unwrap_or_default()
    }

    /// Record what a run left on `editor`.
    pub fn note(&self, editor: &Arc<dyn EditorSession>, held: SessionHold) {
        let mut state = lock(&self.state);
        if let Some(open) = state.open.as_mut().filter(|open| open.editor.id() == editor.id()) {
            open.held = held;
        }
    }

    /// Keep a newly opened session, or hand it back when the tab closed
    /// while it was opening.
    fn adopt(&self, owner: &Arc<Session>, editor: Arc<dyn EditorSession>) -> Result<(), Arc<dyn EditorSession>> {
        let mut state = lock(&self.state);
        if state.closed {
            return Err(editor);
        }
        state.open = Some(OpenEditor {
            owner: Arc::downgrade(owner),
            editor,
            held: SessionHold::default(),
        });
        state.told_leaving = false;
        state.untold = SessionHold::default();
        Ok(())
    }

    /// Let go of a session whose connection went during a run. The next
    /// run opens a new session, or is refused first when the run left
    /// something `untold`. Returns whether this slot held it.
    pub fn forget(&self, editor: &Arc<dyn EditorSession>, untold: SessionHold) -> bool {
        let mut state = lock(&self.state);
        let held = state.open.as_ref().is_some_and(|open| open.editor.id() == editor.id());
        if held {
            state.open = None;
            state.untold = untold;
        }
        held
    }

    /// Mark the tab gone and take its session to close. Every later
    /// open is closed straight away.
    pub fn close(&self) -> Option<Arc<dyn EditorSession>> {
        let mut state = lock(&self.state);
        state.closed = true;
        state.open.take().map(|open| open.editor)
    }
}

impl std::fmt::Debug for EditorSessionSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = lock(&self.state);
        f.debug_struct("EditorSessionSlot")
            .field("open", &state.open.is_some())
            .field("closed", &state.closed)
            .finish()
    }
}

pub async fn close_quietly(editor: Arc<dyn EditorSession>, close_timeout: Duration) {
    if tokio::time::timeout(close_timeout, editor.close()).await.is_err() {
        tracing::warn!("an editor session did not close in time");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(super) mod tests {
    use tablepro_core::TransactionState;
    use tablepro_test_support::{FakeEditorSession, FakeRun, Replies};

    use super::*;

    pub(crate) fn session_opening(
        editors: Vec<Arc<dyn EditorSession>>,
    ) -> (Arc<Session>, Arc<tablepro_test_support::FakeConnection>) {
        session_answering(editors.into_iter().map(tablepro_test_support::FakeReply::ok).collect())
    }

    fn session_answering(
        opens: Vec<tablepro_test_support::FakeReply<Arc<dyn EditorSession>>>,
    ) -> (Arc<Session>, Arc<tablepro_test_support::FakeConnection>) {
        use tablepro_session::fakes::{FakeConnector, FakeCredentialSource};
        use tablepro_session::operation::DefaultDeadlines;

        let mut script = tablepro_test_support::ConnectionScript::default();
        for open in opens {
            script.open_editor_session.once(open);
        }
        let (pending, connection) = FakeConnector::pending_session(FakeConnector::request().unwrap(), script);
        let session = Session::start(
            pending,
            tablepro_session::SessionDeps {
                connector: Arc::new(FakeConnector::new([])),
                credentials: Arc::new(FakeCredentialSource::new()),
                deadlines: Arc::new(DefaultDeadlines::new(tablepro_core::LivenessPolicy::DESKTOP)),
                tasks: crate::test_support::paused_tasks(),
                prompter: None,
            },
        );
        (session, connection)
    }

    fn answering() -> Arc<FakeEditorSession> {
        let mut runs = Replies::default();
        runs.always(FakeRun::completed(Vec::new()));
        Arc::new(FakeEditorSession::new(runs))
    }

    const CLOSE: Duration = Duration::from_secs(10);

    /// A session in `database` that cannot move while it lives, as on
    /// PostgreSQL.
    fn bound_to(database: &str) -> Arc<FakeEditorSession> {
        let editor = answering();
        editor.set_database(Some(database));
        editor.refuse_moves(tablepro_core::DriverError::Unsupported {
            feature: tablepro_core::UnsupportedFeature::DatabaseSwitching,
        });
        editor
    }

    /// A session that cannot open in the new database leaves the tab in its
    /// own, on the session it had and what it built there.
    #[tokio::test]
    async fn a_move_that_cannot_open_keeps_the_session_it_had() {
        let shop = bound_to("shop");
        let (session, _) = session_opening(vec![shop.clone()]);
        let slot = EditorSessionSlot::new();
        let first = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in shop");

        slot.set_database("analytics".to_owned());
        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(refused, Err(AcquireError::Moved { .. })),
            "{:?}",
            refused.err()
        );
        assert_eq!(shop.close_count(), 0, "the session in shop closed");
        assert_eq!(slot.database().as_deref(), Some("shop"));

        let again = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the session in shop");
        assert_eq!(again.id(), first.id());
    }

    /// Where a live session cannot move, the tab gets a session opened in
    /// its database, unless the one it has holds a transaction.
    #[tokio::test]
    async fn a_session_that_cannot_move_gives_way_unless_it_holds_a_transaction() {
        let (shop, analytics) = (bound_to("shop"), bound_to("analytics"));
        let (session, connection) = session_opening(vec![shop.clone(), analytics.clone()]);
        let slot = EditorSessionSlot::new();
        let first = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in shop");
        slot.note(&first, TransactionState::InTransaction.into());

        slot.set_database("analytics".to_owned());
        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(refused, Err(AcquireError::Moved { .. })),
            "{:?}",
            refused.err()
        );
        assert_eq!(slot.database().as_deref(), Some("shop"), "the tab left its transaction");
        assert_eq!(shop.close_count(), 0);

        slot.note(&first, TransactionState::Idle.into());
        slot.set_database("analytics".to_owned());
        let moved = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in analytics");
        assert_eq!(moved.database().as_deref(), Some("analytics"));
        assert_eq!(shop.close_count(), 1, "the session in shop stayed open");
        assert_eq!(
            tablepro_test_support::CallCounters::get(&connection.counters().open_editor_session),
            2
        );
    }

    /// A tab in shop that set up session settings there, then picked
    /// analytics.
    async fn moved_from_shop(session: &Arc<Session>) -> (EditorSessionSlot, tablepro_core::EditorSessionId) {
        let slot = EditorSessionSlot::new();
        let first = slot
            .acquire(session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in shop");
        slot.note(
            &first,
            SessionHold {
                transaction: Some(TransactionState::Idle),
                state: [SessionStateKind::SessionSettings].into(),
            },
        );
        slot.set_database("analytics".to_owned());
        (slot, first.id())
    }

    async fn assert_says_what_stays_behind(slot: &EditorSessionSlot, session: &Arc<Session>, to: &str) {
        let refused = slot.acquire(session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(
                &refused,
                Err(AcquireError::LeavesBehind { database, state })
                    if database == to && *state == [SessionStateKind::SessionSettings].into()
            ),
            "{:?}",
            refused.err()
        );
        assert_eq!(slot.database().as_deref(), Some(to), "the tab left the database picked");
    }

    #[tokio::test]
    async fn a_move_says_once_what_it_leaves_behind_then_goes_ahead() {
        let (shop, analytics) = (bound_to("shop"), bound_to("analytics"));
        let (session, connection) = session_opening(vec![shop.clone(), analytics.clone()]);
        let (slot, _) = moved_from_shop(&session).await;

        assert_says_what_stays_behind(&slot, &session, "analytics").await;
        assert_eq!(
            shop.close_count(),
            0,
            "the session in shop closed before the tab said so"
        );
        assert_eq!(
            tablepro_test_support::CallCounters::get(&connection.counters().open_editor_session),
            1
        );

        let moved = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in analytics");
        assert_eq!(moved.database().as_deref(), Some("analytics"));
        assert_eq!(shop.close_count(), 1, "the session in shop stayed open");
    }

    #[tokio::test]
    async fn switching_back_keeps_the_session_and_a_later_move_says_it_again() {
        let shop = bound_to("shop");
        let (session, _) = session_opening(vec![shop.clone()]);
        let (slot, first) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;

        slot.set_database("shop".to_owned());
        let back = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the session in shop");
        assert_eq!(back.id(), first);
        assert_eq!(shop.close_count(), 0);

        slot.set_database("reports".to_owned());
        assert_says_what_stays_behind(&slot, &session, "reports").await;
    }

    /// A connection opened without a database is in the one its login
    /// lands in, whose name only the server's list gives.
    #[tokio::test]
    async fn switching_back_to_the_logins_own_database_keeps_the_session() {
        let own = bound_to("shop");
        own.set_database(None);
        let (session, _) = session_opening(vec![own.clone()]);
        assert_eq!(session.database(), None);
        let (slot, first) = moved_from_shop(&session).await;
        slot.set_login_database(Some("shop".to_owned()));
        assert_says_what_stays_behind(&slot, &session, "analytics").await;

        slot.set_database("shop".to_owned());
        let back = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the login's own session");
        assert_eq!(back.id(), first);
        assert_eq!(own.close_count(), 0);
    }

    #[tokio::test]
    async fn a_told_move_that_cannot_open_keeps_what_the_tab_had_set_up() {
        let shop = bound_to("shop");
        let (session, _) = session_opening(vec![shop.clone()]);
        let (slot, first) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;

        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(refused, Err(AcquireError::Moved { .. })),
            "{:?}",
            refused.err()
        );

        let back = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the session in shop");
        assert_eq!(back.id(), first);
        assert_eq!(shop.close_count(), 0);
        assert_eq!(slot.database().as_deref(), Some("shop"));
    }

    /// Stop the run once its new session is being opened.
    async fn stopped_as_it_opens(
        slot: &EditorSessionSlot,
        session: &Arc<Session>,
        connection: &tablepro_test_support::FakeConnection,
    ) -> Result<Arc<dyn EditorSession>, AcquireError> {
        let cancel = CancellationToken::new();
        let stop = async {
            while tablepro_test_support::CallCounters::get(&connection.counters().open_editor_session) < 2 {
                tokio::task::yield_now().await;
            }
            cancel.cancel();
        };
        tokio::join!(slot.acquire(session, None, CLOSE, &cancel), stop).0
    }

    #[tokio::test]
    async fn a_move_stopped_as_its_session_opens_keeps_the_old_one() {
        use tablepro_test_support::FakeReply;

        let (shop, analytics) = (bound_to("shop"), bound_to("analytics"));
        let (session, connection) = session_answering(vec![
            FakeReply::ok(shop.clone()),
            FakeReply::StoppedWith(Ok(analytics.clone())),
        ]);
        let (slot, first) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;

        let stopped = stopped_as_it_opens(&slot, &session, &connection).await;
        assert!(matches!(stopped, Err(AcquireError::Cancelled)), "{:?}", stopped.err());

        assert_eq!(slot.database().as_deref(), Some("analytics"));
        slot.set_database("shop".to_owned());
        let back = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the session in shop");
        assert_eq!(back.id(), first);
        assert_eq!(shop.close_count(), 0);
    }

    #[tokio::test]
    async fn a_stopped_move_from_a_lost_session_still_says_what_went() {
        use tablepro_test_support::FakeReply;

        let (shop, analytics) = (bound_to("shop"), bound_to("analytics"));
        let (session, connection) = session_answering(vec![
            FakeReply::ok(shop.clone()),
            FakeReply::StoppedWith(Ok(analytics.clone())),
        ]);
        let (slot, _) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;
        shop.lose();

        let stopped = stopped_as_it_opens(&slot, &session, &connection).await;
        assert!(matches!(stopped, Err(AcquireError::Cancelled)), "{:?}", stopped.err());
        assert_eq!(analytics.close_count(), 1);

        slot.set_database("shop".to_owned());
        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(refused, Err(AcquireError::SessionLost(_))),
            "{:?}",
            refused.err()
        );
    }

    /// The run that stopped already said it, so losing the old connection
    /// before the next one stops nothing again.
    #[tokio::test]
    async fn an_old_session_lost_after_the_move_was_told_does_not_stop_the_next_run() {
        let (shop, analytics) = (bound_to("shop"), bound_to("analytics"));
        let (session, _) = session_opening(vec![shop.clone(), analytics.clone()]);
        let (slot, _) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;

        shop.lose();
        let moved = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("a session in analytics");
        assert_eq!(moved.database().as_deref(), Some("analytics"));
        assert_eq!(shop.close_count(), 1, "the lost session was left open");
    }

    #[tokio::test]
    async fn going_back_to_a_session_lost_after_the_move_was_told_says_what_went() {
        let shop = bound_to("shop");
        let (session, _) = session_opening(vec![shop.clone()]);
        let (slot, _) = moved_from_shop(&session).await;
        assert_says_what_stays_behind(&slot, &session, "analytics").await;
        shop.lose();
        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(matches!(refused, Err(AcquireError::Failed(_))), "{:?}", refused.err());

        slot.set_database("shop".to_owned());
        let refused = slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await;
        assert!(
            matches!(
                &refused,
                Err(AcquireError::SessionLost(held)) if held.state == [SessionStateKind::SessionSettings].into()
            ),
            "{:?}",
            refused.err()
        );
    }

    #[tokio::test]
    async fn a_tab_opens_its_editor_session_once_and_reuses_it() {
        let editor = answering();
        let (session, connection) = session_opening(vec![editor.clone()]);
        let slot = EditorSessionSlot::new();

        let first = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("an editor session");
        let second = slot
            .acquire(&session, None, CLOSE, &CancellationToken::new())
            .await
            .expect("the same editor session");

        assert_eq!(first.id(), second.id());
        assert_eq!(
            tablepro_test_support::CallCounters::get(&connection.counters().open_editor_session),
            1
        );
    }

    #[tokio::test]
    async fn a_new_window_session_replaces_the_old_editor_session() {
        let old_editor = answering();
        let new_editor = answering();
        let (old_session, _) = session_opening(vec![old_editor.clone()]);
        let (new_session, _) = session_opening(vec![new_editor.clone()]);
        let slot = EditorSessionSlot::new();

        for session in [old_session, new_session] {
            slot.acquire(&session, None, CLOSE, &CancellationToken::new())
                .await
                .expect("an editor session");
        }

        assert_eq!(old_editor.close_count(), 1, "the old session was left open");
        assert_eq!(new_editor.close_count(), 0);
    }

    #[tokio::test]
    async fn a_new_window_session_says_once_what_the_old_editor_session_held() {
        let (old_editor, new_editor) = (answering(), answering());
        let (old_session, _) = session_opening(vec![old_editor.clone()]);
        let (new_session, _) = session_opening(vec![new_editor.clone()]);
        let slot = EditorSessionSlot::new();
        let cancel = CancellationToken::new();
        let held = SessionHold {
            transaction: None,
            state: [tablepro_core::sql_syntax::SessionStateKind::TemporaryObjects].into(),
        };

        let editor = slot
            .acquire(&old_session, None, CLOSE, &cancel)
            .await
            .expect("an editor session");
        slot.note(&editor, held.clone());
        let refused = slot.acquire(&new_session, None, CLOSE, &cancel).await;
        assert!(
            matches!(&refused, Err(AcquireError::SessionLost(lost)) if *lost == held),
            "{:?}",
            refused.err()
        );
        assert_eq!(old_editor.close_count(), 1, "the old session was left open");
        assert!(slot.acquire(&new_session, None, CLOSE, &cancel).await.is_ok());
    }

    #[tokio::test]
    async fn a_session_opened_after_the_tab_closed_is_handed_back() {
        let editor: Arc<dyn EditorSession> = answering();
        let (session, _) = session_opening(Vec::new());
        let slot = EditorSessionSlot::new();

        assert!(slot.close().is_none());

        assert!(slot.adopt(&session, editor).is_err());
        assert!(matches!(
            slot.acquire(&session, None, CLOSE, &CancellationToken::new()).await,
            Err(AcquireError::Cancelled)
        ));
    }
}
