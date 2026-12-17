// A build without the terminal: opening one fails, so no session or view can exist and their bodies never run.

use std::ffi::OsString;
use std::sync::Arc;

use tablepro_session::Session;
use tokio_util::sync::CancellationToken;

use super::{
    TerminalCellPoint, TerminalCliEngine, TerminalCliFlavour, TerminalCliGate, TerminalCliOffer, TerminalCliOpen,
    TerminalCliRoute, TerminalCliTarget, TerminalEvent, TerminalKeyEvent, TerminalListener, TerminalMouseEvent,
    TerminalOptionAsAlt, TerminalRequest, TerminalScroll, TerminalSearchMatch, TerminalSearchState, TerminalSize,
    TerminalSshShellOffer, TerminalSshShellOpen, TerminalSurface, TerminalTextRange, TerminalTheme,
};
use crate::error::CoreError;
use crate::library::SafeModeTag;

fn unavailable() -> CoreError {
    CoreError::failed("terminal.unavailable", "this build of the core has no terminal")
}

pub(crate) enum Live {}

#[derive(Clone, Copy)]
pub(crate) struct Relaying;

pub(crate) const RELAYING: Relaying = Relaying;

pub(crate) enum TermView {}

pub(crate) async fn open(
    _request: TerminalRequest,
    _listener: Box<dyn TerminalListener>,
    _abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    Err(unavailable())
}

pub(crate) fn cli_gate(_level: SafeModeTag) -> Result<TerminalCliGate, CoreError> {
    Err(unavailable())
}

pub(crate) fn cli_route(_route: TerminalCliRoute, _relayed: bool) -> Result<(), CoreError> {
    Err(unavailable())
}

pub(crate) fn cli_check(_target: TerminalCliTarget, _flavour: TerminalCliFlavour) -> Result<(), CoreError> {
    Err(unavailable())
}

pub(crate) fn cli_runs_files(_engine: TerminalCliEngine) -> Result<bool, CoreError> {
    Err(unavailable())
}

pub(crate) async fn cli_flavour(_tool_path: String) -> Result<TerminalCliFlavour, CoreError> {
    Err(unavailable())
}

pub(crate) async fn sweep_credentials(_root: String, _min_age_ms: u64) -> Result<u32, CoreError> {
    Err(unavailable())
}

pub(crate) fn cli_offer(_session: &Session, _relaying: Relaying) -> Result<Option<TerminalCliOffer>, CoreError> {
    Err(unavailable())
}

pub(crate) async fn open_cli(
    _session: Arc<Session>,
    _open: TerminalCliOpen,
    _listener: Box<dyn TerminalListener>,
    _abandoned: CancellationToken,
    _env: fn(&str) -> Option<OsString>,
    _relaying: Relaying,
) -> Result<Live, CoreError> {
    Err(unavailable())
}

pub(crate) fn ssh_shell_offer(_session: &Session) -> Result<Option<TerminalSshShellOffer>, CoreError> {
    Err(unavailable())
}

pub(crate) async fn open_ssh_shell(
    _session: Arc<Session>,
    _open: TerminalSshShellOpen,
    _listener: Box<dyn TerminalListener>,
    _abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    Err(unavailable())
}

pub(crate) fn process_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

impl Live {
    pub(crate) fn drain_events(&self) -> Vec<TerminalEvent> {
        match *self {}
    }

    pub(crate) fn write_text(&self, _text: &str) -> bool {
        match *self {}
    }

    pub(crate) fn key(&self, _event: &TerminalKeyEvent) -> bool {
        match *self {}
    }

    pub(crate) fn mouse(&self, _event: TerminalMouseEvent, _surface: TerminalSurface) -> bool {
        match *self {}
    }

    pub(crate) fn focus(&self, _gained: bool) -> bool {
        match *self {}
    }

    pub(crate) fn accept_clipboard_writes(&self, _primary: bool) {
        match *self {}
    }

    pub(crate) fn paste(&self, _text: &str, _allow_unsafe: bool) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn resize(&self, _size: TerminalSize) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn scroll(&self, _target: TerminalScroll) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn set_theme(&self, _theme: &TerminalTheme) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn set_option_as_alt(&self, _option_as_alt: TerminalOptionAsAlt) {
        match *self {}
    }

    pub(crate) fn mouse_tracking(&self) -> bool {
        match *self {}
    }

    pub(crate) fn select(
        &self,
        _start: TerminalCellPoint,
        _end: TerminalCellPoint,
        _rectangle: bool,
    ) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn begin_selection(&self, _at: TerminalCellPoint) -> Result<(), CoreError> {
        match *self {}
    }

    pub(crate) fn extend_selection(&self, _to: TerminalCellPoint, _rectangle: bool) -> Result<bool, CoreError> {
        match *self {}
    }

    pub(crate) fn end_selection(&self) -> bool {
        match *self {}
    }

    pub(crate) fn select_word(&self, _at: TerminalCellPoint) -> Result<bool, CoreError> {
        match *self {}
    }

    pub(crate) fn select_line(&self, _at: TerminalCellPoint) -> Result<bool, CoreError> {
        match *self {}
    }

    pub(crate) fn select_all(&self) -> Result<bool, CoreError> {
        match *self {}
    }

    pub(crate) fn select_last_output(&self) -> Result<bool, CoreError> {
        match *self {}
    }

    pub(crate) fn has_prompt_marks(&self) -> bool {
        match *self {}
    }

    pub(crate) fn clear_selection(&self) {
        match *self {}
    }

    pub(crate) fn has_selection(&self) -> bool {
        match *self {}
    }

    pub(crate) fn selection_text(&self) -> Option<String> {
        match *self {}
    }

    pub(crate) async fn search(&self, _needle: String) -> Result<TerminalSearchState, CoreError> {
        match *self {}
    }

    pub(crate) fn search_state(&self) -> TerminalSearchState {
        match *self {}
    }

    pub(crate) fn search_step(&self, _older: bool) -> Result<Option<TerminalSearchMatch>, CoreError> {
        match *self {}
    }

    pub(crate) fn clear_search(&self) {
        match *self {}
    }

    pub(crate) async fn text(&self, _range: TerminalTextRange) -> Result<String, CoreError> {
        match *self {}
    }

    pub(crate) fn clear(&self) {
        match *self {}
    }

    pub(crate) fn title(&self) -> String {
        match *self {}
    }

    pub(crate) fn working_directory(&self) -> String {
        match *self {}
    }

    pub(crate) fn local_working_directory(&self) -> Option<String> {
        match *self {}
    }

    pub(crate) fn pid(&self) -> u32 {
        match *self {}
    }

    pub(crate) async fn connection_lost(&self) -> bool {
        match *self {}
    }

    pub(crate) fn close(&self) {
        match *self {}
    }

    pub(crate) fn is_closed(&self) -> bool {
        match *self {}
    }

    pub(crate) fn open_view(&self) -> u64 {
        match *self {}
    }
}

impl TermView {
    pub(crate) fn fetch(&mut self) -> Option<&crate::terminal_abi::TpTermFrame> {
        match *self {}
    }

    pub(crate) fn announcement(&mut self) -> Option<&[u8]> {
        match *self {}
    }

    pub(crate) fn text(&mut self) -> (&[u8], u64) {
        match *self {}
    }

    pub(crate) fn line_count(&mut self) -> u64 {
        match *self {}
    }

    pub(crate) fn line_range(&mut self, _line: u64) -> Option<(u64, u64)> {
        match *self {}
    }

    pub(crate) fn line_at(&mut self, _offset: u64) -> Option<u64> {
        match *self {}
    }

    pub(crate) fn slice(&mut self, _start: u64, _end: u64) -> Option<&[u8]> {
        match *self {}
    }

    pub(crate) fn cell_offset(&mut self, _x: u32, _y: u32) -> Option<u64> {
        match *self {}
    }

    pub(crate) fn offset_cell(&mut self, _offset: u64) -> Option<crate::terminal_abi::TpTermCellRect> {
        match *self {}
    }

    pub(crate) fn range_rects(&mut self, _start: u64, _end: u64) -> Vec<crate::terminal_abi::TpTermCellRect> {
        match *self {}
    }

    pub(crate) fn caret(&mut self) -> Option<u64> {
        match *self {}
    }

    pub(crate) fn selection(&mut self) -> Option<(u64, u64)> {
        match *self {}
    }

    pub(crate) fn link_uri(&mut self, _id: u32) -> Option<&[u8]> {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::library::TlsModeTag;

    struct Silent;

    impl TerminalListener for Silent {
        fn events_pending(&self) {}
    }

    fn code<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
        result.expect_err("no terminal in this build").code().to_owned()
    }

    #[tokio::test]
    async fn every_call_answers_that_the_terminal_is_unavailable() {
        let target = TerminalCliTarget {
            engine: TerminalCliEngine::Sqlite,
            host: String::new(),
            port: 0,
            database: "/tmp/tp.sqlite".into(),
            user: String::new(),
            tls: TerminalCliTls {
                mode: TlsModeTag::Disable,
                ca_file: None,
                client_cert: None,
                client_key: None,
                server_name: None,
            },
            redis_database: None,
            relay_port: None,
            mongo: None,
            oracle: None,
        };
        let cli = TerminalCommand::Cli {
            target: target.clone(),
            route: TerminalCliRoute::Direct,
            secret: None,
            tool_path: "/usr/bin/sqlite3".into(),
            roots_file: None,
            credential_root: "/tmp".into(),
            script: None,
        };

        assert_eq!(
            code(open_terminal(sample_request(TerminalCommand::LoginShell), Box::new(Silent), None).await),
            "terminal.unavailable"
        );
        assert_eq!(
            code(open_terminal(sample_request(cli), Box::new(Silent), None).await),
            "terminal.unavailable"
        );
        assert_eq!(code(terminal_cli_gate(SafeModeTag::Silent)), "terminal.unavailable");
        assert_eq!(
            code(terminal_cli_route(TerminalCliRoute::Direct, false)),
            "terminal.unavailable"
        );
        assert_eq!(
            code(terminal_cli_runs_files(TerminalCliEngine::Postgres)),
            "terminal.unavailable"
        );
        assert_eq!(
            code(terminal_cli_flavour("/bin/sh".into()).await),
            "terminal.unavailable"
        );
        assert_eq!(
            code(terminal_cli_check(target, TerminalCliFlavour::Unidentified)),
            "terminal.unavailable"
        );
        assert_eq!(
            code(terminal_sweep_credentials("/tmp".into(), 0).await),
            "terminal.unavailable"
        );
    }

    #[tokio::test]
    async fn a_database_session_s_client_and_its_ssh_shell_answer_that_the_terminal_is_unavailable() {
        let (session, tasks) = crate::test_session::started(tablepro_test_support::ConnectionScript::default());
        let session = crate::session::DatabaseSession::new(session, tasks);

        assert_eq!(code(session.terminal_client()), "terminal.unavailable");
        assert_eq!(
            code(
                session
                    .open_cli_terminal(sample_open("/usr/bin/psql", "/tmp", true), Box::new(Silent), None)
                    .await
            ),
            "terminal.unavailable"
        );

        assert_eq!(code(session.terminal_ssh_shell()), "terminal.unavailable");
        assert_eq!(
            code(
                session
                    .open_ssh_shell_terminal(sample_ssh_shell(true), Box::new(Silent), None)
                    .await
            ),
            "terminal.unavailable"
        );
    }
}
