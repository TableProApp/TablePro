// Real shells against a temporary HOME: the runner's own dotfiles and environment are never read or changed.
#![cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
#![expect(
    clippy::expect_used,
    reason = "the helpers fail a test the way the test functions themselves do"
)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tablepro_process::{
    EnvironmentError, EnvironmentOrigin, HostEnvironment, HostPolicy, ResolveOptions, ResolvedEnvironment, ShellSource,
    resolve,
};

const SECRET: &str = "sentinel-7d1e9b40";

struct Home {
    folder: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().expect("a temp HOME"),
        }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its folders");
        fs::write(path, text).expect("the rc file");
    }

    fn probes(&self) -> usize {
        fs::read_to_string(self.path().join("probes"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }

    fn options(&self, shell: &Path, timeout: Duration) -> ResolveOptions {
        let mut base = vec![
            variable("PATH", "/usr/bin:/bin"),
            variable("LANG", "C"),
            variable("TERM", "xterm-256color"),
            variable("DYLD_FALLBACK_LIBRARY_PATH", "/nonexistent"),
        ];
        base.push((OsString::from("ZDOTDIR"), self.path().join("zdot").into_os_string()));
        ResolveOptions {
            timeout,
            shell_override: Some(shell.to_path_buf()),
            home: Some(self.path().to_path_buf()),
            base_environment: Some(base),
        }
    }

    fn sh(&self, timeout: Duration) -> ResolveOptions {
        self.options(Path::new("/bin/sh"), timeout)
    }

    fn host(&self, policy: HostPolicy) -> HostEnvironment {
        let options = self.sh(Duration::from_secs(10));
        HostEnvironment::with_resolver(policy, move || resolve(&options))
    }
}

// A Flatpak build runs the workspace's tests in its sandbox, where `resolve` refuses before it starts a shell: the app's
// own children run in the sandbox, talk-name or not, and the terminal reads the host through HostCommand instead.
fn host_shell_unreachable() -> bool {
    static UNREACHABLE: OnceLock<bool> = OnceLock::new();
    *UNREACHABLE.get_or_init(|| {
        matches!(
            resolve(&Home::new().sh(Duration::from_secs(10))),
            Err(EnvironmentError::Sandboxed)
        )
    })
}

fn variable(name: &str, value: &str) -> (OsString, OsString) {
    (OsString::from(name), OsString::from(value))
}

fn value<'a>(environment: &'a ResolvedEnvironment, name: &str) -> Option<&'a OsStr> {
    environment.get(name)
}

fn code(result: &Result<ResolvedEnvironment, EnvironmentError>) -> Option<&'static str> {
    result.as_ref().err().map(EnvironmentError::code)
}

fn zsh() -> Option<PathBuf> {
    ["/bin/zsh", "/usr/bin/zsh"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

#[test]
fn the_profile_s_exports_come_back_through_its_noise() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(
        ".profile",
        "echo 'welcome to this machine'\n\
         printf '\\033]0;a title\\007'\n\
         echo 'to stderr' >&2\n\
         export PROFILE_MARK=from-profile\n\
         export SAW_FLAG=\"$TABLEPRO_RESOLVING_ENVIRONMENT\"\n\
         export SAW_TERM=\"${TERM-unset}\"\n\
         PATH=\"$HOME/tools:$PATH\"; export PATH\n",
    );

    let environment = resolve(&home.sh(Duration::from_secs(10))).expect("the profile's environment");

    assert_eq!(value(&environment, "PROFILE_MARK"), Some(OsStr::new("from-profile")));
    assert_eq!(value(&environment, "SAW_FLAG"), Some(OsStr::new("1")));
    // An interactive shell may set TERM itself (bash sets "dumb"); the app's own value must not reach it.
    assert_ne!(value(&environment, "SAW_TERM"), Some(OsStr::new("xterm-256color")));
    assert_eq!(value(&environment, "TABLEPRO_RESOLVING_ENVIRONMENT"), None);
    assert_eq!(value(&environment, "DYLD_FALLBACK_LIBRARY_PATH"), None);
    assert_eq!(environment.path_dirs().first(), Some(&home.path().join("tools")));
    let EnvironmentOrigin::LoginShell(shell) = &environment.origin else {
        panic!("read through a login shell");
    };
    assert_eq!(
        (shell.path.as_path(), shell.source),
        (Path::new("/bin/sh"), ShellSource::Override)
    );
}

#[test]
fn zsh_reads_its_profile_and_rc_from_zdotdir() {
    if host_shell_unreachable() {
        return;
    }
    let Some(zsh) = zsh() else {
        return;
    };
    let home = Home::new();
    home.write("zdot/.zprofile", "path=(\"$HOME/zbin\" $path)\n");
    home.write(
        "zdot/.zshrc",
        "print -r -- 'noise from zshrc'\n\
         export ZSH_RC_MARK=interactive\n\
         export SAW_AUTO_UPDATE=\"$DISABLE_AUTO_UPDATE\"\n",
    );

    let environment = resolve(&home.options(&zsh, Duration::from_secs(10))).expect("zsh's environment");

    assert_eq!(value(&environment, "ZSH_RC_MARK"), Some(OsStr::new("interactive")));
    assert_eq!(value(&environment, "SAW_AUTO_UPDATE"), Some(OsStr::new("true")));
    assert_eq!(value(&environment, "DISABLE_AUTO_UPDATE"), None);
    assert_eq!(environment.path_dirs().first(), Some(&home.path().join("zbin")));
}

#[test]
fn a_hanging_profile_is_stopped_with_everything_it_started() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "(sleep 3; touch \"$HOME/survived\") &\nsleep 30\n");
    let started = Instant::now();

    let result = resolve(&home.sh(Duration::from_secs(1)));

    assert_eq!(code(&result), Some("shell_env.timed_out"));
    assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
    // Past the job's own three seconds, so a job the group stop missed has had time to write.
    thread::sleep(Duration::from_secs(4));
    assert!(!home.path().join("survived").exists());
}

#[test]
fn a_profile_that_closes_its_output_and_hangs_is_stopped_with_everything_it_started() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(
        ".profile",
        "exec 1>&-\n(sleep 3; touch \"$HOME/survived\") &\nsleep 30\n",
    );

    let result = resolve(&home.sh(Duration::from_secs(1)));

    assert_eq!(code(&result), Some("shell_env.timed_out"));
    thread::sleep(Duration::from_secs(4));
    assert!(!home.path().join("survived").exists());
}

#[test]
fn a_background_job_holding_the_output_open_does_not_hold_the_reading() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "sleep 8 &\nexport AFTER_JOB=yes\n");
    let started = Instant::now();

    let environment = resolve(&home.sh(Duration::from_secs(10))).expect("the environment");

    assert_eq!(value(&environment, "AFTER_JOB"), Some(OsStr::new("yes")));
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}

#[test]
fn a_profile_that_exits_prints_no_environment() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "exit 3\n");

    let result = resolve(&home.sh(Duration::from_secs(10)));

    assert!(
        matches!(result, Err(EnvironmentError::NoOutput { exit_code: Some(3), .. })),
        "{result:?}"
    );
}

#[test]
fn a_profile_that_unsets_path_is_refused() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "unset PATH\n");

    assert_eq!(
        code(&resolve(&home.sh(Duration::from_secs(10)))),
        Some("shell_env.no_path")
    );
}

#[test]
fn concurrent_callers_and_misses_each_share_one_probe() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "echo probe >> \"$HOME/probes\"\nsleep 1\n");
    let host = home.host(HostPolicy {
        refresh_age: Duration::ZERO,
        ..HostPolicy::default()
    });
    let barrier = Arc::new(Barrier::new(8));

    let first = all_at_once(&barrier, || host.current().generation);
    let probes_after_first = home.probes();
    let after_miss = all_at_once(&barrier, || host.refresh_after_miss().generation);

    assert_eq!(probes_after_first, 1);
    assert_eq!(home.probes(), 2);
    assert!(first.iter().all(|generation| *generation == 1), "{first:?}");
    assert!(after_miss.iter().all(|generation| *generation == 2), "{after_miss:?}");
}

#[test]
fn a_failed_refresh_keeps_the_last_good_environment() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "export GOOD_MARK=kept\n");
    let host = home.host(HostPolicy::default());
    let good = host.current();
    home.write(".profile", "exit 4\n");

    let refreshed = host.refresh();

    assert_eq!(refreshed.generation, good.generation);
    let environment = refreshed.environment.as_ref().expect("the last good environment");
    assert_eq!(value(environment, "GOOD_MARK"), Some(OsStr::new("kept")));
    assert_eq!(
        refreshed.failure().map(EnvironmentError::code),
        Some("shell_env.no_output")
    );
}

#[test]
fn a_miss_inside_the_failure_cooldown_runs_no_shell() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(".profile", "echo probe >> \"$HOME/probes\"\nexit 5\n");
    let host = home.host(HostPolicy {
        refresh_age: Duration::ZERO,
        failure_cooldown: Duration::from_secs(60),
        ..HostPolicy::default()
    });

    let failed = host.current();
    host.refresh_after_miss();
    host.refresh_after_miss();
    assert_eq!(home.probes(), 1);
    host.refresh();

    assert_eq!(code(&failed.environment), Some("shell_env.no_output"));
    assert_eq!(home.probes(), 2);
}

#[test]
fn an_exported_secret_never_reaches_debug_display_or_an_error() {
    if host_shell_unreachable() {
        return;
    }
    let home = Home::new();
    home.write(
        ".profile",
        &format!("export TEST_SECRET={SECRET}\necho {SECRET}\necho {SECRET} >&2\n"),
    );
    let host = home.host(HostPolicy::default());

    let snapshot = host.current();
    let environment = snapshot.environment.as_ref().expect("the environment");
    home.write(".profile", &format!("echo {SECRET}\necho {SECRET} >&2\nexit 6\n"));
    let failed = resolve(&home.sh(Duration::from_secs(10)));
    let error = failed.as_ref().expect_err("the profile exits");

    assert_eq!(value(environment, "TEST_SECRET"), Some(OsStr::new(SECRET)));
    for text in [
        format!("{environment:?}"),
        format!("{snapshot:?}"),
        format!("{host:?}"),
        format!("{error}"),
        format!("{error:?}"),
        format!("{:?}", home.sh(Duration::from_secs(10))),
    ] {
        assert!(!text.contains(SECRET), "{text}");
    }
}

fn all_at_once<T: Send>(barrier: &Arc<Barrier>, call: impl Fn() -> T + Sync) -> Vec<T> {
    thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let barrier = Arc::clone(barrier);
                let call = &call;
                scope.spawn(move || {
                    barrier.wait();
                    call()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a caller"))
            .collect()
    })
}
