use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::host::{exit_code, parse_lookup, parse_passwd};
use super::link::{give_up, hand_over, mapped};
use super::spawn::{argv, merged};
use super::{FlatpakError, plain_name};
use crate::launch::Program;
use crate::pty::{self, PtyCommand, PtySize};

fn command(program: &str) -> PtyCommand {
    PtyCommand::new(Program::host(program))
}

#[test]
fn a_pid_is_handed_over_or_killed_never_both() {
    let abandoned = std::sync::Mutex::new(false);
    let (reply, answer) = std::sync::mpsc::channel();
    assert!(hand_over(&abandoned, &reply, 7));
    assert_eq!(
        give_up(&abandoned, &answer).ok(),
        Some(7),
        "a reply in before the flag is the caller's"
    );
    assert!(!*abandoned.lock().unwrap());

    assert!(give_up(&abandoned, &answer).is_err());
    assert!(*abandoned.lock().unwrap());
    assert!(!hand_over(&abandoned, &reply, 8), "a pid after the flag is killed");
}

#[test]
fn a_login_arg0_becomes_the_login_option() {
    let mut login = command("/bin/bash");
    login.arg0 = Some(OsString::from("-bash"));
    let mut plain = command("/usr/bin/psql");
    plain.args = vec![OsString::from("--dbname=app")];

    assert_eq!(argv(&login), [PathBuf::from("/bin/bash"), PathBuf::from("-l")]);
    assert_eq!(
        argv(&plain),
        [PathBuf::from("/usr/bin/psql"), PathBuf::from("--dbname=app")]
    );
}

#[test]
fn the_host_environment_takes_the_terminals_variables_and_never_the_sandboxs() {
    let base = vec![
        (OsString::from("PATH"), OsString::from("/home/me/.local/bin:/usr/bin")),
        (OsString::from("LANG"), OsString::from("vi_VN.UTF-8")),
        (OsString::from("PGPASSWORD"), OsString::from("old")),
    ];
    let mut shell = command("/bin/bash");
    shell.env = vec![
        (OsString::from("TERM"), OsString::from("xterm-256color")),
        (OsString::from("LANG"), OsString::from("en_US.UTF-8")),
    ];
    shell.env_remove = vec![OsString::from("PGPASSWORD")];

    let variables = merged(Some(&base), &shell, "/home/me/.local/bin:/usr/bin");
    let value = |name: &str| {
        variables
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, value)| value.as_str())
    };

    assert_eq!(value("TERM"), Some("xterm-256color"));
    assert_eq!(value("LANG"), Some("en_US.UTF-8"));
    assert_eq!(value("PATH"), Some("/home/me/.local/bin:/usr/bin"));
    assert_eq!(value("PGPASSWORD"), None);
    assert_eq!(value("FLATPAK_ID"), None);
    assert_eq!(variables.iter().filter(|(name, _)| name == "LANG").count(), 1);
}

#[test]
fn a_minimal_policy_keeps_only_the_basics_and_a_removal_wins_over_path() {
    let base = vec![
        (OsString::from("HOME"), OsString::from("/home/me")),
        (OsString::from("AWS_SECRET_ACCESS_KEY"), OsString::from("leaked")),
    ];
    let mut minimal = command("/usr/bin/psql");
    minimal.inherit = crate::launch::Inherit::Minimal(&[]);
    minimal.env_remove = vec![OsString::from("PATH")];

    let variables = merged(Some(&base), &minimal, "/usr/bin");
    let names: Vec<&str> = variables.iter().map(|(name, _)| name.as_str()).collect();

    assert_eq!(names, ["HOME"]);
}

#[test]
fn with_no_reading_the_host_gets_a_path_of_its_own() {
    let variables = merged(None, &command("/bin/sh"), "/usr/bin:/bin");

    assert_eq!(variables, [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
}

#[test]
fn a_wait_status_gives_the_code_or_the_signal() {
    assert_eq!(exit_code(0), (Some(0), None));
    assert_eq!(exit_code(7 << 8), (Some(7), None));
    assert_eq!(exit_code(9), (None, Some(9)));
    assert_eq!(exit_code(u32::MAX), (None, None));
}

#[test]
fn the_passwd_line_gives_home_and_shell() {
    let passwd = parse_passwd(b"me:x:1000:1000:Me:/home/me:/usr/bin/fish\n");

    assert_eq!(passwd.home.as_deref(), Some(Path::new("/home/me")));
    assert_eq!(passwd.shell.as_deref(), Some(Path::new("/usr/bin/fish")));
    assert!(parse_passwd(b"broken").shell.is_none());
}

#[test]
fn the_lookup_keeps_only_the_names_asked_for_at_absolute_paths() {
    let found = parse_lookup(
        b"psql\t/usr/bin/psql\nmysql\trelative/mysql\nother\t/bin/other\n",
        &["psql", "mysql"],
    );

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "psql");
    assert!(found[0].1.is_host());
    assert_eq!(found[0].1.path(), Path::new("/usr/bin/psql"));
}

#[test]
fn only_plain_program_names_reach_the_host() {
    assert!(plain_name("psql"));
    assert!(plain_name("redis-cli"));
    assert!(plain_name("sqlite3"));
    assert!(!plain_name("-e"));
    assert!(!plain_name("a b"));
    assert!(!plain_name("$(id)"));
    assert!(!plain_name("../psql"));
    assert!(!plain_name(""));
}

#[test]
fn an_unknown_service_is_no_host_access() {
    let unknown = ashpd::Error::Zbus(zbus::Error::FDO(Box::new(zbus::fdo::Error::ServiceUnknown(
        "org.freedesktop.Flatpak".to_owned(),
    ))));
    let other = ashpd::Error::Zbus(zbus::Error::FDO(Box::new(zbus::fdo::Error::Failed("no".to_owned()))));

    assert_eq!(mapped(&unknown), FlatpakError::HostUnavailable);
    assert_eq!(mapped(&other).code(), "flatpak.bus_failed");
}

#[test]
fn a_host_program_never_starts_in_the_sandbox() {
    let host = Program::host("/bin/sh");
    let spawned = crate::launch::command(&host, crate::launch::Inherit::All)
        .arg("-c")
        .arg("true")
        .status();

    assert!(spawned.is_err(), "the sandbox ran the host's /bin/sh");
}

// The session helper runs on the private bus every test gets (linux/docs/testing.md), where D-Bus starts it on the
// first call. Without flatpak installed there is none, and these cases have nothing to run against.
fn session_helper() -> bool {
    let installed = [
        "/usr/libexec/flatpak-session-helper",
        "/usr/lib/flatpak/flatpak-session-helper",
    ]
    .iter()
    .any(|path| Path::new(path).exists());
    installed && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
}

// A read blocks until output or the end, so it runs on a thread of its own and the deadline is the wait for it.
fn read_until(reader: pty::PtyReader, wanted: &str, timeout: Duration) -> String {
    let (sender, chunks) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut chunk = [0u8; 4096];
        while let Ok(read @ 1..) = reader.read(&mut chunk) {
            if sender.send(chunk[..read].to_vec()).is_err() {
                return;
            }
        }
    });
    let ends_at = Instant::now() + timeout;
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains(wanted) {
        match chunks.recv_timeout(ends_at.saturating_duration_since(Instant::now())) {
            Ok(chunk) => seen.extend_from_slice(&chunk),
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

const SIZE: PtySize = PtySize {
    cols: 80,
    rows: 24,
    pixel_width: 0,
    pixel_height: 0,
};

#[test]
fn a_host_program_gets_the_terminal_on_three_fds_and_the_terminals_variables() {
    if !session_helper() {
        return;
    }
    let mut command = command("/bin/sh");
    command.args = vec![
        OsString::from("-c"),
        OsString::from(
            "[ -t 0 ] && [ -t 1 ] && [ -t 2 ] && printf 'tty-ok %s %s [%s]\\n' \"$TERM\" \"$(stty size)\" \"$FLATPAK_ID\"; exit 3",
        ),
    ];
    command.env = vec![(OsString::from("TERM"), OsString::from("xterm-256color"))];

    let child = pty::spawn(command, SIZE).expect("a host program on the terminal");
    let seen = read_until(child.reader, "]", Duration::from_secs(20));

    assert!(seen.contains("tty-ok xterm-256color 24 80 []"), "{seen:?}");
    let exit = child.control.wait_exit(Duration::from_secs(20));
    assert_eq!(exit.and_then(|exit| exit.code), Some(3));
}

#[test]
fn closing_hangs_up_then_kills_a_program_that_ignores_the_hangup() {
    if !session_helper() {
        return;
    }
    let mut command = command("/bin/sh");
    command.args = vec![
        OsString::from("-c"),
        OsString::from("trap '' HUP; echo ready; while :; do sleep 1; done"),
    ];
    let child = pty::spawn(command, SIZE).expect("a host program on the terminal");
    let _writer = child.writer;
    assert!(read_until(child.reader, "ready", Duration::from_secs(20)).contains("ready"));

    let closed = Instant::now();
    child.control.close();
    let exit = child.control.wait_exit(Duration::from_secs(20));

    assert_eq!(exit.and_then(|exit| exit.signal), Some(libc::SIGKILL), "{exit:?}");
    assert!(
        closed.elapsed() >= crate::pty::CLOSE_GRACE,
        "killed before the grace ran out"
    );
}
