// The terminal engine for an app (core ADR 0132): UniFFI carries control, terminal_abi.rs the frames. Every item is
// exported on every target and with the `terminal` feature off, where each call answers terminal.unavailable.

mod app_shell;
mod client;
#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows)))]
mod live;
#[cfg(not(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows))))]
mod off;
#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows)))]
mod relay;
#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows)))]
mod remote;
mod ssh_shell;
// Two attributes, since clippy lets a test unwrap only under a bare cfg(test).
#[cfg(test)]
#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux")))]
mod tests;

#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows)))]
use live as engine;
#[cfg(not(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows))))]
use off as engine;

use std::fmt;
use std::sync::Arc;

use secrecy::SecretString;

pub use app_shell::{TerminalAppShell, TerminalAppShellDevice, TerminalAppShellOpen};
pub use client::{TerminalCliOffer, TerminalCliOpen, TerminalCliScript};
pub(crate) use engine::TermView;
pub use ssh_shell::{TerminalSshShellOffer, TerminalSshShellOpen};

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::library::{SafeModeTag, TlsModeTag};

// Told that events are waiting, on a runtime thread and never after the session is dropped. It only schedules a
// drain_events on the app's own thread. A wake can come before open_terminal returns, so the app drains once then.
#[uniffi::export(callback_interface)]
pub trait TerminalListener: Send + Sync {
    fn events_pending(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalTheme {
    pub foreground: TerminalColor,
    pub background: TerminalColor,
    // None draws the cursor in the foreground color.
    pub cursor: Option<TerminalColor>,
    // ANSI colors 0 to 15, at most 16; the library's default fills the rest.
    pub palette: Vec<TerminalColor>,
}

// Which Option key sends Alt instead of the character the layout gives. Only the macOS build reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalOptionAsAlt {
    Off,
    Left,
    Right,
    Both,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalEnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Debug, uniffi::Record)]
pub struct TerminalRequest {
    pub command: TerminalCommand,
    pub size: TerminalSize,
    pub scrollback_lines: u32,
    pub theme: TerminalTheme,
    pub option_as_alt: TerminalOptionAsAlt,
    // The home folder when None.
    pub cwd: Option<String>,
    // Set after the terminal's own variables, then `env_remove` is applied.
    pub env: Vec<TerminalEnvVar>,
    pub env_remove: Vec<String>,
    pub app_version: String,
}

#[derive(Debug, uniffi::Enum)]
#[expect(
    clippy::large_enum_variant,
    reason = "a UniFFI enum cannot box a variant's fields, and a request is built once per terminal"
)]
pub enum TerminalCommand {
    // The account's shell, as a login shell where the platform has one.
    LoginShell,
    // A saved connection's own client. The secret goes into a credential file or the child's environment, never argv.
    Cli {
        target: TerminalCliTarget,
        route: TerminalCliRoute,
        secret: Option<SecretString>,
        // Absolute, as locate_tool found it.
        tool_path: String,
        // The platform's trusted roots as PEM, for a verifying TLS mode with no CA file of its own.
        roots_file: Option<String>,
        // An absolute folder only this account can open, which holds one folder per running client.
        credential_root: String,
        // None opens the client's prompt.
        script: Option<TerminalCliScript>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliEngine {
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
    Redis,
    MongoDb,
    ClickHouse,
    SqlServer,
    // No core driver serves Oracle, so only an app with its own builds this target.
    Oracle,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliTarget {
    pub engine: TerminalCliEngine,
    pub host: String,
    pub port: u16,
    // The database's name, or for SQLite the file's absolute path.
    pub database: String,
    pub user: String,
    pub tls: TerminalCliTls,
    pub redis_database: Option<u32>,
    // The port of the app's own relay on 127.0.0.1 the client dials in place of host and port, which still name the
    // server.
    #[uniffi(default = None)]
    pub relay_port: Option<u16>,
    #[uniffi(default = None)]
    pub mongo: Option<TerminalCliMongo>,
    #[uniffi(default = None)]
    pub oracle: Option<TerminalCliOracle>,
}

// What a MongoDB connection names beyond its host. A blank name counts as none.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliMongo {
    pub auth_database: Option<String>,
    // The host names a DNS seed list, which the client resolves to the servers.
    pub seed_list: bool,
    pub replica_set: Option<String>,
    // Members after the host, each a seed the client finds the set from.
    pub more_hosts: Vec<TerminalCliHost>,
    // URI options the connection adds, such as readPreference. The plan leaves out any mongosh has no use for.
    #[uniffi(default = [])]
    pub options: Vec<TerminalCliMongoOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliMongoOption {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliHost {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliOracle {
    // The database names a SID, not a service.
    pub sid: bool,
    pub role: TerminalCliOracleRole,
    pub encryption: TerminalCliOracleEncryption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliOracleRole {
    Normal,
    SysDba,
    SysOper,
}

// Oracle's native network encryption and checksum level, as SQLNET.ENCRYPTION_CLIENT spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliOracleEncryption {
    Rejected,
    Accepted,
    Requested,
    Required,
}

// An empty path counts as none.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliTls {
    pub mode: TlsModeTag,
    pub ca_file: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
    pub server_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliRoute {
    Direct,
    SshTunnel,
    Socks,
    CloudSql,
    Cloudflare,
    TunnelCommand,
    RemoteFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliGate {
    Run,
    Confirm { asks_for_proof: bool },
    Refuse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliFlavour {
    MySql,
    MariaDb,
    // The sqlcmd built on Go from version 1.9 on.
    GoSqlcmd,
    // The ODBC sqlcmd from version 18 on.
    OdbcSqlcmd,
    Unidentified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliField {
    Host,
    User,
    Database,
    Password,
    ServerName,
    CaFile,
    ClientCert,
    ClientKey,
    RootsFile,
    CredentialDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalCliClient {
    Psql,
    MySql,
    MariaDb,
    // A mysql-family client whose `--version` named neither family.
    MySqlUnidentified,
    RedisCli,
    Sqlite3,
    Mongosh,
    ClickHouseClient,
    Sqlcmd,
    // An ODBC sqlcmd before 18, a Go one before 1.9, or one that named no version.
    SqlcmdUnidentified,
    Sqlplus,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct TerminalFailureInfo {
    pub field: Option<TerminalCliField>,
    pub client: Option<TerminalCliClient>,
    // The byte limit of `terminal.paste_too_large` or `terminal.input_full`.
    pub limit_bytes: Option<u64>,
    // The mode `cli.tls_mode_unsupported` or `cli.trust_roots_missing` is about.
    #[uniffi(default = None)]
    pub tls_mode: Option<TlsModeTag>,
}

// No field shares its variant's name, which C# forbids.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalEvent {
    // Fetch a frame. At most one waits in the queue.
    Redraw,
    TitleChanged {
        title: String,
    },
    // The raw OSC 7 URI, or the bare path OSC 9 and OSC 1337 send.
    WorkingDirectory {
        uri: String,
    },
    Bell,
    // OSC 52 or OSC 1337 Copy, accepted while the view had focus (core ADR 0139). `primary` names the primary or
    // selection target rather than the clipboard. Only the newest for each target waits in the queue.
    ClipboardWrite {
        text: String,
        primary: bool,
    },
    // OSC 9 or OSC 777, within the terminal's rate limit. `title` is empty when the program sent none.
    Notification {
        title: String,
        body: String,
    },
    // Always the last event, and sent once.
    Exited {
        exit_code: Option<i32>,
        exit_signal: Option<i32>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalKeyAction {
    Press,
    Repeat,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalWin32Key {
    pub virtual_key: u16,
    pub scan_code: u16,
    pub extended: bool,
    pub unicode_char: Option<u16>,
}

// `key` is a GhosttyKey value, the W3C UI Events `code` set. Modifier bits are tablepro_terminal::Mods: 1 Shift,
// 2 Ctrl, 4 Alt, 8 Super, 16 Caps Lock, 32 Num Lock, then 64, 128, 256 and 512 for the right-hand Shift, Ctrl, Alt
// and Super.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalKeyEvent {
    pub key: u32,
    pub mods: u16,
    // The modifiers the layout used up to produce `text`, such as Shift for "A".
    pub consumed_mods: u16,
    pub action: TerminalKeyAction,
    pub text: Option<String>,
    // A Unicode scalar value.
    pub unshifted: Option<u32>,
    pub composing: bool,
    pub win32: Option<TerminalWin32Key>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalMouseAction {
    Press,
    Release,
    Motion,
}

// Four to Seven are the wheel: up, down, left, right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalMouseButton {
    Left,
    Right,
    Middle,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Eleven,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct TerminalMouseEvent {
    pub action: TerminalMouseAction,
    // None for motion with no button held.
    pub button: Option<TerminalMouseButton>,
    pub mods: u16,
    pub x_px: f32,
    pub y_px: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSurface {
    pub width_px: u32,
    pub height_px: u32,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
    pub padding_top_px: u32,
    pub padding_bottom_px: u32,
    pub padding_left_px: u32,
    pub padding_right_px: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalScroll {
    Top,
    Bottom,
    Delta { rows: i32 },
    Row { index: u64 },
    // To the nth prompt up (negative) or down.
    Prompt { count: i32 },
}

// Column x and row y from the top of the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCellPoint {
    pub x: u16,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSearchState {
    pub total: u64,
    // 0 is the newest match, the one nearest the bottom.
    pub selected: Option<u64>,
    // Part of the scrollback is still unread, as after a resize restarts the search, so the count can grow with no new
    // output: ask again.
    #[uniffi(default = false)]
    pub pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSearchMatch {
    pub index: u64,
    pub total: u64,
    // None when that end lies outside the viewport.
    pub start: Option<TerminalCellPoint>,
    pub end: Option<TerminalCellPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalTextRange {
    // One line per screen row.
    Viewport,
    // Scrollback and the screen, wrapped lines joined.
    Scrollback,
    // The text a copy puts on the clipboard.
    Selection,
}

// Starts the program and returns at once; output arrives through the listener. Dropping the session closes it.
// `cancel` stops the open before its program starts, as a dropped call does, the client's `--version` probe included;
// a cancel after the spawn's last check returns the started terminal (core ADR 0133).
#[uniffi::export]
pub async fn open_terminal(
    request: TerminalRequest,
    listener: Box<dyn TerminalListener>,
    cancel: Option<Arc<CancelToken>>,
) -> Result<Arc<TerminalSession>, CoreError> {
    let tasks = crate::runtime::tasks()?;
    client::until_dropped(&tasks, token(cancel), move |abandoned| async move {
        let live = engine::open(request, listener, abandoned).await?;
        Ok(Arc::new(TerminalSession { live }))
    })
    .await
}

// A client can write anything, so Safe Mode gates it as one write.
#[uniffi::export]
pub fn terminal_cli_gate(level: SafeModeTag) -> Result<TerminalCliGate, CoreError> {
    engine::cli_gate(level)
}

// A direct route without a relay, or a tunnel or proxy through the relay the app holds for it on 127.0.0.1; a remote
// file never.
#[uniffi::export]
pub fn terminal_cli_route(route: TerminalCliRoute, relayed: bool) -> Result<(), CoreError> {
    engine::cli_route(route, relayed)
}

// What the client's plan refuses from the target alone, before a secret, a tool or a file: the check an offer makes
// for each client name, with the flavour that name is taken for until its `--version` says otherwise. It reads no file,
// so a menu can ask it.
#[uniffi::export]
pub fn terminal_cli_check(target: TerminalCliTarget, flavour: TerminalCliFlavour) -> Result<(), CoreError> {
    engine::cli_check(target, flavour)
}

// Whether the engine's client takes a script to run as a file.
#[uniffi::export]
pub fn terminal_cli_runs_files(engine: TerminalCliEngine) -> Result<bool, CoreError> {
    engine::cli_runs_files(engine)
}

// Asks the tool its version, up to 3 s.
#[uniffi::export]
pub async fn terminal_cli_flavour(tool_path: String) -> Result<TerminalCliFlavour, CoreError> {
    engine::cli_flavour(tool_path).await
}

// Removes the credential folders a stopped app left under `root`; one younger than `min_age_ms` may still be starting.
#[uniffi::export]
pub async fn terminal_sweep_credentials(root: String, min_age_ms: u64) -> Result<u32, CoreError> {
    engine::sweep_credentials(root, min_age_ms).await
}

#[derive(uniffi::Object)]
pub struct TerminalSession {
    live: engine::Live,
}

// Every call returns at once. search and text run off the caller, under the terminal lock, as long as the scrollback
// takes.
#[uniffi::export]
impl TerminalSession {
    // Every event since the last drain, which also acknowledges the wake.
    pub fn drain_events(&self) -> Vec<TerminalEvent> {
        self.live.drain_events()
    }

    // Text an input method committed, sent as it is. False once the session is closed.
    pub fn write_text(&self, text: String) -> bool {
        self.live.write_text(&text)
    }

    // True when the key produced bytes for the program; false for a key value the library does not know.
    pub fn key(&self, event: TerminalKeyEvent) -> bool {
        self.live.key(&event)
    }

    // True when the program tracks the mouse and the event produced bytes for it.
    pub fn mouse(&self, event: TerminalMouseEvent, surface: TerminalSurface) -> bool {
        self.live.mouse(event, surface)
    }

    // True when the program asked for focus reports and one was sent. A clipboard write needs the focus.
    pub fn focus(&self, gained: bool) -> bool {
        self.live.focus(gained)
    }

    // Call once when the app puts ClipboardWrite on the system clipboard, `primary` too when it has a primary selection.
    // Until then a program's write is refused as unsupported and raises no event.
    pub fn accept_clipboard_writes(&self, primary: bool) {
        self.live.accept_clipboard_writes(primary);
    }

    // `allow_unsafe` is the user's yes to terminal.paste_unsafe. terminal.paste_too_large and terminal.input_full
    // carry their limit.
    pub fn paste(&self, text: String, allow_unsafe: bool) -> Result<(), CoreError> {
        self.live.paste(&text, allow_unsafe)
    }

    pub fn resize(&self, size: TerminalSize) -> Result<(), CoreError> {
        self.live.resize(size)
    }

    pub fn scroll(&self, target: TerminalScroll) -> Result<(), CoreError> {
        self.live.scroll(target)
    }

    pub fn set_theme(&self, theme: TerminalTheme) -> Result<(), CoreError> {
        self.live.set_theme(&theme)
    }

    pub fn set_option_as_alt(&self, option_as_alt: TerminalOptionAsAlt) {
        self.live.set_option_as_alt(option_as_alt);
    }

    // When true, a click or drag goes to mouse() instead of selecting text.
    pub fn mouse_tracking(&self) -> bool {
        self.live.mouse_tracking()
    }

    pub fn select(&self, start: TerminalCellPoint, end: TerminalCellPoint, rectangle: bool) -> Result<(), CoreError> {
        self.live.select(start, end, rectangle)
    }

    // A drag starts on a cell: the selection goes, and extend_selection runs from that cell's content while the
    // viewport scrolls, output arrives or the drag scrolls past an edge.
    pub fn begin_selection(&self, at: TerminalCellPoint) -> Result<(), CoreError> {
        self.live.begin_selection(at)
    }

    // False with no drag under way. A first cell that left the scrollback, or one on the screen a program has since
    // left, ends the drag and clears the selection.
    pub fn extend_selection(&self, to: TerminalCellPoint, rectangle: bool) -> Result<bool, CoreError> {
        self.live.extend_selection(to, rectangle)
    }

    // The selection stays as the drag left it, unless its first cell left the scrollback since the last extend: false
    // then, and the selection is cleared. Any other select call ends a drag too.
    pub fn end_selection(&self) -> bool {
        self.live.end_selection()
    }

    // False when no word or line is under the point.
    pub fn select_word(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.live.select_word(at)
    }

    pub fn select_line(&self, at: TerminalCellPoint) -> Result<bool, CoreError> {
        self.live.select_line(at)
    }

    pub fn select_all(&self) -> Result<bool, CoreError> {
        self.live.select_all()
    }

    // The running command's output so far, or at a prompt the output above it. False with no OSC 133 marks or on the
    // alternate screen; false with nothing left selected when no command has run or the last one printed nothing.
    pub fn select_last_output(&self) -> Result<bool, CoreError> {
        self.live.select_last_output()
    }

    // The shell marks its prompts and the primary screen shows, so prompt jumps and select_last_output can act.
    pub fn has_prompt_marks(&self) -> bool {
        self.live.has_prompt_marks()
    }

    pub fn clear_selection(&self) {
        self.live.clear_selection();
    }

    pub fn has_selection(&self) -> bool {
        self.live.has_selection()
    }

    pub fn selection_text(&self) -> Option<String> {
        self.live.selection_text()
    }

    pub async fn search(&self, needle: String) -> Result<TerminalSearchState, CoreError> {
        self.live.search(needle).await
    }

    // The match count and the current match without stepping, as of the last feed: the view's last fetch, a search or
    // a step. Each fetch feeds the search, reading a bounded part of a scrollback it has not caught up with.
    pub fn search_state(&self) -> TerminalSearchState {
        self.live.search_state()
    }

    // `older` moves up into history, the way a search from the prompt starts.
    pub fn search_step(&self, older: bool) -> Result<Option<TerminalSearchMatch>, CoreError> {
        self.live.search_step(older)
    }

    pub fn clear_search(&self) {
        self.live.clear_search();
    }

    pub async fn text(&self, range: TerminalTextRange) -> Result<String, CoreError> {
        self.live.text(range).await
    }

    // Erases the scrollback and every row but the cursor's, which moves to the top; the program is sent nothing. The
    // alternate screen is left to its program.
    pub fn clear(&self) {
        self.live.clear();
    }

    pub fn title(&self) -> String {
        self.live.title()
    }

    pub fn working_directory(&self) -> String {
        self.live.working_directory()
    }

    // The folder a new shell opened from this one may start in: an OSC 7 file URL on this machine naming a folder
    // that exists now (core ADR 0139). None otherwise, and for a path that is not UTF-8.
    pub fn local_working_directory(&self) -> Option<String> {
        self.live.local_working_directory()
    }

    // 0 for a shell on another machine.
    pub fn pid(&self) -> u32 {
        self.live.pid()
    }

    // Waits until an SSH shell ended, and tells whether its connection took it: the session was closed, or its SSH
    // session ended. False when the shell exited by itself, and at once for any other program.
    pub async fn connection_lost(&self) -> bool {
        self.live.connection_lost().await
    }

    // Input stops, the program gets a hangup and, after a grace, a kill; Exited still arrives.
    pub fn close(&self) {
        self.live.close();
    }

    pub fn is_closed(&self) -> bool {
        self.live.is_closed()
    }

    // An address for tablepro_terminal_view_fetch, freed with tablepro_terminal_view_free; 0 while another view of
    // this session is open. A view goes on showing the last screen after the session closes.
    pub fn open_view(&self) -> u64 {
        self.live.open_view()
    }
}

impl fmt::Debug for TerminalSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("TerminalSession").finish_non_exhaustive()
    }
}

// A variable can carry a secret, so only its name is printed.
impl fmt::Debug for TerminalEnvVar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TerminalEnvVar")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[cfg_attr(
    all(windows, feature = "terminal"),
    expect(dead_code, reason = "the tests that use it with the terminal run on Unix")
)]
fn sample_request(command: TerminalCommand) -> TerminalRequest {
    let color = |level: u8| TerminalColor {
        red: level,
        green: level,
        blue: level,
    };
    TerminalRequest {
        command,
        size: TerminalSize {
            cols: 80,
            rows: 24,
            cell_width_px: 8,
            cell_height_px: 16,
        },
        scrollback_lines: 1000,
        theme: TerminalTheme {
            foreground: color(255),
            background: color(0),
            cursor: None,
            palette: Vec::new(),
        },
        option_as_alt: TerminalOptionAsAlt::Off,
        cwd: None,
        env: Vec::new(),
        env_remove: Vec::new(),
        app_version: String::new(),
    }
}

#[cfg(test)]
#[cfg_attr(
    all(windows, feature = "terminal"),
    expect(dead_code, reason = "the tests that use it with the terminal run on Unix")
)]
fn sample_open(tool_path: &str, credential_root: &str, confirmed: bool) -> TerminalCliOpen {
    let request = sample_request(TerminalCommand::LoginShell);
    TerminalCliOpen {
        size: request.size,
        scrollback_lines: request.scrollback_lines,
        theme: request.theme,
        option_as_alt: request.option_as_alt,
        cwd: request.cwd,
        env: request.env,
        env_remove: request.env_remove,
        app_version: request.app_version,
        tool_path: tool_path.into(),
        credential_root: credential_root.into(),
        confirmed,
        script: None,
    }
}

#[cfg(test)]
#[cfg_attr(
    all(windows, feature = "terminal"),
    expect(dead_code, reason = "the tests that use it with the terminal run on Unix")
)]
fn sample_ssh_shell(confirmed: bool) -> TerminalSshShellOpen {
    let request = sample_request(TerminalCommand::LoginShell);
    TerminalSshShellOpen {
        size: request.size,
        scrollback_lines: request.scrollback_lines,
        theme: request.theme,
        option_as_alt: request.option_as_alt,
        confirmed,
    }
}
