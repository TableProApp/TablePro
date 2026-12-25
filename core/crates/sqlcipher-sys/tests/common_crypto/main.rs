//! A file written here opens with SQLCipher on CommonCrypto, which is what the macOS app links, and
//! the other way round. Both sides build from the same source, so a failure is this crate's provider.
#![cfg(all(target_vendor = "apple", feature = "on-apple"))]
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "a test on macOS alone, whose program that does not run fails it"
)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;

use libsqlite3_sys::{SQLITE_OK, sqlite3_close, sqlite3_errmsg, sqlite3_exec, sqlite3_open};
use sqlcipher_sys as _;

const RAW_KEY: &str = "x'2DD29CA851E7B56E4697B0E1F08507293D761A05CE4D1B628663F411A8086D99'";
const KEYS: [&str; 3] = ["it's a \"key\"", "mật khẩu", RAW_KEY];
const FILL: &str = "CREATE TABLE t(a); \
                    WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) \
                    INSERT INTO t SELECT printf('row %05d', i) FROM n;";
const READ: &str = "SELECT count(*) || ' ' || max(a) FROM t; PRAGMA integrity_check;";

/// The other SQLCipher, as a program that runs the statements it is given.
fn common_crypto(folder: &Path) -> PathBuf {
    let program = folder.join("run");
    let source = sqlcipher_src::source_dir();
    let output = Command::new("xcrun")
        .args(["clang", "-O1", "-w"])
        .args([
            "-DSQLITE_HAS_CODEC",
            "-DSQLCIPHER_CRYPTO_CC",
            "-DSQLITE_TEMP_STORE=2",
            "-DSQLITE_THREADSAFE=1",
            "-DSQLITE_EXTRA_INIT=sqlcipher_extra_init",
            "-DSQLITE_EXTRA_SHUTDOWN=sqlcipher_extra_shutdown",
        ])
        .arg("-I")
        .arg(source)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common_crypto/run.c"))
        .arg(source.join(sqlcipher_src::SOURCE_FILE))
        .args(["-framework", "Security", "-framework", "CoreFoundation", "-o"])
        .arg(&program)
        .output()
        .expect("clang runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    program
}

fn there(program: &Path, file: &Path, statements: &[String]) -> Result<String, String> {
    let output = Command::new(program)
        .arg(file)
        .args(statements)
        .output()
        .expect("it runs");
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
    }
}

fn here(file: &Path, statements: &[String]) -> Result<String, String> {
    unsafe extern "C" fn keep(rows: *mut c_void, count: c_int, values: *mut *mut c_char, _: *mut *mut c_char) -> c_int {
        if count > 0 {
            let rows = unsafe { &mut *rows.cast::<String>() };
            rows.push_str(&unsafe { CStr::from_ptr(*values) }.to_string_lossy());
            rows.push('\n');
        }
        0
    }
    let mut rows = String::new();
    let mut db = std::ptr::null_mut();
    let path = CString::new(file.to_str().expect("a UTF-8 path")).expect("no NUL");
    unsafe {
        assert_eq!(sqlite3_open(path.as_ptr(), &raw mut db), SQLITE_OK);
        let mut outcome = Ok(());
        for statement in statements {
            let sql = CString::new(statement.as_str()).expect("no NUL");
            let rc = sqlite3_exec(
                db,
                sql.as_ptr(),
                Some(keep),
                (&raw mut rows).cast(),
                std::ptr::null_mut(),
            );
            if rc != SQLITE_OK {
                outcome = Err(CStr::from_ptr(sqlite3_errmsg(db)).to_string_lossy().into_owned());
                break;
            }
        }
        assert_eq!(sqlite3_close(db), SQLITE_OK);
        outcome.map(|()| rows)
    }
}

fn keyed(key: &str, version: u8, then: &str) -> Vec<String> {
    vec![
        format!("PRAGMA key = '{}'", key.replace('\'', "''")),
        format!("PRAGMA cipher_compatibility = {version}"),
        then.to_owned(),
    ]
}

#[test]
fn a_file_opens_on_both_sides_whichever_wrote_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let program = common_crypto(folder.path());
    let expected = "3000 row 03000\nok\n";

    for version in 1..=4 {
        for (index, key) in KEYS.into_iter().enumerate() {
            let case = format!("version {version}, key {index}");
            let from_here = folder.path().join(format!("here-{version}-{index}.db"));
            here(&from_here, &keyed(key, version, FILL)).expect(&case);
            let read = there(&program, &from_here, &keyed(key, version, READ)).expect(&case);
            assert!(read.ends_with(expected), "{case}: {read}");

            let from_there = folder.path().join(format!("there-{version}-{index}.db"));
            there(&program, &from_there, &keyed(key, version, FILL)).expect(&case);
            let read = here(&from_there, &keyed(key, version, READ)).expect(&case);
            assert!(read.ends_with(expected), "{case}: {read}");

            for file in [&from_here, &from_there] {
                let bytes = std::fs::read(file).expect("the file");
                assert!(!bytes.starts_with(b"SQLite format 3"), "{case}");
                assert!(!bytes.windows(4).any(|window| window == b"row "), "{case}");
                assert!(here(file, &keyed("another key", version, READ)).is_err(), "{case}");
            }
        }
    }
}
