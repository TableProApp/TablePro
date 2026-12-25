//! What an editor session on CockroachDB does its own way.
//!
//! A schema change commits the user's open transaction and then runs
//! outside it, SAVEPOINT succeeds outside a transaction, and a cancel
//! request does not reach a cursor's query while its DECLARE waits for
//! the first row.

use std::future::poll_fn;
use std::task::Poll;

use tablepro_core::{DriverError, LossPhase};
use tokio_postgres::{Client, SimpleQueryMessage};

use super::statement_class::StatementClass;
use super::transaction_tracker::KnownState;
use crate::errors::map_error;
use crate::physical::PgRawConnection;

/// Answers inside an aborted transaction too.
pub(super) const TRANSACTION_STATUS: &str = "SHOW TRANSACTION STATUS";

/// Makes a schema change fail inside a read-only transaction, as it does
/// on PostgreSQL. Without it the change commits that transaction and runs
/// in one of its own. A release before the setting needs nothing.
const KEEP_TRANSACTION_SQL: &str = "\
SELECT pg_catalog.set_config('autocommit_before_ddl', 'off', false)
FROM pg_catalog.pg_settings WHERE name = 'autocommit_before_ddl'";

const SESSION_SQL: &str = "SELECT session_id FROM [SHOW session_id]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CockroachSession {
    id: String,
}

impl CockroachSession {
    /// Asked on a connection nothing drives yet.
    pub(crate) async fn read(
        client: &Client,
        connection: &mut PgRawConnection,
        read_only: bool,
    ) -> Result<Self, DriverError> {
        let asking = async {
            if read_only {
                client.simple_query(KEEP_TRANSACTION_SQL).await?;
            }
            client.simple_query(SESSION_SQL).await
        };
        let driving = poll_fn(|cx| {
            loop {
                match connection.poll_message(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Some(Ok(_))) => {}
                    Poll::Ready(Some(Err(_)) | None) => return Poll::Ready(()),
                }
            }
        });
        let answer = tokio::select! {
            biased;
            answer = asking => answer.map_err(|error| map_error(&error))?,
            () = driving => {
                return Err(DriverError::ConnectionLost {
                    during: LossPhase::Idle,
                });
            }
        };
        let id = answer.iter().find_map(|message| match message {
            SimpleQueryMessage::Row(row) => row.get(0),
            _ => None,
        });
        id.map(|id| Self { id: id.to_owned() })
            .ok_or_else(|| DriverError::Protocol("the server returned no session id".to_owned()))
    }

    /// The query behind a cursor runs in a session of its own, which
    /// shares only the client's address with the one that declared it.
    pub(crate) fn cancel_sql(&self) -> String {
        let id: String = self.id.chars().filter(char::is_ascii_alphanumeric).collect();
        format!(
            "CANCEL QUERIES IF EXISTS (SELECT query_id FROM [SHOW CLUSTER STATEMENTS] \
             WHERE session_id <> '{id}' AND client_address = \
             (SELECT client_address FROM [SHOW CLUSTER SESSIONS] WHERE session_id = '{id}'))"
        )
    }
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
        let session = CockroachSession {
            id: "18f4'a2".to_owned(),
        };

        assert!(session.cancel_sql().contains("session_id <> '18f4a2'"));
    }
}
