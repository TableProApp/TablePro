//! The server's own sessions: how an engine lists them and ends one.

mod processes;

pub use processes::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessColumn, ProcessList, ProcessUnsupported, QUERY_TEXT_LIMIT,
    ServerProcess,
};
