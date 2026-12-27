//! The server's own sessions: how an engine lists them, says which waits for which, and ends one.

mod locks;
mod processes;

pub use locks::{LockWait, uptime_seconds};
pub use processes::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessColumn, ProcessList, ProcessUnsupported, QUERY_TEXT_LIMIT,
    ServerProcess,
};
