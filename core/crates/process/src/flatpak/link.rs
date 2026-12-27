use std::any::Any;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use ashpd::flatpak::{Development, HostCommandFlags};
use futures_util::StreamExt;
use tokio::sync::mpsc as queue;

use super::FlatpakError;

// A session helper answers in milliseconds; past this the bus is taken as gone.
const ANSWER: Duration = Duration::from_secs(10);
// Exits of ours reported before their spawn's reply was read; a bound so a stray stream cannot grow it.
const EARLY_LIMIT: usize = 256;
const KILL: u32 = libc::SIGKILL.unsigned_abs();

pub(crate) type Exited = Box<dyn FnOnce(u32) + Send>;

pub(crate) struct Spawn {
    // Set by a caller that stopped waiting: a queued request is dropped, and one already started is killed. A lock,
    // so a pid is either handed over or killed, never both nor neither.
    pub(crate) abandoned: Arc<Mutex<bool>>,
    pub(crate) cwd: PathBuf,
    pub(crate) argv: Vec<PathBuf>,
    // Sent as handles, then closed here once the helper holds its own copies.
    pub(crate) fds: Vec<(u32, OwnedFd)>,
    pub(crate) env: Vec<(String, String)>,
    // For a launch given up on: kept until the program the host still started has exited.
    pub(crate) held: Option<Arc<dyn Any + Send + Sync>>,
    // The raw wait status, from HostCommandExited.
    pub(crate) exited: Exited,
}

enum Request {
    Spawn(Spawn, mpsc::Sender<Result<u32, FlatpakError>>),
    Signal {
        pid: u32,
        signal: u32,
        group: bool,
        reply: mpsc::Sender<Result<(), FlatpakError>>,
    },
}

// One connection for the process, on a thread of its own: zbus with tokio needs a runtime that keeps polling, so the
// exit signals arrive while no call is waiting. WATCH_BUS ties every host process to this connection, so they go
// when the app does.
pub(crate) struct HostLink {
    requests: queue::UnboundedSender<Request>,
}

impl HostLink {
    // Started on first use. A refusal is kept: a talk-name granted later takes a restart, as Flatpak applies it.
    pub(crate) fn shared() -> Result<&'static Self, FlatpakError> {
        static LINK: OnceLock<Result<HostLink, FlatpakError>> = OnceLock::new();
        LINK.get_or_init(Self::start).as_ref().map_err(Clone::clone)
    }

    fn start() -> Result<Self, FlatpakError> {
        let (requests, received) = queue::unbounded_channel();
        let (ready, started) = mpsc::channel();
        thread::Builder::new()
            .name("tablepro-flatpak-host".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(_) => {
                        let _ = ready.send(Err(FlatpakError::Bus {
                            code: "flatpak.no_runtime",
                        }));
                        return;
                    }
                };
                runtime.block_on(serve(received, ready));
            })
            .map_err(|_| FlatpakError::Bus {
                code: "flatpak.no_thread",
            })?;
        match started.recv_timeout(ANSWER) {
            Ok(Ok(())) => Ok(Self { requests }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(FlatpakError::Bus {
                code: "flatpak.no_answer",
            }),
        }
    }

    pub(crate) fn spawn(&self, spawn: Spawn) -> Result<u32, FlatpakError> {
        self.spawn_within(spawn, ANSWER)
    }

    fn spawn_within(&self, spawn: Spawn, wait: Duration) -> Result<u32, FlatpakError> {
        let (reply, answer) = mpsc::channel();
        let abandoned = Arc::clone(&spawn.abandoned);
        self.requests.send(Request::Spawn(spawn, reply)).map_err(|_| gone())?;
        match answer.recv_timeout(wait) {
            Ok(answer) => answer,
            Err(_) => give_up(&abandoned, &answer),
        }
    }

    pub(crate) fn signal(&self, pid: u32, signal: i32, group: bool) -> Result<(), FlatpakError> {
        let (reply, answer) = mpsc::channel();
        let signal = u32::try_from(signal).map_err(|_| FlatpakError::Bus {
            code: "flatpak.bad_signal",
        })?;
        self.requests
            .send(Request::Signal {
                pid,
                signal,
                group,
                reply,
            })
            .map_err(|_| gone())?;
        answer.recv_timeout(ANSWER).map_err(|_| gone())?
    }
}

// A reply sent before the flag was set is the caller's, however late it came.
pub(super) fn give_up(
    abandoned: &Mutex<bool>,
    answer: &mpsc::Receiver<Result<u32, FlatpakError>>,
) -> Result<u32, FlatpakError> {
    let mut abandoned = abandoned.lock().unwrap_or_else(PoisonError::into_inner);
    match answer.try_recv() {
        Ok(answer) => answer,
        Err(_) => {
            *abandoned = true;
            Err(gone())
        }
    }
}

pub(super) fn hand_over(abandoned: &Mutex<bool>, reply: &mpsc::Sender<Result<u32, FlatpakError>>, pid: u32) -> bool {
    let abandoned = abandoned.lock().unwrap_or_else(PoisonError::into_inner);
    !*abandoned && reply.send(Ok(pid)).is_ok()
}

fn gone() -> FlatpakError {
    FlatpakError::Bus {
        code: "flatpak.link_gone",
    }
}

// What each started process's exit goes to, and exits that came before their spawn's reply was read.
#[derive(Default)]
struct Book {
    waiting: HashMap<u32, Exited>,
    early: HashMap<u32, u32>,
}

impl Book {
    fn started(&mut self, pid: u32, exited: Exited) -> Option<(Exited, u32)> {
        match self.early.remove(&pid) {
            Some(status) => Some((exited, status)),
            None => {
                self.waiting.insert(pid, exited);
                None
            }
        }
    }

    fn exit(&mut self, pid: u32, status: u32) -> Option<Exited> {
        let exited = self.waiting.remove(&pid);
        if exited.is_none() {
            if self.early.len() >= EARLY_LIMIT {
                self.early.clear();
            }
            self.early.insert(pid, status);
        }
        exited
    }
}

// A kill that failed leaves the program running, so only its exit lets go of what it uses.
fn hold_until_exit(ledger: &Mutex<Book>, pid: u32, held: Option<Arc<dyn Any + Send + Sync>>) {
    let ended = book(ledger).started(pid, Box::new(move |_| drop(held)));
    if let Some((exited, status)) = ended {
        exited(status);
    }
}

fn book(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

// Each call runs as a task of its own, so a helper slow to answer one never holds back another tab's close or the
// exits.
async fn serve(mut requests: queue::UnboundedReceiver<Request>, ready: mpsc::Sender<Result<(), FlatpakError>>) {
    let development = match Development::new().await {
        Ok(development) => Arc::new(development),
        Err(error) => {
            let _ = ready.send(Err(mapped(&error)));
            return;
        }
    };
    // Subscribed before the first spawn, so no exit can come before anyone listens.
    let exits = match development.receive_spawn_exited().await {
        Ok(exits) => exits,
        Err(error) => {
            let _ = ready.send(Err(mapped(&error)));
            return;
        }
    };
    let mut exits = std::pin::pin!(exits);
    let _ = ready.send(Ok(()));
    let ledger = Arc::new(Mutex::new(Book::default()));
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                None => return,
                Some(Request::Spawn(spawn, reply)) => {
                    tokio::spawn(start(Arc::clone(&development), Arc::clone(&ledger), spawn, reply));
                }
                Some(Request::Signal { pid, signal, group, reply }) => {
                    let development = Arc::clone(&development);
                    tokio::spawn(async move {
                        let sent = development.host_command_signal(pid, signal, group).await;
                        let _ = reply.send(sent.map_err(|error| mapped(&error)));
                    });
                }
            },
            exit = exits.next() => match exit {
                Some((pid, status)) => {
                    let exited = book(&ledger).exit(pid, status);
                    if let Some(exited) = exited {
                        exited(status);
                    }
                }
                // The bus went away: no exit will be reported, so each waiter hears of it now.
                None => {
                    let waiting: Vec<Exited> = book(&ledger).waiting.drain().map(|(_, exited)| exited).collect();
                    for exited in waiting {
                        exited(u32::MAX);
                    }
                    return;
                }
            },
        }
    }
}

async fn start(
    development: Arc<Development>,
    ledger: Arc<Mutex<Book>>,
    spawn: Spawn,
    reply: mpsc::Sender<Result<u32, FlatpakError>>,
) {
    let Spawn {
        abandoned,
        cwd,
        argv,
        fds,
        env,
        held,
        exited,
    } = spawn;
    if *abandoned.lock().unwrap_or_else(PoisonError::into_inner) {
        return;
    }
    let handles: HashMap<u32, &OwnedFd> = fds.iter().map(|(target, fd)| (*target, fd)).collect();
    let variables: HashMap<&str, &str> = env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let flags = HostCommandFlags::CLEAR_ENV | HostCommandFlags::WATCH_BUS;
    let started = development.host_command(&cwd, &argv, handles, variables, flags).await;
    drop(fds);
    match started {
        // A caller that gave up holds no handle to close it with, so nothing may outlive that.
        Ok(pid) if !hand_over(&abandoned, &reply, pid) => {
            hold_until_exit(&ledger, pid, held);
            let _ = development.host_command_signal(pid, KILL, true).await;
        }
        Ok(pid) => {
            let ready = book(&ledger).started(pid, exited);
            if let Some((exited, status)) = ready {
                exited(status);
            }
        }
        Err(error) => {
            let _ = reply.send(Err(mapped(&error)));
        }
    }
}

pub(crate) fn mapped(error: &ashpd::Error) -> FlatpakError {
    match error {
        // A method call's error comes back wrapped in PortalError, a proxy's own in Zbus.
        ashpd::Error::Zbus(error) | ashpd::Error::Portal(ashpd::PortalError::ZBus(error)) if unavailable(error) => {
            FlatpakError::HostUnavailable
        }
        ashpd::Error::PortalNotFound(_) => FlatpakError::HostUnavailable,
        _ => FlatpakError::Bus {
            code: "flatpak.bus_failed",
        },
    }
}

fn unavailable(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::FDO(fdo) => unavailable_fdo(fdo),
        zbus::Error::MethodError(name, _, _) => unavailable_name(name.as_str()),
        _ => false,
    }
}

fn unavailable_fdo(error: &zbus::fdo::Error) -> bool {
    matches!(
        error,
        zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_) | zbus::fdo::Error::AccessDenied(_)
    )
}

fn unavailable_name(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.AccessDenied"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // The host can still start the program after the caller gave up, so what it dials stays until that is settled.
    #[test]
    fn a_launch_given_up_on_keeps_what_its_program_uses_until_the_request_is_settled() {
        let (requests, mut received) = queue::unbounded_channel();
        let link = HostLink { requests };
        let held: Arc<dyn Any + Send + Sync> = Arc::new(7);
        let used = Arc::downgrade(&held);

        let given_up = link.spawn_within(
            Spawn {
                abandoned: Arc::default(),
                cwd: PathBuf::from("/"),
                argv: vec![PathBuf::from("/bin/true")],
                fds: Vec::new(),
                env: Vec::new(),
                held: Some(held),
                exited: Box::new(|_| {}),
            },
            Duration::from_millis(10),
        );

        assert!(given_up.is_err());
        assert!(
            used.upgrade().is_some(),
            "gone while the host could still start the program"
        );
        drop(received.try_recv());
        assert!(used.upgrade().is_none());
    }

    #[test]
    fn a_program_started_after_its_caller_gave_up_keeps_what_it_uses_until_it_exits() {
        let ledger = Mutex::new(Book::default());
        let held: Arc<dyn Any + Send + Sync> = Arc::new(7);
        let used = Arc::downgrade(&held);

        hold_until_exit(&ledger, 7, Some(held));

        assert!(used.upgrade().is_some(), "gone while the program still ran");
        let exited = book(&ledger).exit(7, 9).expect("the program's waiter");
        exited(9);
        assert!(used.upgrade().is_none());
    }

    #[test]
    fn a_program_that_exited_before_its_start_was_answered_lets_go_at_once() {
        let ledger = Mutex::new(Book::default());
        assert!(book(&ledger).exit(7, 9).is_none());
        let held: Arc<dyn Any + Send + Sync> = Arc::new(7);
        let used = Arc::downgrade(&held);

        hold_until_exit(&ledger, 7, Some(held));

        assert!(used.upgrade().is_none());
    }
}
