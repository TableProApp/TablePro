use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use secrecy::ExposeSecret;
use tablepro_process::{Program, ProgramError};
use tablepro_session::runtime::Tasks;
use tablepro_terminal::{
    CellPoint, CliClient, CliEngine, CliField, CliFlavour, CliGate, CliRefusal, CliRoute, CliTarget, CliTls, CliTool,
    CredentialError, CredentialRoot, Frame, Key, KeyAction, KeyEvent, KeyOptions, Mods, MouseAction, MouseButton,
    MouseEvent, OptionAsAlt, Rgb, ScrollTarget, SearchDirection, SearchMatch, SearchState, Session, SessionCommand,
    SessionConfig, SessionError, SessionEvent, SessionView, SurfaceSize, TermSize, TextRange, Theme, Win32Key,
    cli_gate as gate_of, cli_route as route_of, detect_flavour, plan_cli, sweep_stale,
};

use super::{
    TerminalCellPoint, TerminalCliClient, TerminalCliEngine, TerminalCliField, TerminalCliFlavour, TerminalCliGate,
    TerminalCliRoute, TerminalCliTarget, TerminalCliTls, TerminalColor, TerminalCommand, TerminalEvent,
    TerminalFailureInfo, TerminalKeyAction, TerminalKeyEvent, TerminalListener, TerminalMouseAction,
    TerminalMouseButton, TerminalMouseEvent, TerminalOptionAsAlt, TerminalRequest, TerminalScroll, TerminalSearchMatch,
    TerminalSearchState, TerminalSize, TerminalSurface, TerminalTextRange, TerminalTheme,
};
use crate::error::{CoreError, ErrorInfo};
use crate::library::SafeModeTag;
use crate::masking::off_the_caller;
use crate::terminal_abi::{
    TP_TERM_CURSOR_BLINKING, TP_TERM_CURSOR_IN_VIEWPORT, TP_TERM_CURSOR_PASSWORD_INPUT, TP_TERM_CURSOR_VISIBLE,
    TpTermCell, TpTermFrame, TpTermRow, TpTermView,
};

const PALETTE_LEN: usize = 16;

pub(crate) struct Live {
    session: Session,
    wake: Arc<Wake>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.wake.shut();
    }
}

pub(crate) async fn open(request: TerminalRequest, listener: Box<dyn TerminalListener>) -> Result<Live, CoreError> {
    let tasks = crate::runtime::tasks()?;
    off_the_caller(move || start(config(request)?, listener, tasks)).await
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
    Ok(Live { session, wake })
}

pub(crate) fn cli_gate(level: SafeModeTag) -> Result<TerminalCliGate, CoreError> {
    Ok(match gate_of(level.into()) {
        CliGate::Run => TerminalCliGate::Run,
        CliGate::Confirm { asks_for_proof } => TerminalCliGate::Confirm { asks_for_proof },
        CliGate::Refuse => TerminalCliGate::Refuse,
    })
}

pub(crate) fn cli_route(route: TerminalCliRoute) -> Result<(), CoreError> {
    route_of(route.into()).map_err(|refused| refusal(&refused))
}

pub(crate) async fn cli_flavour(tool_path: String) -> Result<TerminalCliFlavour, CoreError> {
    off_the_caller(move || {
        let program = Program::absolute(tool_path).map_err(|error| program_error(&error))?;
        Ok(detect_flavour(&program).into())
    })
    .await
}

pub(crate) async fn sweep_credentials(root: String, min_age_ms: u64) -> Result<u32, CoreError> {
    off_the_caller(move || {
        let root = PathBuf::from(root);
        if !root.is_absolute() {
            return Err(credential_error(&CredentialError::NotAbsolute { path: root }));
        }
        let removed = sweep_stale(&root, Duration::from_millis(min_age_ms));
        Ok(u32::try_from(removed).unwrap_or(u32::MAX))
    })
    .await
}

fn config(request: TerminalRequest) -> Result<SessionConfig, CoreError> {
    let TerminalRequest {
        command,
        size,
        scrollback_lines,
        theme: colors,
        option_as_alt,
        cwd,
        env,
        env_remove,
        app_version,
    } = request;
    let mut config = SessionConfig::new(SessionCommand::LoginShell, size.into());
    config.scrollback_lines = usize::try_from(scrollback_lines).unwrap_or(usize::MAX);
    config.theme = theme(&colors)?;
    config.key_options = KeyOptions {
        option_as_alt: option_as_alt.into(),
        win32_input: false,
    };
    config.cwd = cwd.filter(|cwd| !cwd.is_empty()).map(PathBuf::from);
    config.env = env
        .into_iter()
        .map(|variable| (OsString::from(variable.name), OsString::from(variable.value)))
        .collect();
    config.env_remove = env_remove.into_iter().map(OsString::from).collect();
    config.app_version = app_version;
    if let TerminalCommand::Cli {
        target,
        route,
        secret,
        tool_path,
        roots_file,
        credential_root,
    } = command
    {
        route_of(route.into()).map_err(|refused| refusal(&refused))?;
        let program = Program::absolute(tool_path).map_err(|error| program_error(&error))?;
        let flavour = match target.engine {
            TerminalCliEngine::MySql | TerminalCliEngine::MariaDb => detect_flavour(&program),
            _ => CliFlavour::Unidentified,
        };
        let root = CredentialRoot::acquire(Path::new(&credential_root)).map_err(|error| credential_error(&error))?;
        let credentials = root.session_dir().map_err(|error| credential_error(&error))?;
        let plan = plan_cli(
            &target.into(),
            secret.as_ref().map(|secret| secret.expose_secret()),
            &CliTool { program, flavour },
            given_path(roots_file).as_deref(),
            credentials.path(),
        )
        .map_err(|refused| refusal(&refused))?;
        config.apply_cli(&plan, credentials).map_err(session_error)?;
    }
    Ok(config)
}

// What the session's notify hands to the runtime, so the app's listener never runs on a session thread or under its
// lock (lib.rs, line 1). One call runs at a time, so shut() has one call to wait for.
struct Wake {
    listener: Box<dyn TerminalListener>,
    tasks: Tasks,
    gate: Mutex<Gate>,
    idle: Condvar,
}

#[derive(Default)]
struct Gate {
    shut: bool,
    // A task is queued or calling; a wake meanwhile sets `again` instead of starting a second one.
    running: bool,
    again: bool,
    calling: Option<ThreadId>,
}

impl Wake {
    fn schedule(self: &Arc<Self>) {
        {
            let mut gate = self.gate();
            if gate.shut {
                return;
            }
            if gate.running {
                gate.again = true;
                return;
            }
            gate.running = true;
        }
        let wake = Arc::clone(self);
        drop(self.tasks.spawn_task(async move { wake.call() }));
    }

    fn call(&self) {
        loop {
            {
                let mut gate = self.gate();
                gate.again = false;
                if gate.shut {
                    gate.running = false;
                    return;
                }
                gate.calling = Some(thread::current().id());
            }
            // UniFFI panics when the app's callback throws, which loses this wake and not the events.
            if catch_unwind(AssertUnwindSafe(|| self.listener.events_pending())).is_err() {
                tracing::warn!("the app's terminal listener failed, so it was not told about waiting events");
            }
            let mut gate = self.gate();
            gate.calling = None;
            self.idle.notify_all();
            if !gate.again || gate.shut {
                gate.running = false;
                return;
            }
        }
    }

    // Once this returns the listener is never called again. A call running on another thread is waited for; the
    // listener only schedules a drain, so that is short. A drop inside the listener's own call does not wait for itself.
    fn shut(&self) {
        let me = thread::current().id();
        let mut gate = self.gate();
        gate.shut = true;
        while gate.calling.is_some_and(|thread| thread != me) {
            gate = self.idle.wait(gate).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }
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

    pub(crate) fn select_word(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_word(at.into()).map_err(session_error)
    }

    pub(crate) fn select_line(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.session.select_line(at.into()).map_err(session_error)
    }

    pub(crate) fn select_all(&self) -> Result<bool, CoreError> {
        self.session.select_all().map_err(session_error)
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

    pub(crate) fn title(&self) -> String {
        self.session.title()
    }

    pub(crate) fn working_directory(&self) -> String {
        self.session.working_directory()
    }

    pub(crate) fn pid(&self) -> u32 {
        self.session.pid()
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

// The session's one view, with the frame header and the announcement the C side reads.
pub(crate) struct TermView {
    view: SessionView,
    frame: Option<TpTermFrame>,
    announcement: String,
}

impl TermView {
    pub(crate) fn fetch(&mut self) -> Option<&TpTermFrame> {
        let frame = match self.view.fetch() {
            Ok(frame) => frame,
            Err(error) => {
                tracing::debug!(code = error.code(), "a terminal frame could not be read");
                return None;
            }
        };
        self.frame = packed(frame);
        self.frame.as_ref()
    }

    pub(crate) fn announcement(&mut self) -> Option<&[u8]> {
        self.announcement = self.view.announcement()?;
        Some(self.announcement.as_bytes())
    }
}

// The header points into the view's own buffers, which FrameRow and FrameCell lay out as TpTermRow and TpTermCell do.
fn packed(frame: &Frame) -> Option<TpTermFrame> {
    let cursor = &frame.cursor;
    let flag = |set: bool, bit: u32| if set { bit } else { 0 };
    Some(TpTermFrame {
        generation: frame.generation,
        scrollbar_total: frame.scrollbar.total,
        scrollbar_offset: frame.scrollbar.offset,
        scrollbar_len: frame.scrollbar.len,
        foreground: frame.foreground,
        background: frame.background,
        screen: frame.screen,
        cols: u32::from(frame.cols),
        rows: u32::from(frame.rows),
        cursor_x: u32::from(cursor.x),
        cursor_y: u32::from(cursor.y),
        cursor_color: cursor.color,
        cursor_style: u32::from(cursor.style as u8),
        cursor_flags: flag(cursor.visible, TP_TERM_CURSOR_VISIBLE)
            | flag(cursor.blinking, TP_TERM_CURSOR_BLINKING)
            | flag(cursor.in_viewport, TP_TERM_CURSOR_IN_VIEWPORT)
            | flag(cursor.password_input, TP_TERM_CURSOR_PASSWORD_INPUT),
        full_redraw: u32::from(frame.full_redraw),
        row_count: u32::try_from(frame.row_data().len()).ok()?,
        cell_count: u32::try_from(frame.cells().len()).ok()?,
        text_len: u32::try_from(frame.text().len()).ok()?,
        row_data: frame.row_data().as_ptr().cast::<TpTermRow>(),
        cells: frame.cells().as_ptr().cast::<TpTermCell>(),
        text: frame.text().as_ptr(),
    })
}

fn theme(colors: &TerminalTheme) -> Result<Theme, CoreError> {
    if colors.palette.len() > PALETTE_LEN {
        return Err(CoreError::failed(
            "terminal.invalid_theme",
            format!("a palette holds {PALETTE_LEN} colors, not {}", colors.palette.len()),
        ));
    }
    let mut theme = Theme {
        foreground: colors.foreground.into(),
        background: colors.background.into(),
        cursor: colors.cursor.map(Rgb::from),
        ..Theme::default()
    };
    for (slot, color) in theme.palette.iter_mut().zip(&colors.palette) {
        *slot = (*color).into();
    }
    Ok(theme)
}

fn given_path(path: Option<String>) -> Option<PathBuf> {
    path.filter(|path| !path.is_empty()).map(PathBuf::from)
}

fn failure(codes: &[&str], message: String, path: Option<&Path>, detail: TerminalFailureInfo) -> CoreError {
    let info = ErrorInfo {
        path: path.map(|path| path.to_string_lossy().into_owned()),
        terminal: (detail != TerminalFailureInfo::default()).then_some(detail),
        ..ErrorInfo::plain(codes, message)
    };
    CoreError::Failed { info: Box::new(info) }
}

fn session_error(error: SessionError) -> CoreError {
    let mut codes = vec![error.code()];
    codes.extend(error.cause_code());
    let limit_bytes = match &error {
        SessionError::PasteTooLarge { limit, .. } | SessionError::InputFull { limit, .. } => {
            Some(u64::try_from(*limit).unwrap_or(u64::MAX))
        }
        _ => None,
    };
    let path = match &error {
        SessionError::NoShell(error) => program_path(error),
        SessionError::CredentialsFailed(error) => credential_path(error),
        _ => None,
    };
    let detail = TerminalFailureInfo {
        limit_bytes,
        ..TerminalFailureInfo::default()
    };
    failure(&codes, error.to_string(), path, detail)
}

fn refusal(refusal: &CliRefusal) -> CoreError {
    let mut detail = TerminalFailureInfo::default();
    let mut path = None;
    match refusal {
        CliRefusal::ControlCharacter { field }
        | CliRefusal::MissingField { field }
        | CliRefusal::NotAbsolute { field } => {
            detail.field = Some((*field).into());
        }
        CliRefusal::MissingFile { path: file } => path = Some(file.as_path()),
        CliRefusal::TlsModeUnsupported { client, .. } | CliRefusal::ServerNameUnsupported { client } => {
            detail.client = Some((*client).into());
        }
        CliRefusal::RouteUnsupported { .. } | CliRefusal::TrustRootsMissing { .. } => {}
    }
    failure(&[refusal.code()], refusal.to_string(), path, detail)
}

fn program_error(error: &ProgramError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        program_path(error),
        TerminalFailureInfo::default(),
    )
}

fn credential_error(error: &CredentialError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        credential_path(error),
        TerminalFailureInfo::default(),
    )
}

fn program_path(error: &ProgramError) -> Option<&Path> {
    match error {
        ProgramError::NotAbsolute { path } | ProgramError::NotExecutable { path } => Some(path),
        ProgramError::NotFound(_) => None,
    }
}

fn credential_path(error: &CredentialError) -> Option<&Path> {
    match error {
        CredentialError::NotAbsolute { path }
        | CredentialError::NotADirectory { path }
        | CredentialError::OtherOwner { path }
        | CredentialError::OpenToOthers { path }
        | CredentialError::Io { path, .. } => Some(path),
        CredentialError::InvalidName { .. } => None,
    }
}

impl From<SessionEvent> for TerminalEvent {
    fn from(event: SessionEvent) -> Self {
        match event {
            SessionEvent::Redraw => Self::Redraw,
            SessionEvent::TitleChanged { title } => Self::TitleChanged { title },
            SessionEvent::WorkingDirectory { uri } => Self::WorkingDirectory { uri },
            SessionEvent::Bell => Self::Bell,
            SessionEvent::Exited { code, signal } => Self::Exited {
                exit_code: code,
                exit_signal: signal,
            },
        }
    }
}

impl From<TerminalSize> for TermSize {
    fn from(size: TerminalSize) -> Self {
        Self {
            cols: size.cols,
            rows: size.rows,
            cell_width_px: size.cell_width_px,
            cell_height_px: size.cell_height_px,
        }
    }
}

impl From<TerminalColor> for Rgb {
    fn from(color: TerminalColor) -> Self {
        Self::new(color.red, color.green, color.blue)
    }
}

impl From<TerminalOptionAsAlt> for OptionAsAlt {
    fn from(option: TerminalOptionAsAlt) -> Self {
        match option {
            TerminalOptionAsAlt::Off => Self::None,
            TerminalOptionAsAlt::Left => Self::Left,
            TerminalOptionAsAlt::Right => Self::Right,
            TerminalOptionAsAlt::Both => Self::Both,
        }
    }
}

impl From<TerminalKeyAction> for KeyAction {
    fn from(action: TerminalKeyAction) -> Self {
        match action {
            TerminalKeyAction::Press => Self::Press,
            TerminalKeyAction::Repeat => Self::Repeat,
            TerminalKeyAction::Release => Self::Release,
        }
    }
}

impl From<TerminalMouseAction> for MouseAction {
    fn from(action: TerminalMouseAction) -> Self {
        match action {
            TerminalMouseAction::Press => Self::Press,
            TerminalMouseAction::Release => Self::Release,
            TerminalMouseAction::Motion => Self::Motion,
        }
    }
}

impl From<TerminalMouseButton> for MouseButton {
    fn from(button: TerminalMouseButton) -> Self {
        match button {
            TerminalMouseButton::Left => Self::Left,
            TerminalMouseButton::Right => Self::Right,
            TerminalMouseButton::Middle => Self::Middle,
            TerminalMouseButton::Four => Self::Four,
            TerminalMouseButton::Five => Self::Five,
            TerminalMouseButton::Six => Self::Six,
            TerminalMouseButton::Seven => Self::Seven,
            TerminalMouseButton::Eight => Self::Eight,
            TerminalMouseButton::Nine => Self::Nine,
            TerminalMouseButton::Ten => Self::Ten,
            TerminalMouseButton::Eleven => Self::Eleven,
        }
    }
}

impl From<TerminalSurface> for SurfaceSize {
    fn from(surface: TerminalSurface) -> Self {
        Self {
            width_px: surface.width_px,
            height_px: surface.height_px,
            cell_width_px: surface.cell_width_px,
            cell_height_px: surface.cell_height_px,
            padding_top_px: surface.padding_top_px,
            padding_bottom_px: surface.padding_bottom_px,
            padding_left_px: surface.padding_left_px,
            padding_right_px: surface.padding_right_px,
        }
    }
}

impl From<TerminalScroll> for ScrollTarget {
    fn from(target: TerminalScroll) -> Self {
        match target {
            TerminalScroll::Top => Self::Top,
            TerminalScroll::Bottom => Self::Bottom,
            TerminalScroll::Delta { rows } => Self::Delta(rows),
            TerminalScroll::Row { index } => Self::Row(index),
            TerminalScroll::Prompt { count } => Self::Prompt(count),
        }
    }
}

impl From<TerminalCellPoint> for CellPoint {
    fn from(point: TerminalCellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

impl From<CellPoint> for TerminalCellPoint {
    fn from(point: CellPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

impl From<SearchState> for TerminalSearchState {
    fn from(state: SearchState) -> Self {
        Self {
            total: count(state.total),
            selected: state.selected.map(count),
        }
    }
}

impl From<SearchMatch> for TerminalSearchMatch {
    fn from(found: SearchMatch) -> Self {
        Self {
            index: count(found.index),
            total: count(found.total),
            start: found.start.map(TerminalCellPoint::from),
            end: found.end.map(TerminalCellPoint::from),
        }
    }
}

impl From<TerminalTextRange> for TextRange {
    fn from(range: TerminalTextRange) -> Self {
        match range {
            TerminalTextRange::Viewport => Self::Viewport,
            TerminalTextRange::Scrollback => Self::Scrollback,
            TerminalTextRange::Selection => Self::Selection,
        }
    }
}

impl From<TerminalCliTarget> for CliTarget {
    fn from(target: TerminalCliTarget) -> Self {
        Self {
            engine: target.engine.into(),
            host: target.host,
            port: target.port,
            database: target.database,
            user: target.user,
            tls: target.tls.into(),
            redis_database: target.redis_database,
        }
    }
}

impl From<TerminalCliTls> for CliTls {
    fn from(tls: TerminalCliTls) -> Self {
        Self {
            mode: tls.mode.into(),
            ca_file: given_path(tls.ca_file),
            client_cert: given_path(tls.client_cert),
            client_key: given_path(tls.client_key),
            server_name: tls.server_name.filter(|name| !name.is_empty()),
        }
    }
}

impl From<TerminalCliEngine> for CliEngine {
    fn from(engine: TerminalCliEngine) -> Self {
        match engine {
            TerminalCliEngine::Postgres => Self::Postgres,
            TerminalCliEngine::MySql => Self::MySql,
            TerminalCliEngine::MariaDb => Self::MariaDb,
            TerminalCliEngine::Sqlite => Self::Sqlite,
            TerminalCliEngine::Redis => Self::Redis,
        }
    }
}

impl From<TerminalCliRoute> for CliRoute {
    fn from(route: TerminalCliRoute) -> Self {
        match route {
            TerminalCliRoute::Direct => Self::Direct,
            TerminalCliRoute::SshTunnel => Self::SshTunnel,
            TerminalCliRoute::Socks => Self::Socks,
            TerminalCliRoute::CloudSql => Self::CloudSql,
            TerminalCliRoute::Cloudflare => Self::Cloudflare,
            TerminalCliRoute::TunnelCommand => Self::TunnelCommand,
            TerminalCliRoute::RemoteFile => Self::RemoteFile,
        }
    }
}

impl From<CliFlavour> for TerminalCliFlavour {
    fn from(flavour: CliFlavour) -> Self {
        match flavour {
            CliFlavour::MySql => Self::MySql,
            CliFlavour::MariaDb => Self::MariaDb,
            CliFlavour::Unidentified => Self::Unidentified,
        }
    }
}

impl From<CliField> for TerminalCliField {
    fn from(field: CliField) -> Self {
        match field {
            CliField::Host => Self::Host,
            CliField::User => Self::User,
            CliField::Database => Self::Database,
            CliField::Password => Self::Password,
            CliField::ServerName => Self::ServerName,
            CliField::CaFile => Self::CaFile,
            CliField::ClientCert => Self::ClientCert,
            CliField::ClientKey => Self::ClientKey,
            CliField::RootsFile => Self::RootsFile,
            CliField::CredentialDir => Self::CredentialDir,
        }
    }
}

impl From<CliClient> for TerminalCliClient {
    fn from(client: CliClient) -> Self {
        match client {
            CliClient::Psql => Self::Psql,
            CliClient::MySql => Self::MySql,
            CliClient::MariaDb => Self::MariaDb,
            CliClient::MySqlUnidentified => Self::MySqlUnidentified,
            CliClient::RedisCli => Self::RedisCli,
            CliClient::Sqlite3 => Self::Sqlite3,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{OnceLock, Weak, mpsc};

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    struct Calls(Box<dyn Fn() + Send + Sync>);

    impl TerminalListener for Calls {
        fn events_pending(&self) {
            (self.0)();
        }
    }

    fn wake(listener: impl Fn() + Send + Sync + 'static) -> Arc<Wake> {
        Arc::new(Wake {
            listener: Box::new(Calls(Box::new(listener))),
            tasks: crate::runtime::tasks().unwrap(),
            gate: Mutex::new(Gate::default()),
            idle: Condvar::new(),
        })
    }

    #[test]
    fn a_shut_wake_never_reaches_the_listener() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let wake = wake(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });

        wake.call();
        wake.shut();
        wake.call();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_waits_for_a_call_running_on_another_thread() {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (entered, released) = (Mutex::new(entered), Mutex::new(released));
        let wake = wake(move || {
            entered.lock().unwrap().send(()).unwrap();
            released.lock().unwrap().recv().unwrap();
        });
        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.call()
        });
        has_entered.recv_timeout(WAIT).unwrap();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();

        assert!(waited);
        shutting.join().unwrap();
        calling.join().unwrap();
    }

    #[test]
    fn a_drop_inside_the_listener_does_not_wait_for_itself() {
        let slot = Arc::new(OnceLock::<Weak<Wake>>::new());
        let inside = Arc::clone(&slot);
        let wake = wake(move || {
            if let Some(wake) = inside.get().and_then(Weak::upgrade) {
                wake.shut();
            }
        });
        slot.set(Arc::downgrade(&wake)).unwrap();
        let (done, finished) = mpsc::channel();

        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || {
                wake.call();
                done.send(()).unwrap();
            }
        });

        finished.recv_timeout(WAIT).unwrap();
        calling.join().unwrap();
        assert!(wake.gate().shut);
    }

    // A listener whose first call holds until released, counting its calls and how many ran at once.
    struct Held {
        calls: AtomicUsize,
        running: AtomicUsize,
        most: AtomicUsize,
        entered: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    fn held() -> (Arc<Wake>, Arc<Held>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let held = Arc::new(Held {
            calls: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
            entered: Mutex::new(entered),
            release: Mutex::new(released),
        });
        let seen = Arc::clone(&held);
        let wake = wake(move || {
            let now = seen.running.fetch_add(1, Ordering::SeqCst) + 1;
            seen.most.fetch_max(now, Ordering::SeqCst);
            if seen.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                seen.entered.lock().unwrap().send(()).unwrap();
                seen.release.lock().unwrap().recv().unwrap();
            }
            seen.running.fetch_sub(1, Ordering::SeqCst);
        });
        (wake, held, has_entered, release)
    }

    fn settle(held: &Held, calls: usize) {
        let deadline = std::time::Instant::now() + WAIT;
        while held.calls.load(Ordering::SeqCst) < calls && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn a_wake_during_a_call_runs_the_listener_once_after_it_and_never_beside_it() {
        let (wake, held, has_entered, release) = held();

        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();
        wake.schedule();
        thread::sleep(Duration::from_millis(100));
        let during = held.calls.load(Ordering::SeqCst);
        release.send(()).unwrap();
        settle(&held, 2);

        assert_eq!(during, 1);
        assert_eq!(held.calls.load(Ordering::SeqCst), 2);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_with_a_wake_waiting_behind_a_call_returns_only_after_it_and_runs_no_more() {
        let (wake, held, has_entered, release) = held();
        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();
        shutting.join().unwrap();
        let running_after_shut = held.running.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));

        assert!(waited);
        assert_eq!(running_after_shut, 0);
        assert_eq!(held.calls.load(Ordering::SeqCst), 1);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }
}
