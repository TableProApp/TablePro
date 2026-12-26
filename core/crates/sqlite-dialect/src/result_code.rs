//! SQLite's result codes (sqlite.org/rescode.html), under their own names.

pub const SQLITE_ERROR: i32 = 1;
pub const SQLITE_BUSY: i32 = 5;
pub const SQLITE_READONLY: i32 = 8;
pub const SQLITE_INTERRUPT: i32 = 9;
pub const SQLITE_IOERR: i32 = 10;
pub const SQLITE_CANTOPEN: i32 = 14;
pub const SQLITE_CONSTRAINT: i32 = 19;
pub const SQLITE_NOTADB: i32 = 26;
pub const SQLITE_CONSTRAINT_FOREIGNKEY: i32 = 787;
