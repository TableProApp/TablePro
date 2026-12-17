#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod a11y;
pub mod cli;
pub mod credentials;
pub mod cwd;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod session;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod vt;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use a11y::{Announcer, CellRect, TextEdit, TextModel, TextOffset, TextUnit, visible_text};
pub use cli::{
    CliClient, CliEngine, CliEnvValue, CliEnvVar, CliField, CliFlavour, CliGate, CliHost, CliLaunch, CliMongo,
    CliMongoOption, CliOpen, CliOracle, CliOracleEncryption, CliOracleRole, CliPlan, CliPrepareError, CliRefusal,
    CliRoute, CliScript, CliSource, CliTarget, CliTls, CliTool, CredentialFile, check_cli, classify_flavour, cli_gate,
    cli_route, detect_flavour, flavour_named, offered_clients, plan_cli, plan_cli_script, prepare, prepare_script,
    refused_by_every_client, same_client, target_from_request, version_argument,
};
pub use credentials::{CredentialError, CredentialRoot, SessionDir, sweep_stale};
pub use cwd::local_directory;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use session::{
    LaunchGuard, LaunchRefused, Notify, PASTE_LIMIT, Session, SessionCommand, SessionConfig, SessionError,
    SessionEvent, SessionProgram, SessionView, TermSize,
};
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use tablepro_process::pty::PtyExit;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use vt::{
    CellPoint, Clear, ClipboardTargets, Cursor, CursorStyle, Effect, Frame, FrameCell, FrameRow, Key, KeyAction,
    KeyEvent, KeyOptions, Mode, Mods, MouseAction, MouseButton, MouseEvent, OptionAsAlt, PasteRefusal, RenderView, Rgb,
    ScrollTarget, Scrollbar, SearchDirection, SearchMatch, SearchState, SurfaceSize, Terminal, TextRange, Theme,
    Underline, VtError, Win32Key,
};
