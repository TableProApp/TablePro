//! The Java Debug Wire Protocol, as far as Oracle's server speaks it. The server is the program being debugged: it
//! connects to a listener here from inside DBMS_DEBUG_JDWP.CONNECT_TCP.

mod class_info;
mod connection;
mod events;
mod listener;
mod packet;
mod requests;
mod session;
mod virtual_machine;

#[cfg(test)]
mod recording;
#[cfg(test)]
mod responding_peer;

pub(super) use listener::{Accepted, Bind, Listener};
pub(super) use session::{JdwpParts, JdwpSession, start_failure};
