// What turns `tablepro-sync`'s parts into the running sync of one app (core ADR 0103): the engines over the host's
// stores and services, which call reaches which engine, the moves between providers, the device's secrets, Team
// Library and the names the key flows' answers carry. The FFI wraps it for the Swift and C# apps, and the Linux
// app will open it directly.

pub mod engines;
pub mod keys;
pub mod live;
pub mod moves;
pub mod names;
pub mod open;
pub mod secrets;
pub mod service;
pub mod team_library;

pub use open::{HostAccount, HostConfig, OpenParts, Platform};
pub use service::{HostStatus, SyncHost};
