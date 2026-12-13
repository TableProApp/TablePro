use std::ffi::OsString;
use std::io::Write;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::launch::Program;

const SIZE: PtySize = PtySize {
    cols: 80,
    rows: 24,
    pixel_width: 0,
    pixel_height: 0,
};
const WAIT: Duration = Duration::from_secs(10);

// The reader drained on a thread of its own, as a session drains it.
struct Output {
    chunks: Receiver<Vec<u8>>,
    seen: Vec<u8>,
    ended: bool,
}

impl Output {
    fn of(mut reader: PtyReader) -> Self {
        let (send, chunks) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            while let Ok(read @ 1..) = reader.read(&mut buf) {
                if send.send(buf[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            chunks,
            seen: Vec::new(),
            ended: false,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }

    fn until(&mut self, done: impl Fn(&str) -> bool, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if done(&self.text()) {
                return true;
            }
            if !self.take(deadline) {
                return done(&self.text());
            }
        }
    }

    fn shows(&mut self, needle: &str) -> bool {
        self.until(|text| text.contains(needle), WAIT)
    }

    // The number a line prints after `label`, once its line has ended.
    #[cfg(unix)]
    fn number_after(&mut self, label: &str) -> Option<u32> {
        let parse = |text: &str| {
            let rest = text.split_once(label)?.1;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let ended = rest[digits.len()..].starts_with(['\r', '\n']);
            if ended { digits.parse().ok() } else { None }
        };
        self.until(|text| parse(text).is_some(), WAIT);
        parse(&self.text())
    }

    fn ended_within(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while !self.ended && self.take(deadline) {}
        self.ended
    }

    fn take(&mut self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.chunks.recv_timeout(left) {
            Ok(chunk) => {
                self.seen.extend_from_slice(&chunk);
                true
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.ended = true;
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
        }
    }
}

fn spawned(command: PtyCommand) -> (Output, PtyWriter, Arc<PtyControl>) {
    match spawn(command, SIZE) {
        Ok(PtyChild {
            reader,
            writer,
            control,
        }) => (Output::of(reader), writer, control),
        Err(error) => panic!("the shell did not start: {error:?}"),
    }
}

#[test]
fn every_error_has_a_pty_code() {
    let errors = [
        PtyError::Open {
            io_kind: io::ErrorKind::NotFound,
            os_code: None,
        },
        PtyError::Spawn {
            program: PathBuf::from("/bin/sh"),
            io_kind: io::ErrorKind::NotFound,
            os_code: Some(2),
        },
        PtyError::Resize {
            io_kind: io::ErrorKind::InvalidInput,
            os_code: None,
        },
        PtyError::Io {
            io_kind: io::ErrorKind::Other,
            os_code: None,
        },
    ];

    let codes: Vec<&str> = errors.iter().map(PtyError::code).collect();

    assert_eq!(
        codes,
        [
            "pty.open_failed",
            "pty.spawn_failed",
            "pty.resize_failed",
            "pty.io_failed"
        ]
    );
}

#[test]
fn the_handles_cross_threads() {
    fn sendable<T: Send>() {}
    fn shared<T: Send + Sync>() {}

    sendable::<PtyReader>();
    sendable::<PtyWriter>();
    shared::<PtyControl>();
}

#[test]
fn debug_names_the_variables_but_never_their_values() {
    let Ok((program, _)) = default_shell() else {
        panic!("a default shell");
    };
    let mut command = PtyCommand::new(program);
    command
        .env
        .push((OsString::from("REDISCLI_AUTH"), OsString::from("sentinel-7c2e")));

    let printed = format!("{command:?}");

    assert!(printed.contains("REDISCLI_AUTH"));
    assert!(!printed.contains("sentinel"));
}

#[cfg(unix)]
mod unix {
    use rustix::process::Pid;

    use super::*;
    use crate::launch::Inherit;

    fn sh(args: &[&str]) -> PtyCommand {
        let mut command = PtyCommand::new(Program::absolute("/bin/sh").expect("a shell"));
        command.args = args.iter().map(OsString::from).collect();
        command.inherit = Inherit::Minimal(&[]);
        command
    }

    fn pid(raw: u32) -> Pid {
        i32::try_from(raw).ok().and_then(Pid::from_raw).expect("a pid")
    }

    // A zombie no init reaps, as in a CI container, has ended too.
    #[cfg(target_os = "linux")]
    fn running(raw: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{raw}/stat"))
            .is_ok_and(|stat| stat.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z')))
    }

    #[cfg(not(target_os = "linux"))]
    fn running(raw: u32) -> bool {
        rustix::process::test_kill_process(pid(raw)).is_ok()
    }

    fn ends_within(raw: u32, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while running(raw) {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
        true
    }

    // On macOS a short program's output was lost about once in three hundred runs here, when the spawn's own copy of
    // the terminal closed during the program's exit; several lanes at once make that meeting likely enough to see.
    // A hosted runner has three cores, so the lanes follow the machine and the runs per lane keep the total.
    #[cfg(target_os = "macos")]
    #[test]
    fn every_byte_a_short_program_writes_is_read_before_the_end() {
        let lanes = thread::available_parallelism().map_or(4, |count| count.get().clamp(2, 12)) as u64;
        let runs = 2880 / lanes;
        let lanes: Vec<_> = (0..lanes)
            .map(|lane| {
                thread::spawn(move || {
                    (0..runs)
                        .filter(|run| {
                            let marker = format!("tp-{lane}-{run}-done");
                            let mut command = PtyCommand::new(Program::absolute("/bin/echo").expect("echo"));
                            command.args = vec![OsString::from(&marker)];
                            let PtyChild {
                                mut reader,
                                writer: _writer,
                                control: _control,
                            } = spawn(command, SIZE).expect("echo on a pty");
                            thread::sleep(Duration::from_millis(run % 4));
                            let mut seen = Vec::new();
                            let mut buf = [0u8; 512];
                            while let Ok(read @ 1..) = reader.read(&mut buf) {
                                seen.extend_from_slice(&buf[..read]);
                            }
                            !String::from_utf8_lossy(&seen).contains(&marker)
                        })
                        .count()
                })
            })
            .collect();

        let lost: usize = lanes.into_iter().map(|lane| lane.join().expect("a lane")).sum();

        assert_eq!(lost, 0, "{lost} runs lost their output");
    }

    #[test]
    fn what_is_typed_reaches_the_shell_and_its_output_comes_back() {
        let (mut output, mut writer, control) = spawned(sh(&[]));

        writer.write_all(b"echo tp-$((40+2))-ok\n").expect("typed");
        assert!(output.shows("tp-42-ok"), "{}", output.text());
        writer.write_all(b"exit 3\n").expect("typed");

        assert_eq!(
            control.wait_exit(WAIT),
            Some(PtyExit {
                code: Some(3),
                signal: None
            })
        );
        assert!(output.ended_within(WAIT));
    }

    #[test]
    fn the_shell_sees_the_spawn_size_then_the_resize_and_utf8_input() {
        let (mut output, mut writer, control) = spawned(sh(&["-c", "stty size; stty -a; read line; stty size"]));

        assert!(output.shows("24 80"), "{}", output.text());
        control
            .resize(PtySize {
                cols: 100,
                rows: 40,
                pixel_width: 800,
                pixel_height: 600,
            })
            .expect("resized");
        writer.write_all(b"\n").expect("typed");

        assert!(output.shows("40 100"), "{}", output.text());
        assert!(output.text().contains(" iutf8"), "{}", output.text());
        assert!(!output.text().contains("-iutf8"), "{}", output.text());
    }

    #[test]
    fn the_shell_outlives_the_reader_or_the_writer_dropped_alone() {
        let (_output, writer, without_writer) = spawned(sh(&["-c", "sleep 1; exit 5"]));
        drop(writer);
        let PtyChild {
            reader,
            writer: _writer,
            control: without_reader,
        } = spawn(sh(&["-c", "sleep 1; exit 5"]), SIZE).expect("the shell");
        drop(reader);

        assert_eq!(without_writer.wait_exit(WAIT).and_then(|exit| exit.code), Some(5));
        assert_eq!(without_reader.wait_exit(WAIT).and_then(|exit| exit.code), Some(5));
    }

    #[test]
    fn the_exit_code_and_the_killing_signal_are_reported() {
        let (_exited_output, _exited_writer, exited) = spawned(sh(&["-c", "exit 7"]));
        let (_killed_output, _killed_writer, killed) = spawned(sh(&["-c", "kill -9 $$"]));

        assert_eq!(
            exited.wait_exit(WAIT),
            Some(PtyExit {
                code: Some(7),
                signal: None
            })
        );
        assert_eq!(
            killed.wait_exit(WAIT),
            Some(PtyExit {
                code: None,
                signal: Some(libc::SIGKILL)
            })
        );
    }

    #[test]
    fn close_returns_at_once_and_ends_an_interactive_shell_by_hangup() {
        let (mut output, _writer, control) = spawned(sh(&[]));
        assert_eq!(control.exit(), None);

        let started = Instant::now();
        control.close();
        control.close();
        let returned = started.elapsed();

        assert!(returned < Duration::from_millis(100), "{returned:?}");
        assert!(control.wait_exit(WAIT).is_some());
        assert!(started.elapsed() < CLOSE_GRACE, "{:?}", started.elapsed());
        assert!(output.ended_within(WAIT));
    }

    #[test]
    fn close_kills_a_group_that_ignores_the_hangup_once_the_grace_is_over() {
        let (mut output, _writer, control) = spawned(sh(&["-c", "trap '' HUP; sleep 30 & echo job:$!; wait"]));
        let job = output.number_after("job:").expect("the job's pid");

        let started = Instant::now();
        control.close();

        assert_eq!(
            control.wait_exit(WAIT),
            Some(PtyExit {
                code: None,
                signal: Some(libc::SIGKILL)
            })
        );
        assert!(started.elapsed() >= CLOSE_GRACE, "{:?}", started.elapsed());
        assert!(output.ended_within(WAIT));
        assert!(ends_within(job, WAIT), "the job {job} outlived close");
    }

    #[test]
    fn close_kills_a_job_the_shell_left_in_its_group_after_it_exited() {
        let (mut output, _writer, control) = spawned(sh(&["-c", "trap '' HUP; sleep 30 & echo job:$!"]));
        let job = output.number_after("job:").expect("the job's pid");
        assert_eq!(control.wait_exit(WAIT).and_then(|exit| exit.code), Some(0));
        assert!(running(job), "the job outlives the shell");

        control.close();

        assert!(ends_within(job, WAIT), "the job {job} outlived close");
        assert!(
            ends_within(control.pid(), WAIT),
            "the shell is reaped once close is done"
        );
    }

    // macOS revokes the terminal from every holder once the session leader exits; on Linux a job in a session of its
    // own keeps it open, out of reach of the group's signals.
    #[cfg(target_os = "linux")]
    #[test]
    fn close_wakes_a_reader_that_a_job_outside_the_shell_keeps_open() {
        let (mut output, _writer, control) = spawned(sh(&["-c", "trap '' HUP; setsid sleep 30 & echo job:$!"]));
        let job = output.number_after("job:").expect("the job's pid");
        assert_eq!(control.wait_exit(WAIT).and_then(|exit| exit.code), Some(0));
        assert!(
            !output.ended_within(Duration::from_millis(300)),
            "the job holds the terminal open"
        );

        let started = Instant::now();
        control.close();
        let woke = output.ended_within(Duration::from_secs(1));
        let _ = rustix::process::kill_process(pid(job), rustix::process::Signal::KILL);

        assert!(woke);
        assert!(started.elapsed() < CLOSE_GRACE, "{:?}", started.elapsed());
    }

    #[test]
    fn the_environment_follows_the_policy_then_env_then_env_remove() {
        assert!(
            std::env::var_os("CARGO_PKG_NAME").is_some(),
            "cargo and nextest set it for a test"
        );
        let script = "printf 'path=%s\\n' \"$PATH\"; printf 'pkg=%s\\n' \"${CARGO_PKG_NAME-unset}\"; \
             printf 'set=%s\\n' \"${TP_SET-unset}\"; printf 'home=%s\\n' \"${HOME-unset}\"; \
             printf 'both=%s\\n' \"${TP_BOTH-unset}\"; printf 'arg0=%s\\n' \"$0\"; echo tp-env-done";
        let run = |names: &'static [&'static str]| {
            let mut command = sh(&["-c", script]);
            command.inherit = Inherit::Minimal(names);
            command.arg0 = Some(OsString::from("tp-shell"));
            command.env = vec![
                (OsString::from("TP_SET"), OsString::from("yes")),
                (OsString::from("TP_BOTH"), OsString::from("x")),
            ];
            command.env_remove = vec![OsString::from("HOME"), OsString::from("TP_BOTH")];
            let before = crate::host::effective_path_now();
            let (mut output, _writer, _control) = spawned(command);
            let after = crate::host::effective_path_now();
            assert!(output.shows("tp-env-done"), "{}", output.text());
            (output.text(), [before, after])
        };
        let line = |text: &str, name: &str| {
            text.lines().find_map(|line| {
                line.trim_end_matches('\r')
                    .strip_prefix(&format!("{name}="))
                    .map(str::to_owned)
            })
        };

        let (dropped, paths) = run(&[]);
        let (kept, _) = run(&["CARGO_PKG_NAME"]);

        assert_eq!(line(&dropped, "pkg").as_deref(), Some("unset"));
        assert_eq!(line(&kept, "pkg"), std::env::var("CARGO_PKG_NAME").ok());
        assert_eq!(line(&dropped, "set").as_deref(), Some("yes"));
        assert_eq!(line(&dropped, "home").as_deref(), Some("unset"));
        assert_eq!(line(&dropped, "both").as_deref(), Some("unset"));
        assert_eq!(line(&dropped, "arg0").as_deref(), Some("tp-shell"));
        let path = line(&dropped, "path").map(OsString::from);
        assert!(
            path.as_ref().is_some_and(|path| paths.contains(path)),
            "{path:?} vs {paths:?}"
        );
    }

    #[test]
    fn a_missing_working_folder_fails_the_spawn() {
        let mut command = sh(&["-c", "exit 0"]);
        command.cwd = Some(PathBuf::from("/no/such/folder/tablepro-pty"));

        let refused = spawn(command, SIZE).err();

        assert_eq!(refused.as_ref().map(PtyError::code), Some("pty.spawn_failed"));
        assert!(matches!(
            refused,
            Some(PtyError::Spawn {
                io_kind: io::ErrorKind::NotFound,
                ..
            })
        ));
    }

    #[test]
    fn the_default_shell_is_a_login_shell() {
        let (program, arg0) = default_shell().expect("a shell");
        let name = program.path().file_name().expect("a file name");

        let mut expected = OsString::from("-");
        expected.push(name);
        assert!(program.path().is_absolute());
        assert_eq!(arg0, Some(expected));
        assert!(program.path().is_file());
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    fn cmd(args: &[&str]) -> PtyCommand {
        let comspec = std::env::var_os("ComSpec").unwrap_or_else(|| OsString::from(r"C:\Windows\System32\cmd.exe"));
        let mut command = PtyCommand::new(Program::absolute(PathBuf::from(comspec)).expect("cmd.exe"));
        command.args = args.iter().map(OsString::from).collect();
        command
    }

    #[test]
    fn output_comes_back_and_the_reader_ends_with_the_shell() {
        let (mut output, _writer, control) = spawned(cmd(&["/c", "echo", "tp-ok"]));

        assert!(output.shows("tp-ok"), "{}", output.text());
        assert_eq!(control.wait_exit(WAIT).and_then(|exit| exit.code), Some(0));
        assert!(output.ended_within(WAIT));
    }

    #[test]
    fn what_is_typed_reaches_the_shell_with_its_environment() {
        let mut command = cmd(&[]);
        command.env.push((OsString::from("TP_MARK"), OsString::from("42")));
        let (mut output, mut writer, control) = spawned(command);

        writer.write_all(b"echo tp-%TP_MARK%-ok\r\n").expect("typed");
        assert!(output.shows("tp-42-ok"), "{}", output.text());
        writer.write_all(b"exit 3\r\n").expect("typed");

        assert_eq!(control.wait_exit(WAIT).and_then(|exit| exit.code), Some(3));
    }

    #[test]
    fn the_shell_outlives_the_reader_or_the_writer_dropped_alone() {
        let wait_then_exit = ["/c", "ping -n 2 127.0.0.1 >nul & exit 5"];
        let (_output, writer, without_writer) = spawned(cmd(&wait_then_exit));
        drop(writer);
        let PtyChild {
            reader,
            writer: _writer,
            control: without_reader,
        } = spawn(cmd(&wait_then_exit), SIZE).expect("the shell");
        drop(reader);

        assert_eq!(without_writer.wait_exit(WAIT).and_then(|exit| exit.code), Some(5));
        assert_eq!(without_reader.wait_exit(WAIT).and_then(|exit| exit.code), Some(5));
    }

    #[test]
    fn the_exit_code_is_reported() {
        let (_output, _writer, control) = spawned(cmd(&["/c", "exit 7"]));

        assert_eq!(
            control.wait_exit(WAIT),
            Some(PtyExit {
                code: Some(7),
                signal: None
            })
        );
    }

    #[test]
    fn close_returns_at_once_and_ends_the_shell_and_the_reader() {
        let (mut output, _writer, control) = spawned(cmd(&[]));

        let started = Instant::now();
        control.close();
        control.close();
        let returned = started.elapsed();

        assert!(returned < Duration::from_millis(100), "{returned:?}");
        assert!(control.wait_exit(WAIT).is_some());
        assert!(output.ended_within(WAIT));
    }

    #[test]
    fn the_default_shell_exists() {
        let (program, arg0) = default_shell().expect("a shell");

        assert!(program.path().is_file());
        assert_eq!(arg0, None);
    }
}
