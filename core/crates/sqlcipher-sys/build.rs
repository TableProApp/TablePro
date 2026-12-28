//! Compiles SQLCipher with the cryptography left to `src/provider.rs`.

use std::env;
use std::path::PathBuf;

const OPTIONS: [(&str, Option<&str>); 34] = [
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
    // The SQL the distributions' SQLite and the copy sqlx ships took, as far as an option alone
    // gives it. What it cannot give, and what is left out on purpose, is in core ADR 0150.
    ("SQLITE_ENABLE_API_ARMOR", None),
    ("SQLITE_ENABLE_COLUMN_METADATA", None),
    ("SQLITE_ENABLE_DBPAGE_VTAB", None),
    ("SQLITE_ENABLE_DBSTAT_VTAB", None),
    ("SQLITE_ENABLE_FTS3", None),
    ("SQLITE_ENABLE_FTS3_PARENTHESIS", None),
    ("SQLITE_ENABLE_FTS4", None),
    ("SQLITE_ENABLE_FTS5", None),
    ("SQLITE_ENABLE_GEOPOLY", None),
    ("SQLITE_ENABLE_MATH_FUNCTIONS", None),
    ("SQLITE_ENABLE_PERCENTILE", None),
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

/// How SQLCipher keys a file attached without a `KEY`, and `VACUUM INTO` attaches the one it writes.
/// A plain main file whose pages keep bytes at their end, as every one Apple's SQLite makes does,
/// passes the second test with no key to pass on, and the attach fails as a misuse, which sqlx takes
/// for a broken connection (core ADR 0158).
const KEYED: &str = "if( nKey || sqlite3BtreeGetRequestedReserve(db->aDb[0].pBt)>0 ){";
const KEYED_WITH_A_KEY: &str = "if( nKey ){";

/// The amalgamation with that one line changed, in the build's own folder.
#[expect(clippy::expect_used, reason = "a source that is not the pinned one ends the build")]
fn patched_source() -> PathBuf {
    let original = sqlcipher_src::source_dir().join(sqlcipher_src::SOURCE_FILE);
    println!("cargo::rerun-if-changed={}", original.display());
    let text = std::fs::read_to_string(&original).expect("the crate ships the amalgamation");
    assert_eq!(
        text.matches(KEYED).count(),
        1,
        "SQLCipher keys an attached file another way now"
    );
    let patched = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it")).join(sqlcipher_src::SOURCE_FILE);
    std::fs::write(&patched, text.replace(KEYED, KEYED_WITH_A_KEY)).expect("the build's folder takes the source");
    patched
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let apple = env::var("CARGO_CFG_TARGET_VENDOR").is_ok_and(|vendor| vendor == "apple");
    if apple && env::var_os("CARGO_FEATURE_ON_APPLE").is_none() {
        return;
    }
    let mut build = cc::Build::new();
    build
        .file(patched_source())
        .include(sqlcipher_src::source_dir())
        .warnings(false)
        // The process may hold a second SQLite, the distribution's, through GTK. Hidden, neither
        // copy's functions can stand in for the other's.
        .flag_if_supported("-fvisibility=hidden")
        .cargo_metadata(false);
    for (name, value) in OPTIONS {
        build.define(name, value);
    }
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        build.define("HAVE_LOCALTIME_R", None).define("HAVE_FDATASYNC", None);
    }
    build.compile("tablepro_sqlcipher");

    if let Some(out) = env::var_os("OUT_DIR") {
        println!("cargo::rustc-link-search=native={}", out.display());
    }
    // Whole, because sqlx's calls come from crates a linker that reads archives once meets later.
    println!("cargo::rustc-link-lib=static:+whole-archive=tablepro_sqlcipher");
}
