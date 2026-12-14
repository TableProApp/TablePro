use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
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
    // Set by a caller that stopped waiting: a queued request is dropped, and one already started is killed.
    pub(crate) abandoned: Arc<AtomicBool>,
    pub(crate) cwd: PathBuf,
    pub(crate) argv: Vec<PathBuf>,
    // Sent as handles, then closed here once the helper holds its own copies.
    pub(crate) fds: Vec<(u32, OwnedFd)>,
    pub(crate) env: Vec<(String, String)>,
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
        let (reply, answer) = mpsc::channel();
        let abandoned = Arc::clone(&spawn.abandoned);
        self.requests.send(Request::Spawn(spawn, reply)).map_err(|_| gone())?;
        answer.recv_timeout(ANSWER).map_err(|_| {
            abandoned.store(true, Ordering::Release);
            gone()
        })?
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

fn gone() -> FlatpakError {
    FlatpakError::Bus {
        code: "flatpak.link_gone",
    }
}

async fn serve(mut requests: queue::UnboundedReceiver<Request>, ready: mpsc::Sender<Result<(), FlatpakError>>) {
    let development = match Development::new().await {
        Ok(development) => development,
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
    let mut waiting: HashMap<u32, Exited> = HashMap::new();
    let mut early: HashMap<u32, u32> = HashMap::new();
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                None => return,
                Some(Request::Spawn(spawn, reply)) => {
                    let Spawn { abandoned, cwd, argv, fds, env, exited } = spawn;
                    if abandoned.load(Ordering::Acquire) {
                        continue;
                    }
                    let handles: HashMap<u32, &OwnedFd> = fds.iter().map(|(target, fd)| (*target, fd)).collect();
                    let variables: HashMap<&str, &str> =
                        env.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
                    let flags = HostCommandFlags::ClearEnv | HostCommandFlags::WatchBus;
                    let started = development.host_command(&cwd, &argv, handles, variables, flags).await;
                    drop(fds);
                    match started {
                        // A caller that gave up holds no handle to close it with, so nothing may outlive that.
                        Ok(pid) if abandoned.load(Ordering::Acquire) || reply.send(Ok(pid)).is_err() => {
                            let _ = development.host_command_signal(pid, KILL, true).await;
                            early.remove(&pid);
                        }
                        Ok(pid) => match early.remove(&pid) {
                            Some(status) => exited(status),
                            None => {
                                waiting.insert(pid, exited);
                            }
                        },
                        Err(error) => {
                            let _ = reply.send(Err(mapped(&error)));
                        }
                    }
                }
                Some(Request::Signal { pid, signal, group, reply }) => {
                    let sent = development.host_command_signal(pid, signal, group).await;
                    let _ = reply.send(sent.map_err(|error| mapped(&error)));
                }
            },
            exit = exits.next() => match exit {
                Some((pid, status)) => match waiting.remove(&pid) {
                    Some(exited) => exited(status),
                    None => {
                        if early.len() >= EARLY_LIMIT {
                            early.clear();
                        }
                        early.insert(pid, status);
                    }
                },
                // The bus went away: no exit will be reported, so each waiter hears of it now.
                None => {
                    for (_, exited) in waiting.drain() {
                        exited(u32::MAX);
                    }
                    return;
                }
            },
        }
    }
}

pub(crate) fn mapped(error: &ashpd::Error) -> FlatpakError {
    match error {
        ashpd::Error::Zbus(zbus::Error::FDO(fdo)) if unavailable_fdo(fdo) => FlatpakError::HostUnavailable,
        ashpd::Error::Zbus(zbus::Error::MethodError(name, _, _)) if unavailable_name(name.as_str()) => {
            FlatpakError::HostUnavailable
        }
        ashpd::Error::PortalNotFound(_) => FlatpakError::HostUnavailable,
        _ => FlatpakError::Bus {
            code: "flatpak.bus_failed",
        },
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
