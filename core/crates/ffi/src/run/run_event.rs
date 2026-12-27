use tablepro_core::{RunEnd, RunSummary, ServerNotice, TransactionState, Truncation};

use crate::error::{BoxedErrorInfo, CoreError};
use crate::results::ResultColumnInfo;

/// One thing that happened in a run, in the order it happened. Rows that
/// arrive between two drains come as one `RowsAppended` with the set's
/// row count at the last append.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RunEvent {
    ResultSetStarted {
        set_index: u32,
        columns: Vec<ResultColumnInfo>,
    },
    /// The columns of a set whose types the driver knew only once rows
    /// arrived.
    ColumnsResolved {
        set_index: u32,
        columns: Vec<ResultColumnInfo>,
    },
    RowsAppended {
        set_index: u32,
        row_count: u64,
    },
    RowLimitReached {
        set_index: u32,
        retained: u64,
    },
    // The run kept `limit_bytes` of rows; the set's rows after its first `retained` were read and not kept.
    ByteLimitReached {
        set_index: u32,
        retained: u64,
        limit_bytes: u64,
    },
    ResultSetFinished {
        set_index: u32,
        row_count: u64,
        // Every row the statement produced, where the engine counted past the limit.
        total_rows: Option<u64>,
        truncation: TruncationTag,
    },
    CommandCompleted {
        rows_affected: Option<u64>,
    },
    /// Something the server said that is not an error.
    Notice {
        severity: String,
        message: String,
        code: Option<String>,
        // Set on an error or a warning of the unit the statement compiled.
        unit: Option<CompiledUnit>,
    },
    /// The run raised more notices than it keeps; `retained` came before
    /// this and the rest are gone.
    NoticeLimitReached {
        retained: u64,
    },
    /// The last event of every run, with the transaction the editor's
    /// connection is left in.
    Finished {
        outcome: RunOutcome,
        transaction: TransactionStateTag,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CompiledUnit {
    // None where the statement named none.
    pub schema: Option<String>,
    pub name: String,
    // The server's own word, such as PACKAGE BODY.
    pub kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransactionStateTag {
    Idle,
    InTransaction,
    /// A statement failed inside the transaction, so the rest is refused
    /// until it is rolled back.
    Failed,
    Unknown,
}

impl From<TransactionState> for TransactionStateTag {
    fn from(state: TransactionState) -> Self {
        match state {
            TransactionState::Idle => Self::Idle,
            TransactionState::InTransaction => Self::InTransaction,
            TransactionState::Failed => Self::Failed,
            TransactionState::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TruncationTag {
    Complete,
    /// The statement was stopped at the row limit.
    ServerStopped,
    /// There were rows past the limit, which were not kept.
    ReadPastLimit,
    ByteLimit,
}

/// How a run ended. A statement the server refused is `Failed`, not an
/// error of the call.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RunOutcome {
    Completed { elapsed_ms: u64 },
    Failed { info: BoxedErrorInfo },
    Cancelled,
    TimedOut { server_cancelled: bool },
}

impl RunOutcome {
    pub(crate) fn with_transaction<E: Into<CoreError>>(result: Result<RunSummary, E>) -> (Self, TransactionStateTag) {
        let transaction = result
            .as_ref()
            .map_or(TransactionStateTag::Unknown, |summary| summary.transaction_state.into());
        (Self::of(result), transaction)
    }

    pub(crate) fn of<E: Into<CoreError>>(result: Result<RunSummary, E>) -> Self {
        match result {
            Ok(summary) => match summary.end {
                RunEnd::Completed => Self::Completed {
                    elapsed_ms: u64::try_from(summary.elapsed.as_millis()).unwrap_or(u64::MAX),
                },
                RunEnd::Failed(error) => Self::from(CoreError::from(error)),
                RunEnd::Cancelled => Self::Cancelled,
                RunEnd::TimedOut { server_cancelled } => Self::TimedOut { server_cancelled },
            },
            Err(error) => Self::from(error.into()),
        }
    }
}

impl From<CoreError> for RunOutcome {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Cancelled => Self::Cancelled,
            CoreError::Failed { info } => Self::Failed { info },
        }
    }
}

impl From<Truncation> for TruncationTag {
    fn from(truncation: Truncation) -> Self {
        match truncation {
            Truncation::Complete => Self::Complete,
            Truncation::ServerStopped => Self::ServerStopped,
            Truncation::ReadPastLimit => Self::ReadPastLimit,
            Truncation::ByteLimit => Self::ByteLimit,
        }
    }
}

impl From<ServerNotice> for RunEvent {
    fn from(notice: ServerNotice) -> Self {
        Self::Notice {
            severity: notice.severity,
            message: notice.message,
            code: notice.code.as_ref().map(ToString::to_string),
            unit: notice.unit.map(|unit| CompiledUnit {
                schema: unit.schema,
                name: unit.name,
                kind: unit.kind,
            }),
        }
    }
}
