use std::sync::Arc;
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
    pub script_part: ScriptPart,
}

/// Where a run sits in a script the batch loop sends one statement at a
/// time. A driver sets its session up once before the first and asks the
/// server its own questions once after the last, so nothing of its own
/// goes between two of the user's statements: `ROW_COUNT()`,
/// `FOUND_ROWS()` and the warnings stay the statement's before, as in one
/// run of the whole text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ScriptPart {
    /// A run of its own, or a script of one statement.
    #[default]
    Whole,
    /// The first of several, with the text of every statement the script
    /// sends, so the driver knows what all of them need.
    First(Arc<[String]>),
    Middle,
    Last,
}

impl ScriptPart {
    /// Another statement of the same script runs next. A driver that holds
    /// its questions back then reports `TransactionState::Unknown`.
    pub fn continues(&self) -> bool {
        matches!(self, Self::First(_) | Self::Middle)
    }
}

impl RunOptions {
    pub fn new(cancel: CancellationToken) -> Self {
        Self {
            row_limit: RowLimit::EDITOR_DEFAULT,
            byte_limit: ByteLimit::EDITOR_DEFAULT,
            deadline: None,
            cancel,
            script_part: ScriptPart::Whole,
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

    pub fn with_script_part(self, script_part: ScriptPart) -> Self {
        Self { script_part, ..self }
    }
}
