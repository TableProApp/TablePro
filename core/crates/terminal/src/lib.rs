#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod a11y;
pub mod cli;
pub mod credentials;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod session;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod vt;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use a11y::{Announcer, visible_text};
pub use cli::{
    CliClient, CliEngine, CliEnvValue, CliEnvVar, CliField, CliFlavour, CliGate, CliPlan, CliRefusal, CliRoute,
    CliTarget, CliTls, CliTool, CredentialFile, classify_flavour, cli_gate, cli_route, detect_flavour, plan_cli,
};
pub use credentials::{CredentialError, CredentialRoot, SessionDir, sweep_stale};
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use session::{
    Notify, PASTE_LIMIT, Session, SessionCommand, SessionConfig, SessionError, SessionEvent, SessionView, TermSize,
};
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use tablepro_process::pty::PtyExit;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use vt::{
    CellPoint, Cursor, CursorStyle, Effect, Frame, FrameCell, FrameRow, Key, KeyAction, KeyEvent, KeyOptions, Mode,
    Mods, MouseAction, MouseButton, MouseEvent, OptionAsAlt, PasteRefusal, RenderView, Rgb, ScrollTarget, Scrollbar,
    SearchDirection, SearchMatch, SearchState, SurfaceSize, Terminal, TextRange, Theme, Underline, VtError, Win32Key,
};
