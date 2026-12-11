//! The grid's copy, display, find and highlight logic, shared by every
//! platform's app. None of it words a string or touches a GUI; the app lays
//! out the placeholders and clipboard a payload names.

pub mod clipboard;
pub mod copy;
pub mod date_display;
mod date_format;
pub mod display;
pub mod find;
mod hex_dump;
pub mod highlight;
mod thousands;

pub use date_format::DateFormat;
pub use hex_dump::hex_dump;
pub use thousands::Thousands;
