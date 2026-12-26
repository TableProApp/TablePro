//! What an editor session on CockroachDB does its own way.
//!
//! A schema change commits the user's open transaction and then runs
//! outside it, SAVEPOINT succeeds outside a transaction, and a cancel
//! request does not reach a cursor's query while its DECLARE waits for
//! the first row.

use tokio::sync::watch;

use super::statement_class::StatementClass;
use super::transaction_tracker::KnownState;

/// Answers inside an aborted transaction too.
pub(super) const TRANSACTION_STATUS: &str = "SHOW TRANSACTION STATUS";

/// Sent with the statement that opens a cursor's transaction. Behind a
/// pooler the server connection, and so the session, is known only for as
/// long as the transaction lasts.
pub(super) const SESSION_ID: &str = "SHOW session_id";

/// The session a cursor is declared in, named once the server has opened
/// the cursor's transaction.
#[derive(Debug, Clone)]
pub(crate) struct CursorSession(watch::Receiver<Option<String>>);

impl CursorSession {
    pub(super) fn unnamed() -> (watch::Sender<Option<String>>, Self) {
        let (name, named) = watch::channel(None);
        (name, Self(named))
    }

    /// The statement that stops the query behind the cursor, or `None`
    /// when the transaction never opened.
    pub(super) async fn cancel_sql(mut self) -> Option<String> {
        let id = self.0.wait_for(Option::is_some).await.ok()?.clone()?;
        Some(cancel_sql(&id))
    }
}

/// The query runs in a session of its own, on the node and in the
/// goroutine of the session that declared the cursor. No other session has
/// both, while the client's address is the same for every session on a
/// Unix socket.
fn cancel_sql(id: &str) -> String {
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    format!(
        "CANCEL QUERIES IF EXISTS (SELECT running.query_id FROM [SHOW CLUSTER STATEMENTS] AS running \
         JOIN [SHOW CLUSTER SESSIONS] AS behind ON behind.session_id = running.session_id \
         JOIN [SHOW CLUSTER SESSIONS] AS own \
         ON own.node_id = behind.node_id AND own.goroutine_id = behind.goroutine_id \
         WHERE own.session_id = '{id}' AND behind.session_id <> '{id}')"
    )
}

/// Whether the statement may have ended the transaction it ran in, which
/// every schema change does, also one that then fails.
pub(super) fn may_end_transaction(class: StatementClass, state: KnownState) -> bool {
    state == KnownState::InTransaction && matches!(class, StatementClass::Other { reports_rows: false })
}

pub(super) fn known_state(status: &str) -> Option<KnownState> {
    match status {
        "NoTxn" => Some(KnownState::Idle),
        "Open" => Some(KnownState::InTransaction),
        "Aborted" => Some(KnownState::Failed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_the_server_shows_is_the_transactions_state() {
        assert_eq!(known_state("NoTxn"), Some(KnownState::Idle));
        assert_eq!(known_state("Open"), Some(KnownState::InTransaction));
        assert_eq!(known_state("Aborted"), Some(KnownState::Failed));
        assert_eq!(known_state(""), None);
    }

    #[test]
    fn only_a_statement_that_can_be_a_schema_change_is_asked_about() {
        let schema_change = StatementClass::Other { reports_rows: false };

        assert!(may_end_transaction(schema_change, KnownState::InTransaction));
        assert!(!may_end_transaction(schema_change, KnownState::Idle));
        for kept in [StatementClass::RowSource, StatementClass::Other { reports_rows: true }] {
            assert!(!may_end_transaction(kept, KnownState::InTransaction), "{kept:?}");
        }
    }

    #[test]
    fn the_session_id_goes_into_the_cancel_as_letters_and_digits_only() {
        assert!(cancel_sql("18f4'a2").contains("behind.session_id <> '18f4a2'"));
    }

    #[tokio::test]
    async fn a_stop_waits_for_the_session_to_be_named() {
        let (name, session) = CursorSession::unnamed();
        let stopping = tokio::spawn(session.cancel_sql());
        name.send_replace(Some("18f4a2".to_owned()));

        let sql = stopping.await.expect("the stop").expect("a statement");
        assert!(sql.contains("own.session_id = '18f4a2'"), "{sql}");
    }

    #[tokio::test]
    async fn a_transaction_that_never_opened_has_no_query_to_stop() {
        let (name, session) = CursorSession::unnamed();
        drop(name);

        assert_eq!(session.cancel_sql().await, None);
    }
}
