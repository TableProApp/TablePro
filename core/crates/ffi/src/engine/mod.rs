// For an app that keeps its own library, sessions, safe mode, history and tunnels, and runs one engine on the core
// (docs/decisions/0010-macos-on-the-core.md). It takes values, never a saved row, and writes nothing to a store.
//
// `debugger` waits for the PL/SQL debugger of the Oracle driver and for `core::debug`.

mod catalog;
mod connect;
mod run;
mod session;
mod tunnel;
mod value;

pub use connect::{EngineOptions, connect_engine};
pub use session::EngineSession;
pub use value::{EngineParameter, EngineValue, EngineValueKind};
