use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use secrecy::ExposeSecret;
use tablepro_session::SshShellEnd;
use tablepro_session::runtime::Tasks;
use tablepro_terminal::{
    CliOpen, ClipboardTargets, Key, KeyEvent, KeyOptions, LaunchRefused, Mods, MouseButton, MouseEvent,
    SearchDirection, Session, SessionCommand, SessionConfig, TextModel, Win32Key, prepare, prepare_script,
};
use tokio_util::sync::CancellationToken;

pub(crate) use super::relay::{RELAYING, Relaying};
pub(crate) use super::remote::{open_ssh_shell, ssh_shell_offer};
use super::{
    TerminalCellPoint, TerminalCommand, TerminalEnvVar, TerminalEvent, TerminalKeyEvent, TerminalListener,
    TerminalMouseEvent, TerminalOptionAsAlt, TerminalRequest, TerminalScroll, TerminalSearchMatch, TerminalSearchState,
    TerminalSize, TerminalSurface, TerminalTextRange, TerminalTheme,
};
use crate::error::CoreError;
use crate::masking::off_the_caller;
use crate::terminal_abi::TpTermView;

mod cli;
mod convert;
mod errors;
mod view;
mod wake;

pub(super) use cli::pass_gate;
pub(crate) use cli::{
    cli_check, cli_flavour, cli_gate, cli_offer, cli_route, cli_runs_files, open_cli, process_env, sweep_credentials,
};
use convert::{given_path, theme};
use errors::prepare_error;
pub(super) use errors::{session_closed, session_error};
pub(crate) use view::TermView;
use wake::{Gate, Wake};

const ROOTS_FILE: &str = "roots.pem";

pub(crate) struct Live {
    session: Session,
    wake: Arc<Wake>,
    // An SSH shell's, which ends with its SSH session (remote.rs).
    pub(super) end: Option<SshShellEnd>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.wake.shut();
    }
}

// The client's `--version` probe runs inside config, so it runs off the caller. A cancel before or during it wins over
// what it leads to, and the spawn's own guard asks last, as open_cli's does.
pub(crate) async fn open(
    request: TerminalRequest,
    listener: Box<dyn TerminalListener>,
    abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    let tasks = crate::runtime::tasks()?;
    off_the_caller(move || {
        // The blocking pool can start this after a cancel that came while it waited.
        if abandoned.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let config = config(request);
        if abandoned.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        guarded_start(config?, listener, tasks, move || match abandoned.is_cancelled() {
            true => Err(CoreError::Cancelled),
            false => Ok(()),
        })
    })
    .await
}

// The guard runs right before the spawn, with the terminal built; its refusal starts nothing and is what the call
// returns.
pub(super) fn guarded_start(
    mut config: SessionConfig,
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
    last_word: impl FnOnce() -> Result<(), CoreError> + Send + 'static,
) -> Result<Live, CoreError> {
    let verdict = Arc::new(Mutex::new(None));
    let recorded = Arc::clone(&verdict);
    config.guard_launch(move || {
        last_word().map_err(|error| {
            *recorded.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
            LaunchRefused
        })
    });
    let started = start(config, listener, tasks);
    match verdict.lock().unwrap_or_else(PoisonError::into_inner).take() {
        Some(error) => Err(error),
        None => started,
    }
}

pub(super) fn start(
    config: SessionConfig,
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
) -> Result<Live, CoreError> {
    let wake = Arc::new(Wake {
        listener,
        tasks,
        gate: Mutex::new(Gate::default()),
        idle: Condvar::new(),
    });
    let notified = Arc::clone(&wake);
    let session = Session::spawn(config, Arc::new(move || notified.schedule())).map_err(session_error)?;
    Ok(Live {
        session,
        wake,
        end: None,
    })
}

// Where a terminal opens, the same for a shell and a client.
pub(super) struct Setup {
    pub(super) size: TerminalSize,
    pub(super) scrollback_lines: u32,
    pub(super) theme: TerminalTheme,
    pub(super) option_as_alt: TerminalOptionAsAlt,
    pub(super) cwd: Option<String>,
    pub(super) env: Vec<TerminalEnvVar>,
    pub(super) env_remove: Vec<String>,
    pub(super) app_version: String,
}

fn config(request: TerminalRequest) -> Result<SessionConfig, CoreError> {
    let TerminalRequest {
        command,
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
    } = request;
    let mut config = shell_config(Setup {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
    })?;
    if let TerminalCommand::Cli {
        target,
        route,
        secret,
        tool_path,
        roots_file,
        credential_root,
        script,
    } = command
    {
        let roots_file = given_path(roots_file);
        let open = CliOpen {
            target: &target.into(),
            route: route.into(),
            secret: secret.as_ref().map(ExposeSecret::expose_secret),
            tool: Path::new(&tool_path),
            roots_file: roots_file.as_deref(),
            credential_root: Path::new(&credential_root),
        };
        let launch = match script {
            Some(script) => prepare_script(&open, &script.into()),
            None => prepare(&open),
        }
        .map_err(|error| prepare_error(&error))?;
        config
            .apply_cli(&launch.plan, launch.credentials)
            .map_err(session_error)?;
    }
    Ok(config)
}

pub(super) fn shell_config(setup: Setup) -> Result<SessionConfig, CoreError> {
    let mut config = SessionConfig::new(SessionCommand::LoginShell, setup.size.into());
    config.scrollback_lines = usize::try_from(setup.scrollback_lines).unwrap_or(usize::MAX);
    config.theme = theme(&setup.theme)?;
    config.key_options = KeyOptions {
        option_as_alt: setup.option_as_alt.into(),
        win32_input: false,
    };
    config.cwd = setup.cwd.filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
    config.env = setup
        .env
        .into_iter()
        .map(|variable| (OsString::from(variable.name), OsString::from(variable.value)))
        .collect();
    config.env_remove = setup.env_remove.into_iter().map(OsString::from).collect();
    config.app_version = setup.app_version;
    Ok(config)
}

impl Live {
    pub(crate) fn drain_events(&self) -> Vec<TerminalEvent> {
        self.session
            .drain_events()
            .into_iter()
            .map(TerminalEvent::from)
            .collect()
    }

    pub(crate) fn write_text(&self, text: &str) -> bool {
        self.session.write_text(text)
    }

    pub(crate) fn key(&self, event: &TerminalKeyEvent) -> bool {
        let Some(key) = Key::from_raw(event.key) else {
            tracing::debug!(key = event.key, "a key value libghostty-vt does not know");
            return false;
        };
        self.session.key(&KeyEvent {
            key,
            mods: Mods::from_bits(event.mods),
            consumed_mods: Mods::from_bits(event.consumed_mods),
            action: event.action.into(),
            text: event.text.clone(),
            unshifted: event.unshifted.and_then(char::from_u32),
            composing: event.composing,
            win32: event.win32.map(|win32| Win32Key {
                virtual_key: win32.virtual_key,
                scan_code: win32.scan_code,
                extended: win32.extended,
                unicode_char: win32.unicode_char,
            }),
        })
    }

    pub(crate) fn mouse(&self, event: TerminalMouseEvent, surface: TerminalSurface) -> bool {
        let event = MouseEvent {
            action: event.action.into(),
            button: event.button.map(MouseButton::from),
            mods: Mods::from_bits(event.mods),
            x_px: event.x_px,
            y_px: event.y_px,
        };
        self.session.mouse(&event, surface.into())
    }

    pub(crate) fn focus(&self, gained: bool) -> bool {
        self.session.focus(gained)
    }

    pub(crate) fn accept_clipboard_writes(&self, primary: bool) {
        self.session.accept_clipboard_writes(match primary {
            true => ClipboardTargets::StandardAndPrimary,
            false => ClipboardTargets::Standard,
        });
    }

    pub(crate) fn paste(&self, text: &str, allow_unsafe: bool) -> Result<(), CoreError> {
        self.session.paste(text, allow_unsafe).map_err(session_error)
    }

    pub(crate) fn resize(&self, size: TerminalSize) -> Result<(), CoreError> {
        self.session.resize(size.into()).map_err(session_error)
    }

    pub(crate) fn scroll(&self, target: TerminalScroll) -> Result<(), CoreError> {
        self.session.scroll(target.into()).map_err(session_error)
    }

    pub(crate) fn set_theme(&self, colors: &TerminalTheme) -> Result<(), CoreError> {
        self.session.set_theme(&theme(colors)?).map_err(session_error)
    }

    pub(crate) fn set_option_as_alt(&self, option_as_alt: TerminalOptionAsAlt) {
        self.session.set_key_options(KeyOptions {
            option_as_alt: option_as_alt.into(),
            ..self.session.key_options()
        });
    }

    pub(crate) fn mouse_tracking(&self) -> bool {
        self.session.mouse_tracking()
    }

    pub(crate) fn select(
        &self,
        start: TerminalCellPoint,
        end: TerminalCellPoint,
        rectangle: bool,
    ) -> Result<(), CoreError> {
        self.session
            .select(start.into(), end.into(), rectangle)
            .map_err(session_error)
    }

    pub(crate) fn begin_selection(&self, at: TerminalCellPoint) -> Result<(), CoreError> {
        self.session.begin_selection(at.into()).map_err(session_error)
    }

    pub(crate) fn extend_selection(&self, to: TerminalCellPoint, rectangle: bool) -> Result<bool, CoreError> {
        self.session
            .extend_selection(to.into(), rectangle)
            .map_err(session_error)
    }

    pub(crate) fn end_selection(&self) -> bool {
        self.session.end_selection()
    }

    pub(crate) fn select_word(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_word(at.into()).map_err(session_error)
    }

    pub(crate) fn select_line(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_line(at.into()).map_err(session_error)
    }

    pub(crate) fn select_all(&self) -> Result<bool, CoreError> {
        self.session.select_all().map_err(session_error)
    }

    pub(crate) fn select_last_output(&self) -> Result<bool, CoreError> {
        self.session.select_last_output().map_err(session_error)
    }

    pub(crate) fn has_prompt_marks(&self) -> bool {
        self.session.has_prompt_marks()
    }

    pub(crate) fn clear_selection(&self) {
        self.session.clear_selection();
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.session.has_selection()
    }

    pub(crate) fn selection_text(&self) -> Option<String> {
        self.session.selection_text()
    }

    pub(crate) async fn search(&self, needle: String) -> Result<TerminalSearchState, CoreError> {
        let session = self.session.clone();
        off_the_caller(move || {
            session
                .search(&needle)
                .map(TerminalSearchState::from)
                .map_err(session_error)
        })
        .await
    }

    pub(crate) fn search_state(&self) -> TerminalSearchState {
        let (state, pending) = self.session.search_progress();
        TerminalSearchState {
            pending,
            ..state.into()
        }
    }

    pub(crate) fn search_step(&self, older: bool) -> Result<Option<TerminalSearchMatch>, CoreError> {
        let direction = match older {
            true => SearchDirection::Older,
            false => SearchDirection::Newer,
        };
        self.session
            .search_step(direction)
            .map(|found| found.map(TerminalSearchMatch::from))
            .map_err(session_error)
    }

    pub(crate) fn clear_search(&self) {
        self.session.clear_search();
    }

    pub(crate) async fn text(&self, range: TerminalTextRange) -> Result<String, CoreError> {
        let session = self.session.clone();
        off_the_caller(move || Ok(session.text(range.into()))).await
    }

    pub(crate) fn clear(&self) {
        self.session.clear();
    }

    pub(crate) fn title(&self) -> String {
        self.session.title()
    }

    pub(crate) fn working_directory(&self) -> String {
        self.session.working_directory()
    }

    pub(crate) fn local_working_directory(&self) -> Option<String> {
        let folder = self.session.local_working_directory()?;
        folder.to_str().map(str::to_owned)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.session.pid().unwrap_or_default()
    }

    pub(crate) fn close(&self) {
        self.session.close();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    pub(crate) fn open_view(&self) -> u64 {
        match self.session.open_view() {
            Ok(view) => {
                let view = Box::into_raw(Box::new(TpTermView::new(TermView {
                    view,
                    frame: None,
                    announcement: String::new(),
                    model: TextModel::default(),
                    model_generation: None,
                })));
                view.expose_provenance() as u64
            }
            Err(error) => {
                tracing::debug!(code = error.code(), "no view of the terminal was opened");
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TerminalListener;

    pub(super) struct Calls(pub(super) Box<dyn Fn() + Send + Sync>);

    impl TerminalListener for Calls {
        fn events_pending(&self) {
            (self.0)();
        }
    }
}
