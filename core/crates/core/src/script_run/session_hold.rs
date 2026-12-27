use std::collections::BTreeSet;

use crate::sql_syntax::SessionStateKind;
use crate::transaction_state::TransactionState;

/// What an editor session holds that goes with its connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionHold {
    /// Where the transaction stood when a run last heard.
    pub transaction: Option<TransactionState>,
    pub state: BTreeSet<SessionStateKind>,
}

impl SessionHold {
    /// A transaction the server rolls back when the connection goes.
    pub fn in_transaction(&self) -> bool {
        matches!(
            self.transaction,
            Some(TransactionState::InTransaction | TransactionState::Failed)
        )
    }

    /// Losing the connection loses nothing.
    pub fn is_empty(&self) -> bool {
        !self.in_transaction() && self.state.is_empty()
    }
}

impl From<TransactionState> for SessionHold {
    fn from(transaction: TransactionState) -> Self {
        Self {
            transaction: Some(transaction),
            state: BTreeSet::new(),
        }
    }
}
