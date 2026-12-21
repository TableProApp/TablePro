use std::ffi::OsString;
use std::sync::atomic::AtomicBool;

use tablepro_process::Program;
use zeroize::Zeroizing;

use super::*;
use crate::cli::{
    CliEngine, CliEnvValue, CliEnvVar, CliOpen, CliPlan, CliRoute, CliTarget, CliTls, CredentialFile, prepare,
};
use crate::credentials::CredentialRoot;
use crate::vt::{ClipboardTargets, Key, KeyEvent, TextRange};

const KILL: i32 = 9;

fn sh(script: &str) -> SessionConfig {
    SessionConfig::new(program("/bin/sh", &["-c", script], None), SIZE)
}

fn program(path: &str, args: &[&str], credentials: Option<crate::credentials::SessionDir>) -> SessionCommand {
    SessionCommand::Program {
        program: Program::absolute(path).unwrap(),
        args: args.iter().map(OsString::from).collect(),
        credentials,
    }
}

fn enter() -> KeyEvent {
    KeyEvent::new(Key::Enter)
}

fn exited(code: Option<i32>, signal: Option<i32>) -> Option<SessionEvent> {
    Some(SessionEvent::Exited { code, signal })
}

#[test]
fn output_reaches_the_view() {
    let mut probe = Probe::start(sh("printf 'tp-%s-ok\\n' $((40+2))"));

    assert!(probe.shows("tp-42-ok"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
}

#[test]
fn typed_text_and_enter_reach_a_read() {
    let mut probe = Probe::start(sh("read line; printf 'got:%s:end\\n' \"$line\""));

    assert!(probe.session.write_text("héllo wörld"));
    assert!(probe.session.key(&enter()));

    assert!(probe.shows("got:héllo wörld:end"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
}

#[test]
fn the_program_sees_a_resize_and_an_unchanged_size_does_nothing() {
    let mut probe = Probe::start(sh("stty size; read x; stty size"));
    assert!(probe.shows("24 80"), "{}", probe.screen());
    let bigger = TermSize {
        cols: 100,
        rows: 40,
        ..SIZE
    };

    probe.session.resize(bigger).unwrap();
    probe.session.resize(bigger).unwrap();
    assert!(probe.session.key(&enter()));

    assert!(probe.shows("40 100"), "{}", probe.screen());
    assert_eq!(probe.session.size(), bigger);
    let frame = probe.view.fetch().unwrap();
    assert_eq!((frame.cols, frame.rows), (100, 40));
}

#[test]
fn title_bell_and_working_directory_become_events_with_exited_last() {
    let mut probe = Probe::start(sh(r"printf '\033]0;tp-title\007\007\033]7;file:///tmp/tp\033\\'"));

    assert_eq!(probe.exited(), exited(Some(0), None));

    let told: Vec<SessionEvent> = probe
        .events
        .iter()
        .filter(|event| **event != SessionEvent::Redraw)
        .cloned()
        .collect();
    assert_eq!(
        told,
        [
            SessionEvent::TitleChanged {
                title: "tp-title".into()
            },
            SessionEvent::Bell,
            SessionEvent::WorkingDirectory {
                uri: "file:///tmp/tp".into()
            },
            SessionEvent::Exited {
                code: Some(0),
                signal: None
            },
        ]
    );
    assert_eq!(probe.session.title(), "tp-title");
    probe.assert_nothing_after_exit();
}

#[test]
fn a_clipboard_write_reaches_the_owner_only_while_the_view_has_focus() {
    let script = r"printf '\033]52;c;bm8=\007tp-unfocused'; read x; printf '\033]52;c;eWVz\007\033]9;done\007'";
    let mut probe = Probe::start(sh(script));
    probe.session.accept_clipboard_writes(ClipboardTargets::Standard);
    assert!(probe.shows("tp-unfocused"), "{}", probe.screen());

    probe.session.focus(true);
    assert!(probe.session.key(&enter()));
    assert_eq!(probe.exited(), exited(Some(0), None));

    let told: Vec<SessionEvent> = probe
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                SessionEvent::ClipboardWrite { .. } | SessionEvent::Notification { .. }
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        told,
        [
            SessionEvent::ClipboardWrite {
                text: "yes".into(),
                primary: false
            },
            SessionEvent::Notification {
                title: String::new(),
                body: "done".into()
            },
        ]
    );
}

#[test]
fn a_shell_s_reported_folder_on_this_machine_is_where_a_new_tab_starts() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().canonicalize().unwrap();
    let script = format!(
        r"printf '\033]7;file://localhost%s\033\\' '{}'; read x; printf '\033]7;file://elsewhere.invalid/tmp\007'; read x",
        path.display()
    );
    let mut probe = Probe::start(sh(&script));

    let reported = SessionEvent::WorkingDirectory {
        uri: format!("file://localhost{}", path.display()),
    };
    assert!(probe.receives(&reported));
    assert_eq!(probe.session.local_working_directory(), Some(path));

    assert!(probe.session.key(&enter()));
    let elsewhere = SessionEvent::WorkingDirectory {
        uri: "file://elsewhere.invalid/tmp".into(),
    };
    assert!(probe.receives(&elsewhere));
    assert_eq!(probe.session.local_working_directory(), None);
    probe.session.close();
}

#[test]
fn a_device_attributes_query_is_answered_through_the_writer() {
    let script = "stty -icanon -echo min 0 time 50; printf '\\033[c'; \
                  reply=$(dd bs=1 count=9 2>/dev/null | tr '\\033' E); printf 'reply:%s:end\\n' \"$reply\"";
    let mut probe = Probe::start(sh(script));

    assert!(probe.shows("reply:E[?62;22c:end"), "{}", probe.screen());
}

#[test]
fn the_exit_code_and_the_killing_signal_arrive_once_and_last() {
    let mut code = Probe::start(sh("exit 7"));
    let mut killed = Probe::start(sh("kill -9 $$"));

    assert_eq!(code.exited(), exited(Some(7), None));
    assert_eq!(killed.exited(), exited(None, Some(KILL)));
    code.assert_nothing_after_exit();
    killed.assert_nothing_after_exit();
}

#[test]
fn a_close_and_the_last_drop_return_at_once_even_when_the_hangup_is_ignored() {
    let open = || {
        let mut probe = Probe::start(sh("trap '' HUP; echo tp-ready; while :; do sleep 1; done"));
        assert!(probe.shows("tp-ready"), "{}", probe.screen());
        probe.session
    };

    assert!(closes_at_once(open, |session| session.close()));
    assert!(closes_at_once(open, drop));
}

#[test]
fn exited_follows_a_close_even_when_the_hangup_is_ignored() {
    let mut probe = Probe::start(sh("trap '' HUP; echo tp-ready; while :; do sleep 1; done"));
    assert!(probe.shows("tp-ready"), "{}", probe.screen());

    let started = Instant::now();
    probe.session.close();
    probe.session.close();

    assert!(probe.session.is_closed());
    assert!(!probe.session.write_text("late"));
    assert!(!probe.session.key(&enter()));
    assert!(!probe.session.focus(true));
    assert_eq!(
        probe.session.paste("late", true).err().map(|error| error.code()),
        Some("terminal.closed")
    );
    assert_eq!(probe.exited(), exited(None, Some(KILL)));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    probe.assert_nothing_after_exit();
    assert!(probe.screen().contains("tp-ready"));
}

#[test]
fn dropping_the_last_handle_closes_the_session() {
    let probe = Probe::start(sh("echo tp-up; while :; do sleep 1; done"));
    let pid = probe.session.pid().unwrap();
    let view = probe.view;
    let clone = probe.session.clone();

    drop(probe.session);
    assert!(!clone.is_closed());
    drop(clone);

    let deadline = Instant::now() + WAIT;
    let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
    while rustix::process::test_kill_process(pid).is_ok() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(rustix::process::test_kill_process(pid).is_err());
    drop(view);
}

// A relay holds the program, never the session: the session still closes with its last handle, and the program's close
// is the session's own.
#[test]
fn the_program_closes_its_session_and_keeps_none_open() {
    let mut probe = Probe::start(sh("echo tp-up; while :; do sleep 1; done"));
    assert!(probe.shows("tp-up"), "{}", probe.screen());
    let program = probe.session.program().unwrap();

    program.close();

    assert!(probe.session.is_closed());
    assert!(probe.exited().is_some());
    assert!(program.control().exit().is_some());

    let kept = Probe::start(sh("echo tp-up; while :; do sleep 1; done"));
    let program = kept.session.program().unwrap();
    drop(kept);
    assert!(
        program.control().wait_exit(WAIT).is_some(),
        "a program outlived its dropped session"
    );
    program.close();
}

#[test]
fn the_credential_folder_goes_when_the_program_exits() {
    let temp = tempfile::tempdir().unwrap();
    let root = CredentialRoot::acquire(&temp.path().join("credentials")).unwrap();
    let dir = root.session_dir().unwrap();
    let file = dir.write("probe", b"x").unwrap();
    let folder = dir.path().to_owned();
    let script = "test -f \"$1\" && echo tp-present";
    let command = program("/bin/sh", &["-c", script, "sh", file.to_str().unwrap()], Some(dir));
    let mut probe = Probe::start(SessionConfig::new(command, SIZE));

    assert!(probe.shows("tp-present"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
    assert!(!folder.exists());
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

// A job the program left, which ignores the hangup, keeps the terminal open for 5 s after the program exits.
#[test]
fn what_a_program_holds_goes_when_it_exits_while_a_job_keeps_the_terminal_open() {
    let dropped = Arc::new(AtomicBool::new(false));
    let mut config = sh("(trap '' HUP; exec sleep 5) & echo tp-left");
    config.hold_until_exit(DropFlag(Arc::clone(&dropped)));
    let mut probe = Probe::start(config);
    let deadline = Instant::now() + Duration::from_secs(3);

    while !dropped.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }

    assert!(dropped.load(Ordering::SeqCst), "{}", probe.screen());
    assert!(probe.session.exit_status().is_some());
}

// The owner's last word comes after the terminal and the environment are ready: a refusal there starts nothing, and the
// credential folder goes with the config.
#[test]
fn a_launch_the_owner_refuses_at_the_last_moment_starts_no_program_and_leaves_no_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let marker = temp.path().join("started");
    let root = CredentialRoot::acquire(&temp.path().join("credentials")).unwrap();
    let dir = root.session_dir().unwrap();
    let folder = dir.path().to_owned();
    let script = format!(": > '{}'", marker.display());
    let mut config = SessionConfig::new(program("/bin/sh", &["-c", &script], Some(dir)), SIZE);
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    config.guard_launch(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Err(LaunchRefused)
    });
    let notify: Notify = Arc::new(|| {});

    let refused = Session::spawn(config, notify).err();
    std::thread::sleep(Duration::from_millis(300));

    assert_eq!(refused, Some(SessionError::LaunchRefused));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(!marker.exists());
    assert!(!folder.exists());
}

#[test]
fn a_launch_the_owner_lets_through_starts_the_program() {
    let mut config = sh("echo tp-started");
    config.guard_launch(|| Ok(()));
    let mut probe = Probe::start(config);

    assert!(probe.shows("tp-started"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
}

#[test]
fn a_cli_plan_writes_its_files_and_sets_its_environment() {
    let temp = tempfile::tempdir().unwrap();
    let root = CredentialRoot::acquire(&temp.path().join("credentials")).unwrap();
    let dir = root.session_dir().unwrap();
    let folder = dir.path().to_owned();
    let plan = CliPlan {
        program: Program::absolute("/bin/sh").unwrap(),
        args: vec![
            "-c".into(),
            "cat \"$TP_CRED\"; printf ':%s:\\n' \"${HOME-gone}\"".into(),
        ],
        env_remove: vec!["HOME"],
        env: vec![CliEnvVar {
            name: "TP_CRED",
            value: CliEnvValue::Plain(folder.join("pgpass").into_os_string()),
        }],
        files: vec![CredentialFile {
            name: "pgpass",
            contents: Zeroizing::new(b"tp-secret-line".to_vec()),
        }],
    };
    let mut config = SessionConfig::new(SessionCommand::LoginShell, SIZE);

    config.apply_cli(&plan, dir).unwrap();
    let mut probe = Probe::start(config);

    assert!(probe.shows("tp-secret-line:gone:"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
    assert!(!folder.exists());
}

#[test]
fn a_burst_wakes_the_owner_once_until_it_drains() {
    let script = "i=0; while [ $i -lt 200 ]; do printf 'line %s\\007\\n' $i; i=$((i+1)); done; \
                  read x; printf 'tp-again\\007\\n'; read y";
    let mut probe = Probe::start(sh(script));
    let bells = |events: &[SessionEvent]| events.iter().filter(|event| **event == SessionEvent::Bell).count();
    // Watched without draining, since a drain is what lets the next wake through.
    let deadline = Instant::now() + WAIT;
    while bells(&probe.session.inner().events.queued()) < 200 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(probe.wakes(), 1);
    let burst = probe.session.drain_events();
    assert_eq!(bells(&burst), 200);
    assert_eq!(burst.iter().filter(|event| **event == SessionEvent::Redraw).count(), 1);
    assert!(probe.screen().contains("line 199"), "{}", probe.screen());

    assert!(probe.session.write_text("\n"));
    assert!(probe.shows("tp-again"), "{}", probe.screen());
    // The screen can show the text a moment before the reader queues the bell that came with it.
    assert!(probe.receives(&SessionEvent::Bell), "{:?}", probe.events);
    assert!(probe.wakes() >= 2);
}

#[test]
fn a_terminal_has_one_view_until_it_drops() {
    let session = Session::spawn(sh("exit 0"), noop()).unwrap();
    let view = session.open_view().unwrap();

    assert_eq!(
        session.open_view().err().map(|error| error.code()),
        Some("terminal.view_in_use")
    );
    drop(view);
    assert!(session.open_view().is_ok());
}

#[test]
fn a_paste_is_refused_when_unsafe_or_too_large_and_sent_once_confirmed() {
    let mut probe = Probe::start(sh("read line; printf 'pasted:%s:end\\n' \"$line\""));
    let huge = "x".repeat(PASTE_LIMIT + 1);

    let code = |result: Result<(), SessionError>| result.err().map(|error| error.code());
    assert_eq!(
        code(probe.session.paste("echo hi\n", false)),
        Some("terminal.paste_unsafe")
    );
    assert_eq!(code(probe.session.paste(&huge, true)), Some("terminal.paste_too_large"));
    probe.session.paste("tp-paste\n", true).unwrap();

    assert!(probe.shows("pasted:tp-paste:end"), "{}", probe.screen());
}

#[test]
fn a_long_paste_reaches_the_program_whole() {
    let mut probe = Probe::start(sh(
        "stty -icanon -echo; echo tp-raw; head -c 200000 | wc -c | tr -d ' '",
    ));
    let body = "y".repeat(200_000);
    // A cooked terminal holds one line of at most 1024 bytes on macOS, so the paste waits for raw input.
    assert!(probe.shows("tp-raw"), "{}", probe.screen());

    probe.session.paste(&body, false).unwrap();

    assert!(probe.shows("200000"), "{}", probe.screen());
    assert_eq!(probe.exited(), exited(Some(0), None));
}

#[test]
fn the_terminal_variables_and_working_folder_reach_the_program() {
    let temp = tempfile::tempdir().unwrap();
    let script = "printf 'term=%s|%s|%s|%s|%s|\\n' \"$TERM\" \"$COLORTERM\" \"$TERM_PROGRAM\" \
                  \"$TERM_PROGRAM_VERSION\" \"$TP_SET\"; printf 'cwd=%s|\\n' \"$(pwd -P)\"";
    let mut config = sh(script);
    config.cwd = Some(temp.path().to_owned());
    config.app_version = "9.8.7".into();
    config.env = vec![("TP_SET".into(), "yes".into())];
    let mut probe = Probe::start(config);

    assert!(
        probe.shows("term=xterm-256color|truecolor|TablePro|9.8.7|yes|"),
        "{}",
        probe.screen()
    );
    let real = temp.path().canonicalize().unwrap();
    assert!(probe.shows(&format!("cwd={}|", real.display())), "{}", probe.screen());
}

// A package build's HOME can be wider than the terminal, so the shell compares and prints a short answer.
#[test]
fn the_working_folder_defaults_to_home() {
    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    let mut config = sh("if [ \"$(pwd -P)\" = \"$TP_HOME\" ]; then echo tp-home-yes; else echo tp-home-no; fi");
    config.env = vec![("TP_HOME".into(), home.into_os_string())];
    let mut probe = Probe::start(config);

    assert!(probe.shows("tp-home-yes"), "{}", probe.screen());
}

#[test]
fn the_login_shell_starts_with_the_terminal_variables() {
    let mut probe = Probe::start(SessionConfig::new(SessionCommand::LoginShell, SIZE));

    assert!(probe.session.write_text("printf 'tp-%s-ok\\n' \"$TERM\""));
    assert!(probe.session.key(&enter()));
    assert!(probe.shows("tp-xterm-256color-ok"), "{}", probe.screen());
    assert!(probe.session.write_text("exit 4"));
    assert!(probe.session.key(&enter()));

    assert_eq!(probe.exited_within(WAIT * 2), exited(Some(4), None));
    assert_eq!(probe.session.exit_status().and_then(|exit| exit.code), Some(4));
}

#[test]
fn the_view_announces_new_output_once() {
    let mut probe = Probe::start(sh("printf 'tp-one\\ntp-two\\n'; read x"));

    assert!(probe.shows("tp-two"), "{}", probe.screen());
    let spoken = probe.view.announcement().unwrap_or_default();
    assert!(spoken.ends_with("tp-one\ntp-two"), "{spoken:?}");
    probe.screen();
    assert_eq!(probe.view.announcement(), None);
}

#[test]
fn a_synchronized_update_that_never_ends_shows_once_the_limit_passes() {
    let started = Instant::now();
    let mut probe = Probe::start(sh("printf '\\033[?2026htp-held\\n'; read x"));

    // Without the timer's Redraw nothing would wake the owner until the probe's own deadline.
    assert!(probe.shows("tp-held"), "{}", probe.screen());
    let shown = started.elapsed();

    assert!(shown >= crate::vt::HOLD_LIMIT, "{shown:?}");
    assert!(shown < WAIT / 2, "{shown:?}");
}

#[test]
fn a_hold_left_by_a_program_that_exited_is_released_before_exited() {
    let mut probe = Probe::start(sh("printf '\\033[?2026htp-gone\\n'"));

    assert_eq!(probe.exited(), exited(Some(0), None));
    assert!(probe.screen().contains("tp-gone"), "{}", probe.screen());
}

#[test]
fn an_old_hold_ending_late_does_not_cancel_a_new_one() {
    let probe = Probe::start(sh("read x"));
    let inner = probe.session.inner();

    // A fetch ends an expired hold and stops before acting on what it took.
    let stale = {
        let mut screen = inner.screen();
        screen.terminal.write(b"\x1b[?2026h");
        inner.take_effects(&mut screen);
        assert!(screen.terminal.release_render_hold());
        inner.take_effects(&mut screen)
    };
    // Meanwhile the program starts another.
    let fresh = {
        let mut screen = inner.screen();
        screen.terminal.write(b"\x1b[?2026h");
        inner.take_effects(&mut screen)
    };
    // The reader acts on the new hold first, then the paused fetch acts on the old one's end.
    inner.apply(fresh, true);
    inner.apply(stale, false);

    assert!(inner.holds.pending(), "the new hold lost its timer");
}

#[test]
fn a_prompt_the_user_answers_is_not_read_but_the_reply_is() {
    let mut probe = Probe::start(sh("printf 'tp-ask: '; read x; printf 'tp-answer\\n'; read y"));
    assert!(probe.shows("tp-ask:"), "{}", probe.screen());
    assert_eq!(probe.view.announcement(), None);

    assert!(probe.session.write_text("secret"));
    assert!(probe.session.key(&enter()));

    assert!(probe.shows("tp-answer"), "{}", probe.screen());
    assert_eq!(probe.view.announcement().as_deref(), Some("tp-answer"));
}

#[test]
fn a_result_seen_before_its_line_end_is_read_once_the_line_ends() {
    let temp = tempfile::tempdir().unwrap();
    let go = temp.path().join("go");
    let script = "printf 'tp-result'; while [ ! -e \"$1\" ]; do sleep 0.02; done; printf '\\ntp-next\\n'; read x";
    let command = program("/bin/sh", &["-c", script, "sh", go.to_str().unwrap()], None);
    let mut probe = Probe::start(SessionConfig::new(command, SIZE));
    assert!(probe.shows("tp-result"), "{}", probe.screen());
    assert_eq!(probe.view.announcement(), None);

    std::fs::write(&go, b"").unwrap();

    assert!(probe.shows("tp-next"), "{}", probe.screen());
    assert_eq!(probe.view.announcement().as_deref(), Some("tp-result\ntp-next"));
}

#[test]
fn a_paste_that_does_not_fit_the_backlog_is_refused_whole_and_keys_still_go() {
    let mut probe = Probe::start(sh("stty -icanon -echo; echo tp-deaf; sleep 30"));
    assert!(probe.shows("tp-deaf"), "{}", probe.screen());
    let body = "z".repeat(PASTE_LIMIT);
    let queued = || probe.session.inner().queued.load(std::sync::atomic::Ordering::Acquire);

    probe.session.paste(&body, false).unwrap();
    probe.session.paste(&body, false).unwrap();
    let before = queued();
    let refused = probe.session.paste(&body, false).unwrap_err();

    assert_eq!(refused.code(), "terminal.input_full");
    assert!(queued() <= before, "{} > {before}", queued());
    assert!(before <= inner::PASTE_BUDGET);
    assert!(probe.session.key(&enter()));
    assert!(probe.session.write_text("typed"));
    assert!(queued() <= inner::TYPING_BUDGET);
}

#[test]
fn a_clear_empties_the_scrollback_keeps_the_prompt_row_and_sends_the_program_nothing() {
    let script = "i=0; while [ $i -lt 60 ]; do echo tp-old-$i; i=$((i+1)); done; \
                  printf 'tp-prompt> '; read line; printf 'got:%s:end\\n' \"$line\"";
    let mut probe = Probe::start(sh(script));
    assert!(probe.shows("tp-prompt>"), "{}", probe.screen());
    probe.events.clear();

    probe.session.clear();

    assert!(probe.receives(&SessionEvent::Redraw));
    assert_eq!(probe.screen(), "tp-prompt>");
    assert_eq!(probe.session.text(TextRange::Scrollback), "tp-prompt>");
    assert!(probe.session.write_text("typed"));
    assert!(probe.session.key(&enter()));
    assert!(probe.shows("got:typed:end"), "{}", probe.screen());
    assert_eq!(probe.screen(), "tp-prompt> typed\ngot:typed:end");
}

#[test]
fn a_clear_asked_inside_a_sequence_runs_once_the_sequence_ends() {
    let mut probe = Probe::start(sh(
        "stty -echo; echo tp-old; printf 'tp-ready\\033['; read go; printf '31mtp-red\\n'; read line",
    ));
    assert!(probe.shows("tp-ready"), "{}", probe.screen());

    probe.session.clear();
    assert!(probe.session.key(&enter()));

    assert!(probe.shows("tp-red"), "{}", probe.screen());
    assert_eq!(probe.screen(), "tp-readytp-red");
}

#[test]
fn a_clear_waiting_on_a_sequence_the_program_never_ends_runs_when_its_output_ends() {
    let mut probe = Probe::start(sh("stty -echo; echo tp-old; printf 'tp-last\\033['; read go"));
    assert!(probe.shows("tp-last"), "{}", probe.screen());

    probe.session.clear();
    assert!(probe.session.key(&enter()));

    assert_eq!(probe.exited(), exited(Some(0), None));
    assert_eq!(probe.screen(), "tp-last");
}

// No Redraw may follow Exited, so a clear then would leave the view on a screen the terminal no longer has.
#[test]
fn a_clear_once_the_session_finished_changes_nothing() {
    let mut probe = Probe::start(sh(
        "i=0; while [ $i -lt 40 ]; do echo tp-old-$i; i=$((i+1)); done; printf 'tp-end'; sleep 0.2",
    ));
    assert_eq!(probe.exited(), exited(Some(0), None));
    let (screen, scrollback) = (
        probe.session.text(TextRange::Viewport),
        probe.session.text(TextRange::Scrollback),
    );

    probe.session.clear();

    assert_eq!(probe.session.text(TextRange::Viewport), screen);
    assert_eq!(probe.session.text(TextRange::Scrollback), scrollback);
    probe.assert_nothing_after_exit();
}

// sh stands in for sqlite3, and the sleep keeps it alive past its output, which a quick exit can lose on macOS.
#[test]
fn a_prepared_client_runs_and_its_credential_folder_goes_at_exit() {
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join("tp.sqlite");
    std::fs::write(&database, "printf 'tp-cli-%s\\n' ok; sleep 0.2\n").unwrap();
    // The root makes the folder itself, owner-only; a temporary folder is open to others under some umasks.
    let credentials = root.path().join("credentials");
    let target = CliTarget {
        engine: CliEngine::Sqlite,
        host: String::new(),
        port: 0,
        database: database.display().to_string(),
        user: String::new(),
        tls: CliTls::disabled(),
        redis_database: None,
        relay_port: None,
        mongo: Default::default(),
        oracle: Default::default(),
    };
    let launch = prepare(&CliOpen {
        target: &target,
        route: CliRoute::Direct,
        secret: None,
        tool: std::path::Path::new("/bin/sh"),
        roots_file: None,
        credential_root: &credentials,
    })
    .unwrap();
    let mut config = SessionConfig::new(SessionCommand::LoginShell, SIZE);
    config.apply_cli(&launch.plan, launch.credentials).unwrap();

    let mut probe = Probe::start(config);

    assert_eq!(probe.exited(), exited(Some(0), None));
    assert!(probe.session.text(TextRange::Viewport).contains("tp-cli-ok"));
    assert_eq!(std::fs::read_dir(&credentials).unwrap().count(), 0);
}

// A stand-in redis-cli that shows whether REDISCLI_AUTH reached it, and as what: the real one sends AUTH only when the
// variable is set.
fn redis_cli(root: &std::path::Path, secret: Option<&str>, env_remove: &[&str]) -> SessionConfig {
    let tool = root.join("redis-cli");
    tablepro_test_support::write_executable(
        &tool,
        b"#!/bin/sh\nprintf 'tp-auth[%s]\\n' \"${REDISCLI_AUTH-unset}\"\nsleep 0.2\n",
        0o755,
    )
    .unwrap();
    let target = CliTarget {
        engine: CliEngine::Redis,
        host: "127.0.0.1".into(),
        port: 6379,
        database: String::new(),
        user: "app".into(),
        tls: CliTls::disabled(),
        redis_database: None,
        relay_port: None,
        mongo: Default::default(),
        oracle: Default::default(),
    };
    let launch = prepare(&CliOpen {
        target: &target,
        route: CliRoute::Direct,
        secret,
        tool: &tool,
        roots_file: None,
        credential_root: &root.join("credentials"),
    })
    .unwrap();
    let mut config = SessionConfig::new(SessionCommand::LoginShell, SIZE);
    config.env_remove = env_remove.iter().map(OsString::from).collect();
    config.apply_cli(&launch.plan, launch.credentials).unwrap();
    config
}

#[test]
fn a_named_redis_user_without_a_password_reaches_redis_cli_as_an_empty_one() {
    let root = tempfile::tempdir().unwrap();

    let mut probe = Probe::start(redis_cli(root.path(), None, &[]));

    assert_eq!(probe.exited(), exited(Some(0), None));
    let shown = probe.session.text(TextRange::Viewport);
    assert!(shown.contains("tp-auth[]"), "{shown:?}");
}

// The caller's removals apply last, so one that names a variable the plan sets must leave the plan's value.
#[test]
fn a_caller_s_removal_never_takes_a_variable_the_client_s_plan_sets() {
    let root = tempfile::tempdir().unwrap();
    let config = redis_cli(root.path(), Some("tp-secret"), &["REDISCLI_AUTH", "TP_GONE"]);
    assert!(config.env_remove.iter().any(|name| name == "TP_GONE"));

    let mut probe = Probe::start(config);

    assert_eq!(probe.exited(), exited(Some(0), None));
    let shown = probe.session.text(TextRange::Viewport);
    assert!(shown.contains("tp-auth[tp-secret]"), "{shown:?}");
}

#[test]
fn the_last_frame_is_the_one_fetched_and_later_output_waits_for_the_next_fetch() {
    let mut probe = Probe::start(sh("printf 'tp-first\\n'; read line; printf 'tp-later\\n'; sleep 5"));
    assert!(probe.shows("tp-first"));
    let fetched = probe.view.last_frame().expect("a frame").generation;

    assert!(probe.session.write_text("go"));
    assert!(probe.session.key(&enter()));
    let deadline = Instant::now() + WAIT;
    while !probe.session.text(TextRange::Viewport).contains("tp-later") {
        assert!(Instant::now() < deadline, "tp-later before the deadline");
        probe.pump(deadline);
    }

    let last = probe.view.last_frame().expect("a frame");
    assert_eq!(last.generation, fetched);
    assert!(!visible_text(last).contains("tp-later"));
    assert!(probe.screen().contains("tp-later"));
}
