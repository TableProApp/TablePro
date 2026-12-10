use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::byte_limit::ByteLimit;
use crate::row_limit::RowLimit;

/// What one run of editor SQL is allowed to do.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub row_limit: RowLimit,
    pub byte_limit: ByteLimit,
    pub deadline: Option<Duration>,
    pub cancel: CancellationToken,
    /// Another statement of the same script runs next on this session, so
    /// the driver asks the server nothing of its own once this one ends:
    /// `ROW_COUNT()`, `FOUND_ROWS()` and the warnings stay the user's
    /// statement's. The run then reports `TransactionState::Unknown`.
    pub script_continues: bool,
}

impl RunOptions {
    pub fn new(cancel: CancellationToken) -> Self {
        Self {
            row_limit: RowLimit::EDITOR_DEFAULT,
            byte_limit: ByteLimit::EDITOR_DEFAULT,
            deadline: None,
            cancel,
            script_continues: false,
        }
    }

    pub fn with_row_limit(self, row_limit: RowLimit) -> Self {
        Self { row_limit, ..self }
    }

    pub fn with_byte_limit(self, byte_limit: ByteLimit) -> Self {
        Self { byte_limit, ..self }
    }

    pub fn with_deadline(self, deadline: Option<Duration>) -> Self {
        Self { deadline, ..self }
    }

    pub fn with_script_continues(self, script_continues: bool) -> Self {
        Self {
            script_continues,
            ..self
        }
    }
}
