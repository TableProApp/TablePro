use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use pty_process::blocking::{Pts, Pty};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr};

use super::{CLOSE_GRACE, PtyCommand, PtyError, PtyExit, PtySize};
use crate::environment::{self, EnvironmentError};
use crate::launch::{self, Program, ProgramError};

// macOS reports a stopped child to waitid even when only WEXITED is asked for.
const STOP_RETRY: Duration = Duration::from_millis(100);

// A login starts the shell with these at their defaults; the app's ignored signals and mask would reach every job.
const RESET_SIGNALS: [libc::c_int; 10] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGPIPE,
    libc::SIGALRM,
    libc::SIGCHLD,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
];

pub(super) struct Reader {
    master: Arc<Pty>,
    wake: Arc<Wake>,
}

pub(super) struct Writer {
    master: Arc<Pty>,
    wake: Arc<Wake>,
}

pub(super) struct Control {
    master: Arc<Pty>,
    pid: u32,
    process: Process,
    closing: AtomicBool,
}

enum Process {
    Local {
        leader: Pid,
        shared: Arc<Shared>,
    },
    // A Flatpak's terminal program, started on the host through HostCommand (core ADR 0134).
    #[cfg(target_os = "linux")]
    Host(crate::flatpak::spawn::HostChild),
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    wake: Arc<Wake>,
}

// The flag stops a reader that a process outside the group keeps fed; the byte, never drained, ends a blocked poll.
struct Wake {
    closed: AtomicBool,
    read_end: PipeReader,
    write_end: PipeWriter,
}

// The leader is reaped only once close has signalled its group: until then its zombie keeps the number, so the group
// a signal goes to is still ours even after the shell exited and left a job in it.
struct State {
    child: Child,
    exit: Option<PtyExit>,
    reaped: bool,
    released: bool,
}

pub(super) fn spawn(command: PtyCommand, size: PtySize) -> Result<(Reader, Writer, Control), PtyError> {
    // macOS now and then refuses a new pair's name while other pairs are torn down; the next pair has one.
    let (master, pts) = pty_process::blocking::open()
        .or_else(|_| pty_process::blocking::open())
        .map_err(|error| PtyError::open(&io_error(&error)))?;
    master
        .resize(winsize(size))
        .map_err(|error| PtyError::resize(&io_error(&error)))?;
    utf8_input(&pts).map_err(|error| PtyError::open(&error))?;
    set_nonblocking(&master).map_err(|error| PtyError::open(&error))?;
    let (read_end, write_end) = io::pipe().map_err(|error| PtyError::io(&error))?;
    let wake = Arc::new(Wake {
        closed: AtomicBool::new(false),
        read_end,
        write_end,
    });
    #[cfg(target_os = "linux")]
    if command.program.is_host() {
        return host_spawn(command, master, &pts, wake);
    }
    let program = command.program.path().to_path_buf();
    // pty-process closes its copy of the terminal as the spawn returns. On macOS that close, racing a short program's
    // exit, makes the kernel discard what the program wrote and no one had read yet, so ours stays open until then.
    let slave = pts
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| PtyError::open(&error))?;
    let mut child = start(command, pts).map_err(|error| PtyError::spawn(&program, &error))?;
    let pid = child.id();
    let Some(leader) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(PtyError::spawn(&program, &io::Error::from(io::ErrorKind::InvalidData)));
    };
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            child,
            exit: None,
            reaped: false,
            released: false,
        }),
        changed: Condvar::new(),
        wake: Arc::clone(&wake),
    });
    let watcher = Arc::clone(&shared);
    let watching = thread::Builder::new()
        .name("tablepro-pty-wait".to_owned())
        .spawn(move || watch(&watcher, leader, slave));
    if let Err(error) = watching {
        shared.kill_unwatched(leader);
        return Err(PtyError::io(&error));
    }
    let master = Arc::new(master);
    Ok((
        Reader {
            master: Arc::clone(&master),
            wake: Arc::clone(&wake),
        },
        Writer {
            master: Arc::clone(&master),
            wake,
        },
        Control {
            master,
            pid,
            process: Process::Local { leader, shared },
            closing: AtomicBool::new(false),
        },
    ))
}

// The helper takes dups of the slave and the sandbox's copy closes as this returns, so the master reads the end of the
// output once the host program and its jobs close theirs.
#[cfg(target_os = "linux")]
fn host_spawn(
    command: PtyCommand,
    master: Pty,
    pts: &Pts,
    wake: Arc<Wake>,
) -> Result<(Reader, Writer, Control), PtyError> {
    let woken = Arc::clone(&wake);
    let child = crate::flatpak::spawn::start(command, pts, Arc::new(move || woken.set()))?;
    let master = Arc::new(master);
    Ok((
        Reader {
            master: Arc::clone(&master),
            wake: Arc::clone(&wake),
        },
        Writer {
            master: Arc::clone(&master),
            wake,
        },
        Control {
            master,
            pid: child.pid(),
            process: Process::Host(child),
            closing: AtomicBool::new(false),
        },
    ))
}

// From `command`, so the program is the checked one and the environment follows its policy; pty-process then makes
// the child a session leader with the terminal as its controlling one before the hook below runs.
fn start(command: PtyCommand, pts: Pts) -> io::Result<Child> {
    let PtyCommand {
        program,
        args,
        arg0,
        cwd,
        inherit,
        env,
        env_remove,
        held: _,
    } = command;
    let mut std_command = launch::command(&program, inherit);
    std_command.args(args).envs(env);
    for name in env_remove {
        std_command.env_remove(name);
    }
    if let Some(arg0) = arg0 {
        std_command.arg0(arg0);
    }
    if let Some(cwd) = cwd {
        std_command.current_dir(cwd);
    }
    // SAFETY: the hook runs in the child between fork and exec and makes only async-signal-safe calls on its stack.
    let pty_command = unsafe { pty_process::blocking::Command::from(std_command).pre_exec(reset_child) };
    pty_command.spawn(pts).map_err(|error| io_error(&error))
}

fn reset_child() -> io::Result<()> {
    // SAFETY: sigemptyset, sigprocmask and signal are async-signal-safe, and the set lives on this stack.
    unsafe {
        let mut empty = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
        libc::sigemptyset(empty.as_mut_ptr());
        if libc::sigprocmask(libc::SIG_SETMASK, empty.as_ptr(), std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        for signal in RESET_SIGNALS {
            libc::signal(signal, libc::SIG_DFL);
        }
    }
    close_inherited_on_exec();
    Ok(())
}

// A library's descriptor opened without CLOEXEC would reach the shell and every job; std's own error pipe already has
// the flag, so marking the rest leaves exec's failure report intact. Kernels before 5.11 refuse it and keep the fds.
#[cfg(target_os = "linux")]
fn close_inherited_on_exec() {
    // SAFETY: a raw system call, async-signal-safe, on no memory of ours.
    unsafe {
        libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC);
    }
}

#[cfg(not(target_os = "linux"))]
fn close_inherited_on_exec() {}

// Without IUTF8, which macOS leaves off, erasing a typed character in a cooked read removes one byte of it.
fn utf8_input(pts: &Pts) -> io::Result<()> {
    let mut modes = tcgetattr(pts)?;
    modes.input_modes.insert(InputModes::IUTF8);
    tcsetattr(pts, OptionalActions::Now, &modes)?;
    Ok(())
}

fn set_nonblocking(master: &Pty) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(master)?;
    rustix::fs::fcntl_setfl(master, flags | rustix::fs::OFlags::NONBLOCK)?;
    Ok(())
}

fn winsize(size: PtySize) -> pty_process::Size {
    pty_process::Size::new_with_pixel(size.rows, size.cols, size.pixel_width, size.pixel_height)
}

// pty-process wraps either an io::Error or an errno.
fn io_error(error: &pty_process::Error) -> io::Error {
    let source = std::error::Error::source(error);
    if let Some(errno) = source.and_then(|source| source.downcast_ref::<Errno>()) {
        return io::Error::from(*errno);
    }
    match source.and_then(|source| source.downcast_ref::<io::Error>()) {
        Some(io) => io
            .raw_os_error()
            .map_or_else(|| io::Error::from(io.kind()), io::Error::from_raw_os_error),
        None => io::Error::other(error.to_string()),
    }
}

fn watch(shared: &Shared, leader: Pid, slave: OwnedFd) {
    let exit = loop {
        match waitid(WaitId::Pid(leader), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT) {
            Ok(Some(status)) if status.exited() || status.killed() || status.dumped() => {
                break PtyExit {
                    code: status.exit_status(),
                    signal: status.terminating_signal(),
                };
            }
            Ok(_) => thread::sleep(STOP_RETRY),
            Err(Errno::INTR) => {}
            Err(_) => {
                break PtyExit {
                    code: None,
                    signal: None,
                };
            }
        }
    };
    drop(slave);
    let mut state = shared.lock();
    state.exit = Some(exit);
    shared.changed.notify_all();
    let mut state = shared
        .changed
        .wait_while(state, |state| !state.released)
        .unwrap_or_else(PoisonError::into_inner);
    let _ = state.child.wait();
    state.reaped = true;
    drop(state);
    shared.changed.notify_all();
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hang_up(&self, group: Pid) {
        let mut state = self.lock();
        if !state.reaped {
            let _ = kill_process_group(group, Signal::HUP);
            // A stopped member acts on the hangup only once it runs again.
            let _ = kill_process_group(group, Signal::CONT);
            state = self
                .changed
                .wait_timeout_while(state, CLOSE_GRACE, |state| state.exit.is_none())
                .map_or_else(|poisoned| poisoned.into_inner().0, |(state, _)| state);
            // The leader is gone or out of time; what it left in its group goes with it.
            let _ = kill_process_group(group, Signal::KILL);
        }
        state.released = true;
        drop(state);
        self.changed.notify_all();
        self.wake.set();
    }

    fn kill_now(&self, group: Pid) {
        let mut state = self.lock();
        if !state.reaped {
            let _ = kill_process_group(group, Signal::KILL);
        }
        state.released = true;
        drop(state);
        self.changed.notify_all();
        self.wake.set();
    }

    // No thread to watch the child: kill its group and reap it here, since nothing else will.
    fn kill_unwatched(&self, group: Pid) {
        let mut state = self.lock();
        let _ = kill_process_group(group, Signal::KILL);
        let _ = state.child.wait();
        state.reaped = true;
    }
}

impl Wake {
    fn set(&self) {
        self.closed.store(true, Ordering::Release);
        let _ = (&self.write_end).write(&[1]);
    }

    fn is_set(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

impl Reader {
    pub(super) fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.wake.is_set() {
                return Ok(0);
            }
            match rustix::io::read(&*self.master, &mut *buf) {
                Ok(read) => return Ok(read),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    if ready(&*self.master, PollFlags::IN, &self.wake.read_end)? == Ready::Woken {
                        return Ok(0);
                    }
                }
                // Linux reports a terminal whose every holder closed it as EIO, where macOS reads 0.
                Err(Errno::IO) => return Ok(0),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Writer {
    pub(super) fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.wake.is_set() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            match rustix::io::write(&*self.master, buf) {
                Ok(written) => return Ok(written),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    if ready(&*self.master, PollFlags::OUT, &self.wake.read_end)? == Ready::Woken {
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Ready {
    Master,
    Woken,
}

// A process outside the shell's group can hold the terminal open after the shell is gone, so a blocked read or
// write also waits on close's pipe rather than on the master alone.
fn ready(master: &impl AsFd, events: PollFlags, woken: &PipeReader) -> io::Result<Ready> {
    loop {
        let mut descriptors = [PollFd::new(master, events), PollFd::new(woken, PollFlags::IN)];
        match poll(&mut descriptors, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
        let [master, woken] = &descriptors;
        if !woken.revents().is_empty() {
            return Ok(Ready::Woken);
        }
        if !master.revents().is_empty() {
            return Ok(Ready::Master);
        }
    }
}

impl Control {
    // The kernel's terminal keeps no screen of its own.
    #[expect(clippy::unused_self, reason = "the Windows control's clear reads its console")]
    pub(super) fn clear(&self) -> bool {
        false
    }

    pub(super) fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.master
            .resize(winsize(size))
            .map_err(|error| PtyError::resize(&io_error(&error)))
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn close(&self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        let (leader, shared) = match &self.process {
            Process::Local { leader, shared } => (*leader, shared),
            #[cfg(target_os = "linux")]
            Process::Host(child) => {
                child.close();
                return;
            }
        };
        let hanging = Arc::clone(shared);
        let closing = thread::Builder::new()
            .name("tablepro-pty-close".to_owned())
            .spawn(move || hanging.hang_up(leader));
        // Without a thread the grace cannot run off the caller's thread, so the group is killed at once.
        if closing.is_err() {
            shared.kill_now(leader);
        }
    }

    pub(super) fn exit(&self) -> Option<PtyExit> {
        match &self.process {
            Process::Local { shared, .. } => shared.lock().exit,
            #[cfg(target_os = "linux")]
            Process::Host(child) => child.exit(),
        }
    }

    pub(super) fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        let shared = match &self.process {
            Process::Local { shared, .. } => shared,
            #[cfg(target_os = "linux")]
            Process::Host(child) => return child.wait_exit(timeout),
        };
        let state = shared.lock();
        shared
            .changed
            .wait_timeout_while(state, timeout, |state| state.exit.is_none())
            .map_or_else(|poisoned| poisoned.into_inner().0, |(state, _)| state)
            .exit
    }
}

pub(super) fn default_shell() -> Result<(Program, Option<OsString>), ProgramError> {
    // The host's own shell, or its /bin/sh when its user database cannot be read. Without the talk-name the shell is
    // the sandbox's, as it was before the host could be reached; an app that wants the host refuses that itself.
    #[cfg(target_os = "linux")]
    if crate::flatpak::host_access() {
        let (program, arg0) =
            crate::flatpak::host_shell().unwrap_or_else(|_| (Program::host("/bin/sh"), OsString::from("-sh")));
        return Ok((program, Some(arg0)));
    }
    let shell = environment::login_shell().map_err(|error| match error {
        EnvironmentError::NoShell { tried } => ProgramError::NotExecutable {
            path: tried.into_iter().last().unwrap_or_default(),
        },
        _ => ProgramError::NotExecutable {
            path: std::path::PathBuf::new(),
        },
    })?;
    let program = Program::absolute(&shell.path)?;
    let mut arg0 = OsString::from("-");
    arg0.push(shell.path.file_name().unwrap_or(shell.path.as_os_str()));
    Ok((program, Some(arg0)))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_wake_ends_a_read_and_a_write_that_nothing_else_would() {
        let (master, _held_open) = pty_process::blocking::open().expect("a pseudo-terminal");
        set_nonblocking(&master).expect("non-blocking");
        let (read_end, write_end) = io::pipe().expect("a pipe");
        let wake = Arc::new(Wake {
            closed: AtomicBool::new(false),
            read_end,
            write_end,
        });
        let master = Arc::new(master);
        let mut reader = Reader {
            master: Arc::clone(&master),
            wake: Arc::clone(&wake),
        };
        let mut writer = Writer {
            master,
            wake: Arc::clone(&wake),
        };
        let (sent, read) = mpsc::channel();
        thread::spawn(move || sent.send(reader.read(&mut [0u8; 64]).map_err(|error| error.kind())));

        assert!(
            read.recv_timeout(Duration::from_millis(200)).is_err(),
            "the read blocks"
        );
        wake.set();

        assert_eq!(read.recv_timeout(Duration::from_secs(5)), Ok(Ok(0)));
        assert_eq!(
            writer.write(b"x").map_err(|error| error.kind()),
            Err(io::ErrorKind::BrokenPipe)
        );
    }
}
