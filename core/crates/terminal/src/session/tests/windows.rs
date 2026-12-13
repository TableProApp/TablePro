use std::ffi::OsString;
use std::path::PathBuf;

use tablepro_process::Program;

use super::*;

fn cmd(args: &[&str]) -> SessionConfig {
    let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from(r"C:\Windows\System32\cmd.exe"));
    let command = SessionCommand::Program {
        program: Program::absolute(PathBuf::from(comspec)).unwrap(),
        args: args.iter().map(OsString::from).collect(),
        credentials: None,
    };
    SessionConfig::new(command, SIZE)
}

#[test]
fn an_echo_reaches_the_view_and_exited_follows() {
    let mut probe = Probe::start(cmd(&["/c", "echo", "tp-ok"]));

    assert!(probe.shows("tp-ok"), "{}", probe.screen());
    assert_eq!(
        probe.exited(),
        Some(SessionEvent::Exited {
            code: Some(0),
            signal: None
        })
    );
    probe.assert_nothing_after_exit();
}

#[test]
fn typed_text_reaches_the_shell_with_the_terminal_variables() {
    let mut config = cmd(&[]);
    config.env.push(("TP_MARK".into(), "42".into()));
    let mut probe = Probe::start(config);

    assert!(probe.session.write_text("echo tp-%TP_MARK%-%TERM_PROGRAM%-ok\r"));
    assert!(probe.shows("tp-42-TablePro-ok"), "{}", probe.screen());
    assert!(probe.session.write_text("exit 3\r"));

    assert_eq!(
        probe.exited(),
        Some(SessionEvent::Exited {
            code: Some(3),
            signal: None
        })
    );
}

#[test]
fn close_returns_at_once_and_exited_follows() {
    let mut probe = Probe::start(cmd(&[]));

    let started = Instant::now();
    probe.session.close();
    let returned = started.elapsed();

    assert!(returned < Duration::from_millis(50), "{returned:?}");
    assert!(!probe.session.write_text("late\r"));
    assert!(matches!(probe.exited(), Some(SessionEvent::Exited { .. })));
}
