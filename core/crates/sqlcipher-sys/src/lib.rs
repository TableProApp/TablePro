//! SQLCipher, which is SQLite with every page encrypted, compiled from source with its cryptography
//! done by AWS-LC (core ADR 0150).
//!
//! It is the process's one SQLite: a crate that calls through `libsqlite3-sys` or sqlx reaches this
//! copy once something links this crate, which `use sqlcipher_sys as _;` is enough for.

#[cfg(any(not(target_vendor = "apple"), feature = "on-apple"))]
mod provider;

#[cfg(any(not(target_vendor = "apple"), feature = "on-apple"))]
unsafe extern "C" {
    /// Sets the key of one of a connection's databases, before anything reads its file. It never says
    /// whether the key is right: the first read does.
    pub fn sqlite3_key_v2(
        database: *mut libsqlite3_sys::sqlite3,
        name: *const std::ffi::c_char,
        key: *const std::ffi::c_void,
        length: std::ffi::c_int,
    ) -> std::ffi::c_int;
}
