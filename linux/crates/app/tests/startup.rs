#![allow(clippy::disallowed_methods, reason = "a test runs the app in a child process")]
#![expect(
    clippy::print_stderr,
    reason = "a harness-free test binary reports its own failures on stderr"
)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

#[path = "support/settings_schema.rs"]
mod settings_schema;

/// A run that has not finished by now is a run that never will: every
/// case here exits on its own within milliseconds. Without this, a
/// case that wrongly opens a window waits for a user who is not
/// there, and the suite hangs instead of failing.
const RUN_LIMIT: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    let (Ok(schemas), Ok(empty), Ok(runtime)) = (compiled_schema_dir(), empty_dir(), runtime_dir()) else {
        return ExitCode::FAILURE;
    };
    let sandbox = Sandbox {
        empty: &empty,
        runtime: &runtime,
    };
    if the_binary_has_no_posthog_key().is_err() {
        return ExitCode::FAILURE;
    }
    let cases = [
        help_all_lists_the_gapplication_options(&schemas, &sandbox),
        version_prints_the_version_with_no_display_or_schema(&sandbox),
        commands_need_no_display_or_schema(&sandbox),
        an_unknown_word_is_a_usage_error(&sandbox),
        a_missing_schema_is_reported(&sandbox),
    ];
    match cases.iter().all(Result::is_ok) {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// The directories a run is confined to.
struct Sandbox<'a> {
    empty: &'a Path,
    runtime: &'a Path,
}

fn target_tmp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// The binary opens its settings during startup, so every case needs the
/// schema somewhere GIO can find it. Meson installs it; here the test
/// compiles it next to the test binary.
fn compiled_schema_dir() -> Result<PathBuf, ()> {
    let dir = target_tmp("schemas");
    std::fs::create_dir_all(&dir).map_err(|error| eprintln!("could not create {}: {error}", dir.display()))?;
    settings_schema::compile(&dir, &[tablepro_app::config::APP_ID]).map_err(|error| eprintln!("{error}"))?;
    Ok(dir)
}

/// The binary under an environment that carries nothing in from the
/// machine running the test.
///
/// GLib looks for a schema in `GSETTINGS_SCHEMA_DIR`, then in
/// `XDG_DATA_HOME`, then across `XDG_DATA_DIRS`. A developer who
/// installed the schema into their own data directory, which is how
/// the app runs without meson, would otherwise have it found through
/// the second of those, and the case that asks what happens when no
/// schema is installed would be answered by their machine instead of
/// by the code.
///
/// `XDG_RUNTIME_DIR` is the test's own, so nothing the binary leaves
/// there, such as SSH control sockets, lands beside a TablePro the
/// developer has open.
fn tablepro(sandbox: &Sandbox<'_>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tablepro"));
    command
        .env("LC_ALL", "C.UTF-8")
        .env("GSETTINGS_BACKEND", "memory")
        .env("XDG_DATA_HOME", sandbox.empty)
        .env("XDG_DATA_DIRS", sandbox.empty)
        .env("XDG_RUNTIME_DIR", sandbox.runtime)
        .env_remove("LANGUAGE")
        .stdin(Stdio::null());
    command
}

/// A directory that exists and stays empty, so a lookup through it
/// finds nothing rather than failing for want of the directory.
fn empty_dir() -> Result<PathBuf, ()> {
    let dir = target_tmp("no-schemas");
    std::fs::create_dir_all(&dir).map_err(|error| eprintln!("could not create {}: {error}", dir.display()))?;
    Ok(dir)
}

/// A runtime directory of the test's own. GLib and the XDG base directory
/// specification expect it to be private to the user, so it is created
/// with mode 0700.
fn runtime_dir() -> Result<PathBuf, ()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let dir = target_tmp("runtime");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .and_then(|()| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)))
        .map_err(|error| eprintln!("could not create {}: {error}", dir.display()))?;
    Ok(dir)
}

fn run(command: &mut Command, what: &str) -> Result<Output, ()> {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| eprintln!("could not run tablepro for {what}: {error}"))?;
    wait_with_limit(child, what)
}

fn wait_with_limit(mut child: Child, what: &str) -> Result<Output, ()> {
    let deadline = Instant::now() + RUN_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(error) => {
                eprintln!("could not wait for tablepro during {what}: {error}");
                return Err(());
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("tablepro did not exit within {RUN_LIMIT:?} during {what}");
            return Err(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child
        .wait_with_output()
        .map_err(|error| eprintln!("could not read tablepro output for {what}: {error}"))
}

fn combined(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

// The binary is built with the library this test links, so one key for both.
fn the_binary_has_no_posthog_key() -> Result<(), ()> {
    if tablepro_app::config::POSTHOG_KEY.is_empty() {
        return Ok(());
    }
    eprintln!("the tests have a PostHog key; build them with TABLEPRO_POSTHOG_KEY empty, as meson test does");
    Err(())
}

/// `--help-gapplication` appears only once GApplication has parsed the
/// command line, which happens after `run()` registered the embedded
/// GResource. A missing or malformed gresource aborts before that.
fn help_all_lists_the_gapplication_options(schemas: &Path, sandbox: &Sandbox<'_>) -> Result<(), ()> {
    let output = run(
        tablepro(sandbox).arg("--help-all").env("GSETTINGS_SCHEMA_DIR", schemas),
        "--help-all",
    )?;

    if !output.status.success() {
        eprintln!(
            "tablepro --help-all exited with {}:\n{}",
            output.status,
            combined(&output)
        );
        return Err(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for option in ["--help-gapplication", "--new-window"] {
        if !stdout.contains(option) {
            eprintln!("tablepro --help-all did not list {option}:\n{stdout}");
            return Err(());
        }
    }
    Ok(())
}

// Without a display GTK cannot start and without the schema the GUI refuses to, so a run that succeeds here
// opened no window.
fn headless(sandbox: &Sandbox<'_>) -> Command {
    let mut command = tablepro(sandbox);
    command
        .env("GSETTINGS_SCHEMA_DIR", sandbox.empty)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    command
}

fn commands_need_no_display_or_schema(sandbox: &Sandbox<'_>) -> Result<(), ()> {
    let cases: [(&[&str], &str); 7] = [
        (&["--help"], "completion"),
        (&["-h"], "completion"),
        (&["help"], "completion"),
        (&["help", "query"], "--connection"),
        (&["completion", "bash"], "tablepro"),
        (&["completion", "zsh"], "tablepro"),
        (&["completion", "fish"], "tablepro"),
    ];
    for (arguments, expected) in cases {
        let what = arguments.join(" ");
        let output = run(headless(sandbox).args(arguments), &what)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || !stdout.contains(expected) {
            eprintln!(
                "tablepro {what} exited with {} without {expected} on stdout:\n{}",
                output.status,
                combined(&output)
            );
            return Err(());
        }
    }
    Ok(())
}

// It once opened a window saying the file could not be found.
fn an_unknown_word_is_a_usage_error(sandbox: &Sandbox<'_>) -> Result<(), ()> {
    let output = run(headless(sandbox).arg("qeury"), "an unknown word")?;

    if output.status.code() != Some(2) || output.stderr.is_empty() {
        eprintln!(
            "tablepro qeury exited with {}, not 2 with a message:\n{}",
            output.status,
            combined(&output)
        );
        return Err(());
    }
    Ok(())
}

fn version_prints_the_version_with_no_display_or_schema(sandbox: &Sandbox<'_>) -> Result<(), ()> {
    let output = run(headless(sandbox).arg("--version"), "--version")?;

    if !output.status.success() {
        eprintln!(
            "tablepro --version exited with {}:\n{}",
            output.status,
            combined(&output)
        );
        return Err(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains(tablepro_app::config::VERSION) {
        eprintln!(
            "tablepro --version did not print {}:\n{}",
            tablepro_app::config::VERSION,
            combined(&output)
        );
        return Err(());
    }
    Ok(())
}

/// Without the schema installed the app must name what is missing and
/// exit, not abort inside GIO with nothing to go on.
fn a_missing_schema_is_reported(sandbox: &Sandbox<'_>) -> Result<(), ()> {
    let output = run(
        tablepro(sandbox).env("GSETTINGS_SCHEMA_DIR", sandbox.empty),
        "a missing schema",
    )?;

    if output.status.success() {
        eprintln!("tablepro started with no settings schema installed");
        return Err(());
    }
    let reported = combined(&output);
    if !reported.contains(tablepro_app::config::APP_ID) {
        eprintln!("the startup failure did not name the schema:\n{reported}");
        return Err(());
    }
    Ok(())
}
