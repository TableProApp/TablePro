// The process's one reading of the login shell: started once, shared by every caller, read again only after a miss.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::environment::{self, EnvironmentError, ResolveOptions, ResolvedEnvironment};
use crate::locate;

const TOOLCHAIN_VARIABLES: [&str; 3] = ["DOTNET_ROOT", "DOTNET_ROOT_ARM64", "DOTNET_ROOT_X64"];

type Resolver = dyn Fn() -> Result<ResolvedEnvironment, EnvironmentError> + Send + Sync;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPolicy {
    // A miss reads the shell again only once the last reading is this old: a tool installed a moment ago is found.
    pub refresh_age: Duration,
    // After a failed reading, a miss waits this long before the shell runs again.
    pub failure_cooldown: Duration,
    // A caller stops waiting after this and gets what is known; the probe itself carries on.
    pub wait_budget: Duration,
}

impl Default for HostPolicy {
    fn default() -> Self {
        Self {
            refresh_age: Duration::from_secs(30),
            failure_cooldown: Duration::from_secs(60),
            wait_budget: Duration::from_secs(11),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub environment: Result<ResolvedEnvironment, EnvironmentError>,
    // Changes whenever `environment` does, so a caller can tell a new reading from the one it has.
    pub generation: u64,
    // A later reading that failed while this one's environment was kept.
    pub last_failure: Option<EnvironmentError>,
}

impl Snapshot {
    fn pending(after: Duration, generation: u64) -> Self {
        Self {
            environment: Err(EnvironmentError::StillResolving { after }),
            generation,
            last_failure: None,
        }
    }

    pub fn failure(&self) -> Option<&EnvironmentError> {
        self.environment.as_ref().err().or(self.last_failure.as_ref())
    }

    pub fn effective_path(&self) -> Vec<PathBuf> {
        let Ok(environment) = &self.environment else {
            return locate::unresolved_dirs();
        };
        let mut dirs = environment.path_dirs();
        for dir in locate::system_dirs() {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    pub fn effective_path_value(&self) -> OsString {
        locate::join(self.effective_path())
    }

    pub fn toolchain_vars(&self) -> Vec<(OsString, OsString)> {
        let Ok(environment) = &self.environment else {
            return Vec::new();
        };
        TOOLCHAIN_VARIABLES
            .iter()
            .filter_map(|name| {
                let value = environment.get(name).filter(|value| !value.is_empty())?;
                Some((OsString::from(name), value.to_owned()))
            })
            .collect()
    }
}

pub struct HostEnvironment {
    inner: Arc<Inner>,
}

struct Inner {
    resolver: Box<Resolver>,
    policy: HostPolicy,
    state: Mutex<State>,
    settled: Condvar,
}

#[derive(Default)]
struct State {
    snapshot: Option<Arc<Snapshot>>,
    in_flight: bool,
    attempts: u64,
    attempted_at: Option<Instant>,
    failed_at: Option<Instant>,
    generation: u64,
}

enum Want {
    Any,
    FreshAfterMiss,
    Forced,
}

impl HostEnvironment {
    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<HostEnvironment> = OnceLock::new();
        SHARED.get_or_init(|| {
            Self::with_resolver(HostPolicy::default(), || {
                if cfg!(all(unix, not(any(target_os = "ios", target_os = "android"))))
                    && environment::started_from_terminal()
                {
                    return Ok(ResolvedEnvironment::inherited());
                }
                environment::resolve(&ResolveOptions::default())
            })
        })
    }

    pub fn with_resolver(
        policy: HostPolicy,
        resolver: impl Fn() -> Result<ResolvedEnvironment, EnvironmentError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                resolver: Box::new(resolver),
                policy,
                state: Mutex::new(State::default()),
                settled: Condvar::new(),
            }),
        }
    }

    // Blocks up to the wait budget the first time only.
    pub fn current(&self) -> Arc<Snapshot> {
        self.get(Want::Any)
    }

    pub fn last_known(&self) -> Option<Arc<Snapshot>> {
        self.inner.lock().snapshot.clone()
    }

    pub fn refresh_after_miss(&self) -> Arc<Snapshot> {
        self.get(Want::FreshAfterMiss)
    }

    pub fn refresh(&self) -> Arc<Snapshot> {
        self.get(Want::Forced)
    }

    fn get(&self, want: Want) -> Arc<Snapshot> {
        let mut state = self.inner.lock();
        if !self.inner.should_run(&state, &want)
            && let Some(snapshot) = &state.snapshot
        {
            return Arc::clone(snapshot);
        }
        // A reading already under way answers this caller too, so concurrent misses start one shell.
        let seen = state.attempts;
        if !state.in_flight {
            Inner::start(&self.inner, &mut state);
        }
        self.inner.wait(state, seen)
    }
}

impl fmt::Debug for HostEnvironment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.inner.lock();
        formatter
            .debug_struct("HostEnvironment")
            .field("policy", &self.inner.policy)
            .field("generation", &state.generation)
            .field("attempts", &state.attempts)
            .field("in_flight", &state.in_flight)
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn should_run(&self, state: &State, want: &Want) -> bool {
        if state.snapshot.is_none() {
            return true;
        }
        match want {
            Want::Any => false,
            Want::Forced => true,
            Want::FreshAfterMiss => {
                let older = |at: Option<Instant>, age: Duration| at.is_none_or(|at| at.elapsed() >= age);
                older(state.attempted_at, self.policy.refresh_age)
                    && older(state.failed_at, self.policy.failure_cooldown)
            }
        }
    }

    // The probe owns its child to the end: a waiter that gives up leaves it running, so no shell is left half killed.
    fn start(inner: &Arc<Self>, state: &mut State) {
        state.in_flight = true;
        let worker = Arc::clone(inner);
        let spawned = thread::Builder::new()
            .name("tablepro-shell-environment".to_owned())
            .spawn(move || {
                let result = (worker.resolver)();
                worker.settle(result);
            });
        if let Err(error) = spawned {
            let failure = EnvironmentError::Spawn {
                shell: PathBuf::new(),
                io_kind: error.kind(),
            };
            Self::apply(state, Err(failure));
        }
    }

    fn settle(&self, result: Result<ResolvedEnvironment, EnvironmentError>) {
        let mut state = self.lock();
        Self::apply(&mut state, result);
        drop(state);
        self.settled.notify_all();
    }

    // A failed reading keeps the last good environment: the user's tools did not move because one shell start failed.
    fn apply(state: &mut State, result: Result<ResolvedEnvironment, EnvironmentError>) {
        let now = Instant::now();
        state.in_flight = false;
        state.attempts += 1;
        state.attempted_at = Some(now);
        let kept = state
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.environment.is_ok())
            .cloned();
        let snapshot = match (result, kept) {
            (Ok(environment), _) => {
                state.failed_at = None;
                state.generation += 1;
                Snapshot {
                    environment: Ok(environment),
                    generation: state.generation,
                    last_failure: None,
                }
            }
            (Err(error), Some(good)) => {
                state.failed_at = Some(now);
                Snapshot {
                    environment: good.environment.clone(),
                    generation: good.generation,
                    last_failure: Some(error),
                }
            }
            (Err(error), None) => {
                state.failed_at = Some(now);
                state.generation += 1;
                Snapshot {
                    environment: Err(error),
                    generation: state.generation,
                    last_failure: None,
                }
            }
        };
        state.snapshot = Some(Arc::new(snapshot));
    }

    fn wait(&self, mut state: MutexGuard<'_, State>, seen: u64) -> Arc<Snapshot> {
        let started = Instant::now();
        let ends_at = started + self.policy.wait_budget;
        while state.attempts == seen {
            let Some(left) = ends_at
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
            else {
                return state
                    .snapshot
                    .clone()
                    .unwrap_or_else(|| Arc::new(Snapshot::pending(started.elapsed(), state.generation)));
            };
            state = self
                .settled
                .wait_timeout(state, left)
                .map(|(state, _)| state)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
        state
            .snapshot
            .clone()
            .unwrap_or_else(|| Arc::new(Snapshot::pending(started.elapsed(), state.generation)))
    }
}

// What a child's PATH is set to: the reading when there is one, without waiting for it.
pub(crate) fn effective_path_now() -> OsString {
    match HostEnvironment::shared().last_known() {
        Some(snapshot) => snapshot.effective_path_value(),
        None => locate::join(locate::unresolved_dirs()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    use super::*;
    use crate::environment::EnvironmentOrigin;

    fn environment(path: &str) -> ResolvedEnvironment {
        ResolvedEnvironment::from_variables(
            [
                (OsString::from("PATH"), OsString::from(path)),
                (OsString::from("DOTNET_ROOT"), OsString::from("/usr/local/share/dotnet")),
                (OsString::from("DOTNET_ROOT_X64"), OsString::new()),
            ],
            EnvironmentOrigin::Inherited,
            None,
        )
    }

    fn timed_out() -> EnvironmentError {
        EnvironmentError::TimedOut {
            shell: PathBuf::from("/bin/zsh"),
            after: Duration::from_secs(10),
        }
    }

    fn policy(refresh_age: Duration, failure_cooldown: Duration) -> HostPolicy {
        HostPolicy {
            refresh_age,
            failure_cooldown,
            wait_budget: Duration::from_secs(5),
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_effective_path_is_the_shell_s_then_the_system_s() {
        let snapshot = Snapshot {
            environment: Ok(environment("/opt/custom/bin:/usr/bin")),
            generation: 1,
            last_failure: None,
        };

        let path = snapshot.effective_path();

        assert_eq!(path.first(), Some(&PathBuf::from("/opt/custom/bin")));
        assert_eq!(path.iter().filter(|dir| *dir == &PathBuf::from("/usr/bin")).count(), 1);
        assert!(path.iter().all(|dir| dir.is_absolute()));
    }

    #[test]
    fn only_the_toolchain_variables_the_shell_set_are_passed_on() {
        let snapshot = Snapshot {
            environment: Ok(environment("/usr/bin")),
            generation: 1,
            last_failure: None,
        };

        assert_eq!(
            snapshot.toolchain_vars(),
            vec![(OsString::from("DOTNET_ROOT"), OsString::from("/usr/local/share/dotnet"))]
        );
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_good_environment() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let host = HostEnvironment::with_resolver(policy(Duration::ZERO, Duration::ZERO), move || {
            match counter.fetch_add(1, Ordering::SeqCst) {
                0 => Ok(environment("/opt/good/bin")),
                _ => Err(timed_out()),
            }
        });

        let first = host.current();
        let refreshed = host.refresh();

        assert_eq!(refreshed.generation, first.generation);
        assert!(refreshed.environment.is_ok());
        assert_eq!(
            refreshed.failure().map(EnvironmentError::code),
            Some("shell_env.timed_out")
        );
    }

    #[test]
    fn a_miss_inside_the_cooldown_does_not_run_the_shell_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let host = HostEnvironment::with_resolver(policy(Duration::ZERO, Duration::from_secs(60)), move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(timed_out())
        });

        host.current();
        host.refresh_after_miss();
        host.refresh_after_miss();
        host.refresh();

        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_miss_on_a_recent_reading_does_not_run_the_shell_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let host = HostEnvironment::with_resolver(policy(Duration::from_secs(30), Duration::ZERO), move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(environment("/usr/bin"))
        });

        let first = host.current();
        let after_miss = host.refresh_after_miss();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(after_miss.generation, first.generation);
    }

    #[test]
    fn a_waiter_past_its_budget_gets_a_pending_reading_and_the_probe_carries_on() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let host = HostEnvironment::with_resolver(
            HostPolicy {
                wait_budget: Duration::from_millis(50),
                ..HostPolicy::default()
            },
            move || {
                let _ = gate.lock().unwrap_or_else(PoisonError::into_inner).recv();
                Ok(environment("/usr/bin"))
            },
        );

        let pending = host.current();
        release.send(()).expect("the probe is waiting");
        let deadline = Instant::now() + Duration::from_secs(5);
        while host.last_known().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(
            pending.failure().map(EnvironmentError::code),
            Some("shell_env.still_resolving")
        );
        assert!(host.last_known().is_some_and(|snapshot| snapshot.environment.is_ok()));
    }
}
