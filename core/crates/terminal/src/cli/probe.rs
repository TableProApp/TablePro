use std::ffi::OsStr;
use std::io::Read;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tablepro_process::{Inherit, Program};

use super::CliFlavour;

const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
const OUTPUT_CAP: u64 = 64 * 1024;
const POLL: Duration = Duration::from_millis(20);
const ODBC_WITH_STRICT: u32 = 18;
const GO_WITH_SERVER_NAME: (u32, u32) = (1, 9);

// The binary's name says nothing: Homebrew's mariadb formula installs MariaDB's client as `mysql`. The family's token in
// its version text comes from the build, so it survives a rename.
pub fn detect_flavour(program: &Program) -> CliFlavour {
    let name = program.path().file_stem().and_then(OsStr::to_str).unwrap_or_default();
    classify_flavour(
        name,
        version_output(program, version_argument(name), VERSION_TIMEOUT).as_deref(),
    )
}

// The argument that prints a client's version and exits 0. The ODBC sqlcmd refuses `--version`, and both builds name
// their version in `-?`.
pub fn version_argument(name: &str) -> &'static str {
    match is_sqlcmd(name) {
        true => "-?",
        false => "--version",
    }
}

fn is_sqlcmd(name: &str) -> bool {
    name.eq_ignore_ascii_case("sqlcmd")
}

// MariaDB prints `mariadb from 12.3.3-MariaDB, client 15.2 for ...`, MySQL `mysql  Ver 8.4.11 for macos26.6 on arm64`.
pub fn classify_flavour(name: &str, version_output: Option<&str>) -> CliFlavour {
    let output = version_output.map(str::trim).filter(|output| !output.is_empty());
    if is_sqlcmd(name) {
        return output.map_or(CliFlavour::Unidentified, sqlcmd_flavour);
    }
    match output {
        Some(output) if output.to_ascii_lowercase().contains("mariadb") => CliFlavour::MariaDb,
        Some(_) => CliFlavour::MySql,
        // The names MariaDB gave its clients in 11.0 are MariaDB's whatever the probe could not say.
        None if name.eq_ignore_ascii_case("mariadb") || name.eq_ignore_ascii_case("mariadb-dump") => {
            CliFlavour::MariaDb
        }
        None => CliFlavour::Unidentified,
    }
}

// The Go build prints `Version: v1.11.0`, the ODBC one `Version 18.7.0001.1 Linux`. Before 18 the ODBC one took no letter
// after `-N` and ignores one, so `-Ns` asks it for ordinary TLS (sqlcmd 17.12). Before 1.9 the Go one read `-F` as the
// layout of its results.
fn sqlcmd_flavour(output: &str) -> CliFlavour {
    let versions = output
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("Version"));
    for version in versions {
        if let Some(go) = version.strip_prefix(": v") {
            return match major_and_minor(go) {
                Some(number) if number >= GO_WITH_SERVER_NAME => CliFlavour::GoSqlcmd,
                _ => CliFlavour::Unidentified,
            };
        }
        if major_and_minor(version.trim_start()).is_some_and(|(major, _)| major >= ODBC_WITH_STRICT) {
            return CliFlavour::OdbcSqlcmd;
        }
    }
    CliFlavour::Unidentified
}

fn major_and_minor(version: &str) -> Option<(u32, u32)> {
    let mut numbers = version.split('.').map(|number| number.trim().parse::<u32>().ok());
    Some((numbers.next()??, numbers.next()??))
}

fn version_output(program: &Program, argument: &str, timeout: Duration) -> Option<String> {
    let spawned = tablepro_process::command(program, Inherit::Minimal(&[]))
        .arg(argument)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(%error, program = %program.path().display(), "could not ask the client its version");
            return None;
        }
    };
    let stdout = child.stdout.take()?;
    let (sender, received) = mpsc::channel();
    // Read beside the wait, so a child that fills the pipe before it exits does not hang until the deadline.
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let read = stdout.take(OUTPUT_CAP).read_to_end(&mut output);
        let _ = sender.send(read.map(|_| output));
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
            Ok(None) => {
                tracing::debug!(program = %program.path().display(), "the client did not name its version in time");
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Err(error) => {
                tracing::debug!(%error, program = %program.path().display(), "could not wait for the client's version");
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    // A grandchild could keep the pipe open after the child exits, so the read gets only what is left of the deadline.
    let left = deadline.saturating_duration_since(Instant::now()).max(POLL);
    let output = received.recv_timeout(left).ok()?.ok()?;
    String::from_utf8(output).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_text_decides_before_the_name() {
        assert_eq!(
            classify_flavour("mariadb", Some("mysql  Ver 8.4.11 for Linux")),
            CliFlavour::MySql
        );
        assert_eq!(
            classify_flavour("mysql", Some("mysql from 11.4.2-MariaDB, client 15.2")),
            CliFlavour::MariaDb
        );
        assert_eq!(classify_flavour("mysql", Some("  \n")), CliFlavour::Unidentified);
        assert_eq!(classify_flavour("MariaDB-Dump", None), CliFlavour::MariaDb);
        assert_eq!(classify_flavour("mysql", None), CliFlavour::Unidentified);
    }
}

#[cfg(test)]
#[cfg(unix)]
mod unix_tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) -> Program {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Program::absolute(path).unwrap()
    }

    #[test]
    fn a_mariadb_client_installed_as_mysql_is_mariadb() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(
            dir.path(),
            "mysql",
            "echo '/opt/homebrew/bin/mysql from 12.3.3-MariaDB, client 15.2 for osx10.21 (arm64)'",
        );

        assert_eq!(detect_flavour(&program), CliFlavour::MariaDb);
    }

    #[test]
    fn a_mysql_client_is_mysql() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(
            dir.path(),
            "mysql",
            "echo 'mysql  Ver 8.4.11 for macos26.6 on arm64 (Homebrew)'",
        );

        assert_eq!(detect_flavour(&program), CliFlavour::MySql);
    }

    #[test]
    fn a_failing_or_silent_probe_falls_back_to_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let failing = script(dir.path(), "mysql", "echo 'mysql  Ver 8.4.11'; exit 2");
        let silent = script(dir.path(), "mariadb", "exit 0");

        assert_eq!(detect_flavour(&failing), CliFlavour::Unidentified);
        assert_eq!(detect_flavour(&silent), CliFlavour::MariaDb);
    }

    #[test]
    fn sqlcmd_is_asked_the_way_both_builds_answer() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(
            dir.path(),
            "sqlcmd",
            "[ \"$1\" = '-?' ] || exit 1; echo 'Microsoft (R) SQL Server Command Line Tool'; echo 'Version 18.7.0001.1 Linux'",
        );

        assert_eq!(detect_flavour(&program), CliFlavour::OdbcSqlcmd);
    }

    #[test]
    fn a_probe_that_does_not_answer_is_stopped_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(dir.path(), "mysql", "exec sleep 30");
        let started = Instant::now();

        assert_eq!(version_output(&program, "--version", Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
