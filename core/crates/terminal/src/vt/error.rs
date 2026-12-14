use ghostty_vt_sys::{
    GHOSTTY_INVALID_VALUE, GHOSTTY_IO_ERROR, GHOSTTY_LIMIT_EXCEEDED, GHOSTTY_NO_VALUE, GHOSTTY_OUT_OF_MEMORY,
    GHOSTTY_OUT_OF_SPACE, GHOSTTY_REJECTED, GHOSTTY_SUCCESS, GHOSTTY_UNSUPPORTED, GhosttyResult,
};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    OutOfMemory,
    InvalidValue,
    OutOfSpace,
    NoValue,
    Io,
    LimitExceeded,
    Rejected,
    Unsupported,
    Other(i32),
}

impl Failure {
    fn of(result: GhosttyResult) -> Self {
        match result {
            GHOSTTY_OUT_OF_MEMORY => Self::OutOfMemory,
            GHOSTTY_INVALID_VALUE => Self::InvalidValue,
            GHOSTTY_OUT_OF_SPACE => Self::OutOfSpace,
            GHOSTTY_NO_VALUE => Self::NoValue,
            GHOSTTY_IO_ERROR => Self::Io,
            GHOSTTY_LIMIT_EXCEEDED => Self::LimitExceeded,
            GHOSTTY_REJECTED => Self::Rejected,
            GHOSTTY_UNSUPPORTED => Self::Unsupported,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VtError {
    #[error("libghostty-vt could not create a {what}: {failure:?}")]
    CreateFailed { what: &'static str, failure: Failure },
    #[error("a terminal is at least one column and one row, not {cols}x{rows}")]
    InvalidSize { cols: u16, rows: u16 },
    #[error("column {x}, row {y} is outside the viewport")]
    InvalidPoint { x: u16, y: u32 },
    #[error("this terminal already has a render view")]
    ViewInUse,
    #[error("the render view belongs to another terminal")]
    WrongTerminal,
    #[error("{call} failed: {failure:?}")]
    CallFailed { call: &'static str, failure: Failure },
}

impl VtError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::CreateFailed { .. } => "terminal.create_failed",
            Self::InvalidSize { .. } => "terminal.invalid_size",
            Self::InvalidPoint { .. } => "terminal.invalid_point",
            Self::ViewInUse => "terminal.view_in_use",
            Self::WrongTerminal => "terminal.wrong_terminal",
            Self::CallFailed { .. } => "terminal.call_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PasteRefusal {
    #[error("the pasted text could run commands and needs the user's confirmation")]
    Unsafe,
    #[error(transparent)]
    Failed(#[from] VtError),
}

impl PasteRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsafe => "terminal.paste_unsafe",
            Self::Failed(error) => error.code(),
        }
    }
}

pub(super) fn check(call: &'static str, result: GhosttyResult) -> Result<(), VtError> {
    match result {
        GHOSTTY_SUCCESS => Ok(()),
        failure => Err(VtError::CallFailed {
            call,
            failure: Failure::of(failure),
        }),
    }
}

pub(super) fn check_create(what: &'static str, result: GhosttyResult) -> Result<(), VtError> {
    match result {
        GHOSTTY_SUCCESS => Ok(()),
        failure => Err(VtError::CreateFailed {
            what,
            failure: Failure::of(failure),
        }),
    }
}
