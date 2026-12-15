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

// The binary's name says nothing: Homebrew's mariadb formula installs MariaDB's client as `mysql`. The family's token in
// `--version` comes from the build, so it survives a rename.
pub fn detect_flavour(program: &Program) -> CliFlavour {
    let name = program.path().file_stem().and_then(OsStr::to_str).unwrap_or_default();
    classify_flavour(name, version_output(program, VERSION_TIMEOUT).as_deref())
}

// MariaDB prints `mariadb from 12.3.3-MariaDB, client 15.2 for ...`, MySQL `mysql  Ver 8.4.11 for macos26.6 on arm64`.
// The sqlcmd built on Go prints `Version: v1.11.0`; the ODBC one refuses `--version` and exits 1.
pub fn classify_flavour(name: &str, version_output: Option<&str>) -> CliFlavour {
    let output = version_output.map(str::trim).filter(|output| !output.is_empty());
    if name.eq_ignore_ascii_case("sqlcmd") {
        return match output {
            Some(output) if output.lines().any(|line| line.trim_start().starts_with("Version: v")) => {
                CliFlavour::GoSqlcmd
            }
            _ => CliFlavour::Unidentified,
        };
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

fn version_output(program: &Program, timeout: Duration) -> Option<String> {
    let spawned = tablepro_process::command(program, Inherit::Minimal(&[]))
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(%error, program = %program.path().display(), "could not run --version");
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
                tracing::debug!(program = %program.path().display(), "--version did not answer in time");
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Err(error) => {
                tracing::debug!(%error, program = %program.path().display(), "could not wait for --version");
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
    fn a_probe_that_does_not_answer_is_stopped_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(dir.path(), "mysql", "exec sleep 30");
        let started = Instant::now();

        assert_eq!(version_output(&program, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
