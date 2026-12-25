//! Compiles SQLCipher with the cryptography left to `src/provider.rs`.

use std::env;

const OPTIONS: [(&str, Option<&str>); 32] = [
    ("SQLITE_HAS_CODEC", None),
    ("SQLCIPHER_CRYPTO_CUSTOM", Some("tablepro_sqlcipher_provider_setup")),
    // The default log goes to stderr, and `PRAGMA cipher_log` would write one to any path.
    ("SQLCIPHER_OMIT_LOG", None),
    ("SQLCIPHER_OMIT_LOG_DEVICE", None),
    // SQLCipher does not compile without the next four.
    ("SQLITE_EXTRA_INIT", Some("sqlcipher_extra_init")),
    ("SQLITE_EXTRA_INIT_MUTEXED", Some("sqlcipher_extra_init")),
    ("SQLITE_EXTRA_SHUTDOWN", Some("sqlcipher_extra_shutdown")),
    // Temporary tables stay in memory, so what an encrypted file holds never reaches a temporary file.
    ("SQLITE_TEMP_STORE", Some("2")),
    ("SQLITE_THREADSAFE", Some("1")),
    // What the distributions' SQLite and the copy sqlx ships were compiled with, so moving to this
    // one takes no SQL away from anybody.
    ("SQLITE_ENABLE_API_ARMOR", None),
    ("SQLITE_ENABLE_COLUMN_METADATA", None),
    ("SQLITE_ENABLE_DBSTAT_VTAB", None),
    ("SQLITE_ENABLE_FTS3", None),
    ("SQLITE_ENABLE_FTS3_PARENTHESIS", None),
    ("SQLITE_ENABLE_FTS4", None),
    ("SQLITE_ENABLE_FTS5", None),
    ("SQLITE_ENABLE_GEOPOLY", None),
    ("SQLITE_ENABLE_MATH_FUNCTIONS", None),
    ("SQLITE_ENABLE_PREUPDATE_HOOK", None),
    ("SQLITE_ENABLE_RTREE", None),
    ("SQLITE_ENABLE_SESSION", None),
    ("SQLITE_ENABLE_STAT4", None),
    ("SQLITE_ENABLE_STMTVTAB", None),
    ("SQLITE_ENABLE_UNLOCK_NOTIFY", None),
    ("SQLITE_MAX_VARIABLE_NUMBER", Some("250000")),
    ("SQLITE_SECURE_DELETE", None),
    ("SQLITE_SOUNDEX", None),
    ("SQLITE_USE_URI", None),
    ("HAVE_ISNAN", None),
    ("HAVE_STDINT_H", None),
    ("HAVE_USLEEP", Some("1")),
    ("NDEBUG", None),
];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let apple = env::var("CARGO_CFG_TARGET_VENDOR").is_ok_and(|vendor| vendor == "apple");
    if apple && env::var_os("CARGO_FEATURE_ON_APPLE").is_none() {
        return;
    }
    let source = sqlcipher_src::source_dir().join(sqlcipher_src::SOURCE_FILE);
    println!("cargo::rerun-if-changed={}", source.display());

    let mut build = cc::Build::new();
    build
        .file(&source)
        .include(sqlcipher_src::source_dir())
        .warnings(false)
        // The process may hold a second SQLite, the distribution's, through GTK. Hidden, neither
        // copy's functions can stand in for the other's.
        .flag_if_supported("-fvisibility=hidden")
        .cargo_metadata(false);
    for (name, value) in OPTIONS {
        build.define(name, value);
    }
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // `load_extension()` worked in SQL on Windows and never on Linux; each keeps what it had.
        build.define("SQLITE_ENABLE_LOAD_EXTENSION", "1");
    } else {
        build.define("HAVE_LOCALTIME_R", None).define("HAVE_FDATASYNC", None);
    }
    build.compile("tablepro_sqlcipher");

    if let Some(out) = env::var_os("OUT_DIR") {
        println!("cargo::rustc-link-search=native={}", out.display());
    }
    // Whole, because sqlx's calls come from crates a linker that reads archives once meets later.
    println!("cargo::rustc-link-lib=static:+whole-archive=tablepro_sqlcipher");
}
