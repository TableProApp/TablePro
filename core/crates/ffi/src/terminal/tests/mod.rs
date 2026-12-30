mod app_shell;
mod ssh_shell;

use std::ffi::OsString;
use std::mem::offset_of;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr::with_exposed_provenance_mut;
use std::slice;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::{FileEndpoint, NetworkEndpoint, SafeModeLevel, ServerInfo, TlsConfig, TlsMode};
use tablepro_process::Program;
use tablepro_session::fakes::{FakeConnector, FakeCredentialSource, FakeEstablish, FakeTunnel};
use tablepro_session::{ConnectError, ConnectRequest, CredentialSource, RefreshedRequest, RequestTarget};
use tablepro_ssh::{SshAuth, SshConfig, SshDestination};
use tablepro_storage::CredentialDemand;
use tablepro_terminal::{
    CliRoute, CliTarget, FrameCell, FrameRow, Key, SessionCommand, SessionConfig, SessionProgram, TermSize,
};
use tablepro_test_support::ConnectionScript;

use super::live;
use super::relay::{RELAYING, Relaying};
use super::*;
use crate::cancel_token::CancelToken;
use crate::host_env::ToolFamilyKind;
use crate::session::DatabaseSession;
use crate::terminal_abi::*;
use crate::test_session::{started_through, started_with};

const WAIT: Duration = Duration::from_secs(10);

// Each wake sends the name of the thread it ran on.
struct Woken(Mutex<Sender<String>>);

impl TerminalListener for Woken {
    fn events_pending(&self) {
        let name = std::thread::current().name().unwrap_or_default().to_owned();
        let _ = self.0.lock().unwrap().send(name);
    }
}

fn listener() -> (Box<dyn TerminalListener>, Receiver<String>) {
    let (sender, wakes) = mpsc::channel();
    (Box::new(Woken(Mutex::new(sender))), wakes)
}

fn sh(script: &str) -> (TerminalSession, Receiver<String>) {
    let command = SessionCommand::Program {
        program: Program::absolute("/bin/sh").unwrap(),
        args: vec![OsString::from("-c"), OsString::from(script)],
        credentials: None,
    };
    let size = TermSize {
        cols: 80,
        rows: 24,
        cell_width_px: 8,
        cell_height_px: 16,
    };
    let (listener, wakes) = listener();
    let tasks = crate::runtime::tasks().unwrap();
    let live = live::start(SessionConfig::new(command, size), listener, tasks).unwrap();
    (TerminalSession { live }, wakes)
}

// Drains after each wake, as an app does, until Exited; returns the events and the wakes' thread names.
fn until_exit(session: &TerminalSession, wakes: &Receiver<String>) -> (Vec<TerminalEvent>, Vec<String>) {
    let deadline = Instant::now() + WAIT;
    let mut events = session.drain_events();
    let mut threads = Vec::new();
    while !matches!(events.last(), Some(TerminalEvent::Exited { .. })) {
        let left = deadline.saturating_duration_since(Instant::now());
        threads.push(wakes.recv_timeout(left).expect("a wake before the deadline"));
        events.extend(session.drain_events());
    }
    (events, threads)
}

fn enter() -> TerminalKeyEvent {
    TerminalKeyEvent {
        key: Key::Enter as u32,
        mods: 0,
        consumed_mods: 0,
        action: TerminalKeyAction::Press,
        text: None,
        unshifted: None,
        composing: false,
        win32: None,
    }
}

fn view_at(address: u64) -> *mut TpTermView {
    with_exposed_provenance_mut(usize::try_from(address).unwrap())
}

// Reads the frame only through the C structs, as Swift and C# do.
fn lines(frame: &TpTermFrame) -> Vec<String> {
    // SAFETY: a fetched frame's pointers hold its counts of rows, cells and bytes until the view's next call.
    let (rows, cells, text) = unsafe {
        (
            slice::from_raw_parts(frame.row_data, frame.row_count as usize),
            slice::from_raw_parts(frame.cells, frame.cell_count as usize),
            slice::from_raw_parts(frame.text, frame.text_len as usize),
        )
    };
    let cols = frame.cols as usize;
    rows.iter()
        .map(|row| {
            let start = row.y as usize * cols;
            (start..start + cols)
                .map(|index| {
                    let from = cells[index].text_offset as usize;
                    let to = cells
                        .get(index + 1)
                        .map_or(text.len(), |next| next.text_offset as usize);
                    match std::str::from_utf8(&text[from..to]).unwrap() {
                        "" if cells[index].width != 0 => " ",
                        glyphs => glyphs,
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn output_reaches_the_frame_and_exited_comes_last_on_runtime_wakes() {
    // The last row fills all 80 columns, so the cursor ends with a wrap pending.
    let (session, wakes) = sh("read line; printf 'tp-ffi-%s\\n' \"$line\"; printf '%080d' 0; sleep 0.2");

    assert!(session.write_text("ok".into()));
    assert!(session.key(enter()));
    let (events, threads) = until_exit(&session, &wakes);

    assert_eq!(events.first(), Some(&TerminalEvent::Redraw));
    assert_eq!(
        events.last(),
        Some(&TerminalEvent::Exited {
            exit_code: Some(0),
            exit_signal: None
        })
    );
    let exits = events
        .iter()
        .filter(|event| matches!(event, TerminalEvent::Exited { .. }))
        .count();
    assert_eq!(exits, 1);
    assert!(!threads.is_empty());
    assert!(
        threads.iter().all(|name| name.starts_with("tablepro-core")),
        "{threads:?}"
    );

    let address = session.open_view();
    assert_ne!(address, 0);
    let view = view_at(address);
    // SAFETY: the view was just opened and only this thread uses it.
    let frame = unsafe { tablepro_terminal_view_fetch(view).as_ref() }.expect("a frame");
    assert_eq!((frame.cols, frame.rows), (80, 24));
    assert_eq!((frame.row_count, frame.cell_count), (24, 80 * 24));
    assert_eq!(frame.screen, 0);
    assert_eq!(frame.full_redraw, 1);
    assert_ne!(frame.cursor_flags & TP_TERM_CURSOR_PENDING_WRAP, 0);
    assert!(
        lines(frame).iter().any(|line| line == "tp-ffi-ok"),
        "{:?}",
        lines(frame)
    );

    let mut len = 0;
    // SAFETY: as above, and len is a writable u64.
    let spoken = unsafe { tablepro_terminal_view_announcement(view, &raw mut len) };
    assert!(!spoken.is_null());
    // SAFETY: a non-null announcement holds len bytes until the view's next announcement call.
    let spoken = std::str::from_utf8(unsafe { slice::from_raw_parts(spoken, len as usize) }).unwrap();
    assert!(spoken.contains("tp-ffi-ok"), "{spoken:?}");
    // SAFETY: as above.
    assert!(unsafe { tablepro_terminal_view_announcement(view, &raw mut len) }.is_null());
    assert_eq!(len, 0);

    assert_eq!(session.open_view(), 0);
    // SAFETY: the view is freed once, and the address is not used again.
    unsafe { tablepro_terminal_view_free(view) };
    let again = session.open_view();
    assert_ne!(again, 0);
    // SAFETY: the new view is freed once.
    unsafe { tablepro_terminal_view_free(view_at(again)) };
}

#[test]
fn close_returns_at_once_and_exited_still_arrives() {
    let (session, wakes) = sh("sleep 30");

    let asked = Instant::now();
    session.close();
    let took = asked.elapsed();

    assert!(took < Duration::from_millis(200), "{took:?}");
    assert!(session.is_closed());
    assert!(!session.write_text("late".into()));
    let (events, _) = until_exit(&session, &wakes);
    assert!(matches!(events.last(), Some(TerminalEvent::Exited { .. })));
}

#[test]
fn a_paste_is_refused_as_unsafe_or_too_large_with_its_own_code() {
    let (session, _wakes) = sh("read line");

    let unsafe_text = session.paste("rm -rf ~\n".into(), false).unwrap_err();
    let large = session.paste("x".repeat(5 * 1024 * 1024), false).unwrap_err();
    let confirmed = session.paste("echo ok\n".into(), true);

    assert_eq!(unsafe_text.code(), "terminal.paste_unsafe");
    assert_eq!(large.code(), "terminal.paste_too_large");
    let CoreError::Failed { info } = large else {
        panic!("a failure")
    };
    assert_eq!(
        info.terminal.and_then(|detail| detail.limit_bytes),
        Some(tablepro_terminal::PASTE_LIMIT as u64)
    );
    assert_eq!(confirmed, Ok(()));
}

#[test]
fn an_unknown_key_value_sends_nothing_and_a_long_palette_is_refused() {
    let (session, _wakes) = sh("read line");
    let mut theme = sample_request(TerminalCommand::LoginShell).theme;
    theme.palette = vec![theme.foreground; 17];

    let unknown = session.key(TerminalKeyEvent {
        key: u32::MAX,
        ..enter()
    });

    assert!(!unknown);
    assert_eq!(session.set_theme(theme).unwrap_err().code(), "terminal.invalid_theme");
}

#[test]
fn the_frame_mirrors_keep_the_terminal_crate_s_layout_and_flags() {
    assert_eq!(size_of::<TpTermRow>(), size_of::<FrameRow>());
    assert_eq!(align_of::<TpTermRow>(), align_of::<FrameRow>());
    assert_eq!(offset_of!(TpTermRow, id), offset_of!(FrameRow, id));
    assert_eq!(offset_of!(TpTermRow, y), offset_of!(FrameRow, y));
    assert_eq!(offset_of!(TpTermRow, flags), offset_of!(FrameRow, flags));
    assert_eq!(
        offset_of!(TpTermRow, selection_start),
        offset_of!(FrameRow, selection_start)
    );
    assert_eq!(
        offset_of!(TpTermRow, selection_end),
        offset_of!(FrameRow, selection_end)
    );
    assert_eq!(size_of::<TpTermCell>(), size_of::<FrameCell>());
    assert_eq!(align_of::<TpTermCell>(), align_of::<FrameCell>());
    assert_eq!(offset_of!(TpTermCell, text_offset), offset_of!(FrameCell, text_offset));
    assert_eq!(offset_of!(TpTermCell, fg), offset_of!(FrameCell, fg));
    assert_eq!(offset_of!(TpTermCell, bg), offset_of!(FrameCell, bg));
    assert_eq!(
        offset_of!(TpTermCell, underline_color),
        offset_of!(FrameCell, underline_color)
    );
    assert_eq!(offset_of!(TpTermCell, flags), offset_of!(FrameCell, flags));
    assert_eq!(offset_of!(TpTermCell, width), offset_of!(FrameCell, width));

    assert_eq!(
        [TP_TERM_ROW_DIRTY, TP_TERM_ROW_SELECTED, TP_TERM_ROW_WRAPPED],
        [FrameRow::DIRTY, FrameRow::SELECTED, FrameRow::WRAPPED]
    );
    assert_eq!(
        [
            TP_TERM_CELL_BOLD,
            TP_TERM_CELL_ITALIC,
            TP_TERM_CELL_FAINT,
            TP_TERM_CELL_BLINK,
            TP_TERM_CELL_INVERSE,
            TP_TERM_CELL_INVISIBLE,
            TP_TERM_CELL_STRIKETHROUGH,
            TP_TERM_CELL_OVERLINE,
            TP_TERM_CELL_UNDERLINE_SHIFT,
            TP_TERM_CELL_UNDERLINE_MASK,
            TP_TERM_CELL_HYPERLINK,
            TP_TERM_CELL_SEARCH_MATCH,
            TP_TERM_CELL_SEARCH_CURRENT,
        ],
        [
            FrameCell::BOLD,
            FrameCell::ITALIC,
            FrameCell::FAINT,
            FrameCell::BLINK,
            FrameCell::INVERSE,
            FrameCell::INVISIBLE,
            FrameCell::STRIKETHROUGH,
            FrameCell::OVERLINE,
            FrameCell::UNDERLINE_SHIFT,
            FrameCell::UNDERLINE_MASK,
            FrameCell::HYPERLINK,
            FrameCell::SEARCH_MATCH,
            FrameCell::SEARCH_CURRENT,
        ]
    );
}

// Fetches through the C ABI after each wake until a line of the frame passes `shown`.
fn fetched_until(
    view: *mut TpTermView,
    session: &TerminalSession,
    wakes: &Receiver<String>,
    shown: impl Fn(&[String]) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        session.drain_events();
        // SAFETY: the view is live and only this thread uses it.
        let frame = unsafe { tablepro_terminal_view_fetch(view).as_ref() }.expect("a frame");
        let seen = lines(frame);
        if shown(&seen) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        wakes
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("the frame before the deadline, not {seen:?}"));
    }
}

fn model_text(view: *mut TpTermView) -> (String, u64) {
    let (mut len, mut utf16) = (0, 0);
    // SAFETY: the view is live and only this thread uses it; both out pointers are writable.
    let text = unsafe { tablepro_terminal_view_text(view, &raw mut len, &raw mut utf16) };
    assert!(!text.is_null());
    // SAFETY: the text holds len bytes until the view's next fetch.
    let text = std::str::from_utf8(unsafe { slice::from_raw_parts(text, len as usize) }).unwrap();
    (text.to_owned(), utf16)
}

fn line_range(view: *mut TpTermView, line: u64) -> Option<(u64, u64)> {
    let (mut start, mut end) = (0, 0);
    // SAFETY: as above.
    unsafe { tablepro_terminal_view_line_range(view, line, &raw mut start, &raw mut end) }.then_some((start, end))
}

fn cell_offset(view: *mut TpTermView, x: u32, y: u32) -> Option<u64> {
    let mut offset = 0;
    // SAFETY: as above.
    unsafe { tablepro_terminal_view_cell_offset(view, x, y, &raw mut offset) }.then_some(offset)
}

fn offset_cell(view: *mut TpTermView, offset: u64) -> Option<TpTermCellRect> {
    let mut rect = TpTermCellRect::default();
    // SAFETY: as above.
    unsafe { tablepro_terminal_view_offset_cell(view, offset, &raw mut rect) }.then_some(rect)
}

fn sliced(view: *mut TpTermView, start: u64, end: u64) -> Option<String> {
    let mut len = 0;
    // SAFETY: as above.
    let text = unsafe { tablepro_terminal_view_slice(view, start, end, &raw mut len) };
    // SAFETY: a non-null slice holds len bytes until the view's next fetch.
    (!text.is_null()).then(|| {
        std::str::from_utf8(unsafe { slice::from_raw_parts(text, len as usize) })
            .unwrap()
            .to_owned()
    })
}

fn rect(x: u32, y: u32, width: u32) -> TpTermCellRect {
    TpTermCellRect { x, y, width, height: 1 }
}

#[tokio::test]
async fn the_text_model_reads_the_fetched_frame_in_utf16_and_later_output_waits_for_the_next_fetch() {
    let (session, wakes) = sh(
        r"printf 'tiếng việt 日本 😀\n'; printf 'a%79sb\n' ''; printf '%080d' 0; read line; printf 'tp-later\n'; sleep 5",
    );
    let view = view_at(session.open_view());
    fetched_until(view, &session, &wakes, |seen| {
        seen.iter().any(|line| line.len() == 80 && line.starts_with('0'))
    });

    let (text, utf16) = model_text(view);
    let lines: Vec<&str> = text.split('\n').collect();
    assert_eq!(lines[0], "tiếng việt 日本 😀");
    assert_eq!(
        lines[1],
        format!("a{}", " ".repeat(79)),
        "a wrapped row keeps its blanks"
    );
    assert_eq!(lines[2], "b");
    assert_eq!(lines[3], "0".repeat(80));
    assert_eq!(utf16, u64::try_from(text.encode_utf16().count()).unwrap());
    // SAFETY: the view is live and only this thread uses it.
    assert_eq!(unsafe { tablepro_terminal_view_line_count(view) }, 4);
    assert_eq!(line_range(view, 0), Some((0, 16)));
    assert_eq!(line_range(view, 1), Some((17, 97)));
    assert_eq!(line_range(view, 3), Some((100, 180)));
    assert_eq!(line_range(view, 4), None);
    let mut line = 9;
    // SAFETY: as above.
    assert!(unsafe { tablepro_terminal_view_line_at(view, 20, &raw mut line) });
    assert_eq!(line, 1);

    assert_eq!(cell_offset(view, 11, 0), Some(11));
    assert_eq!(cell_offset(view, 12, 0), Some(11), "both halves of a wide cell");
    assert_eq!(cell_offset(view, 16, 0), Some(14));
    assert_eq!(cell_offset(view, 80, 0), None);
    assert_eq!(offset_cell(view, 11), Some(rect(11, 0, 2)));
    assert_eq!(offset_cell(view, 15), Some(rect(16, 0, 2)), "inside a surrogate pair");
    assert_eq!(sliced(view, 14, 16).as_deref(), Some("😀"));
    assert_eq!(sliced(view, 15, 16).as_deref(), Some("😀"));
    assert_eq!(sliced(view, 16, 14), None);

    let mut rects = [TpTermCellRect::default(); 1];
    // SAFETY: as above, and rects holds one writable rect.
    let count = unsafe { tablepro_terminal_view_range_rects(view, 11, 13, rects.as_mut_ptr(), 1) };
    assert_eq!((count, rects[0]), (1, rect(11, 0, 4)));
    // SAFETY: as above, with no buffer.
    assert_eq!(
        unsafe { tablepro_terminal_view_range_rects(view, 0, 30, std::ptr::null_mut(), 0) },
        2
    );

    let mut caret = 0;
    // SAFETY: as above.
    assert!(unsafe { tablepro_terminal_view_caret(view, &raw mut caret) });
    assert_eq!(caret, 180, "a pending wrap puts the caret past the filled cell");
    let (mut start, mut end) = (0, 0);
    // SAFETY: as above.
    assert!(!unsafe { tablepro_terminal_view_selection(view, &raw mut start, &raw mut end) });

    assert!(session.write_text("go".into()));
    assert!(session.key(enter()));
    let deadline = Instant::now() + WAIT;
    while !session
        .text(TerminalTextRange::Viewport)
        .await
        .unwrap()
        .contains("tp-later")
    {
        let left = deadline.saturating_duration_since(Instant::now());
        wakes.recv_timeout(left).expect("tp-later before the deadline");
    }
    assert!(
        !model_text(view).0.contains("tp-later"),
        "output after the fetch waits for the next"
    );
    fetched_until(view, &session, &wakes, |seen| {
        seen.iter().any(|line| line == "tp-later")
    });
    assert!(model_text(view).0.contains("tp-later"));

    session.close();
    // SAFETY: the view is freed once.
    unsafe { tablepro_terminal_view_free(view) };
}

#[test]
fn osc_8_links_reach_the_frame_as_one_id_per_uri_with_their_uris() {
    let (session, wakes) = sh(
        r"printf 'plain \033]8;;https://tp.test/x\033\\link\033]8;;\033\\ \033]8;;mailto:tp@tp.test\033\\mail\033]8;;\033\\\n'; sleep 5",
    );
    let view = view_at(session.open_view());
    fetched_until(view, &session, &wakes, |seen| {
        seen.iter().any(|line| line == "plain link mail")
    });

    // SAFETY: the view is live, only this thread uses it, and nothing fetched since.
    let frame = unsafe { tablepro_terminal_view_fetch(view).as_ref() }.expect("a frame");
    assert_eq!(frame.link_count, frame.cell_count);
    assert_eq!(frame.link_id_count, 2);
    // SAFETY: a frame with links holds link_count ids until the view's next fetch.
    let links = unsafe { slice::from_raw_parts(frame.links, frame.link_count as usize) };
    let row: Vec<u32> = links[..16].to_vec();
    assert_eq!(&row[..6], &[0; 6]);
    assert!(row[6..10].iter().all(|id| *id == row[6]) && row[6] != 0, "{row:?}");
    assert_eq!(row[10], 0);
    assert!(
        row[11..15].iter().all(|id| *id == row[11]) && row[11] != row[6],
        "{row:?}"
    );
    let uri = |id: u32| {
        let mut len = 0;
        // SAFETY: as above, and len is writable.
        let uri = unsafe { tablepro_terminal_view_link_uri(view, id, &raw mut len) };
        // SAFETY: a non-null URI holds len bytes until the view's next fetch.
        (!uri.is_null())
            .then(|| String::from_utf8(unsafe { slice::from_raw_parts(uri, len as usize) }.to_vec()).unwrap())
    };
    assert_eq!(uri(row[6]).as_deref(), Some("https://tp.test/x"));
    assert_eq!(uri(row[11]).as_deref(), Some("mailto:tp@tp.test"));
    assert_eq!(uri(0), None);
    assert_eq!(uri(3), None);

    session.close();
    // SAFETY: the view is freed once.
    unsafe { tablepro_terminal_view_free(view) };
}

#[test]
fn a_frame_with_no_link_carries_a_null_link_array() {
    let (session, wakes) = sh("printf 'tp-plain\\n'; sleep 5");
    let view = view_at(session.open_view());
    fetched_until(view, &session, &wakes, |seen| {
        seen.iter().any(|line| line == "tp-plain")
    });

    // SAFETY: the view is live and only this thread uses it.
    let frame = unsafe { tablepro_terminal_view_fetch(view).as_ref() }.expect("a frame");
    assert!(frame.links.is_null());
    assert_eq!((frame.link_count, frame.link_id_count), (0, 0));

    session.close();
    // SAFETY: the view is freed once.
    unsafe { tablepro_terminal_view_free(view) };
}

#[test]
fn the_check_refuses_a_target_no_client_of_that_flavour_takes_and_names_the_mode() {
    let mut redis = target(TerminalCliEngine::Redis, "db.test", "");
    redis.tls.mode = TlsModeTag::VerifyFull;
    let mut mariadb = target(TerminalCliEngine::MariaDb, "db.test", "shop");
    mariadb.tls.mode = TlsModeTag::Prefer;

    let (code, _, detail) = failure_of(terminal_cli_check(redis, TerminalCliFlavour::Unidentified));
    assert_eq!(code, "cli.tls_mode_unsupported");
    assert_eq!(detail.and_then(|detail| detail.tls_mode), Some(TlsModeTag::VerifyFull));
    let (code, _, detail) = failure_of(terminal_cli_check(mariadb.clone(), TerminalCliFlavour::MariaDb));
    assert_eq!(code, "cli.tls_mode_unsupported");
    assert_eq!(
        detail,
        Some(TerminalFailureInfo {
            client: Some(TerminalCliClient::MariaDb),
            tls_mode: Some(TlsModeTag::Prefer),
            ..TerminalFailureInfo::default()
        })
    );
    assert_eq!(terminal_cli_check(mariadb, TerminalCliFlavour::MySql), Ok(()));
    assert_eq!(
        terminal_cli_check(
            target(TerminalCliEngine::Postgres, "db.test", "shop"),
            TerminalCliFlavour::Unidentified
        ),
        Ok(())
    );
}

fn cli(target: TerminalCliTarget, route: TerminalCliRoute, tool_path: &str, root: &str) -> TerminalCommand {
    TerminalCommand::Cli {
        target,
        route,
        secret: None,
        tool_path: tool_path.into(),
        roots_file: None,
        credential_root: root.into(),
        script: None,
    }
}

fn target(engine: TerminalCliEngine, host: &str, database: &str) -> TerminalCliTarget {
    TerminalCliTarget {
        engine,
        host: host.into(),
        port: 5432,
        database: database.into(),
        user: "tp".into(),
        tls: TerminalCliTls {
            mode: TlsModeTag::Disable,
            ca_file: None,
            client_cert: None,
            client_key: None,
            server_name: Some(String::new()),
        },
        redis_database: None,
        relay_port: None,
        mongo: None,
        oracle: None,
    }
}

fn failure_of<T: fmt::Debug>(result: Result<T, CoreError>) -> (String, Option<String>, Option<TerminalFailureInfo>) {
    match result.expect_err("a refusal") {
        CoreError::Failed { info } => (info.code, info.path, info.terminal),
        CoreError::Cancelled => panic!("cancelled"),
    }
}

// sh stands in for sqlite3: the plan runs the tool on the file, and sh runs it. The sleep keeps it alive past its
// output, which a program that exits at once can lose on macOS.
#[tokio::test]
async fn a_connection_s_client_opens_through_the_export_and_its_credential_folder_goes_at_exit() {
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join("tp.sqlite");
    std::fs::write(&database, "printf 'tp-cli-%s\\n' ok; sleep 0.2\n").unwrap();
    // The root makes the folder itself, owner-only; a temporary folder is open to others under some umasks.
    let credentials = root.path().join("credentials");
    let command = cli(
        target(TerminalCliEngine::Sqlite, "", database.to_str().unwrap()),
        TerminalCliRoute::Direct,
        "/bin/sh",
        credentials.to_str().unwrap(),
    );
    let (listener, wakes) = listener();

    let session = open_terminal(sample_request(command), listener, None).await.unwrap();
    let (events, _) = until_exit(&session, &wakes);

    assert_eq!(
        events.last(),
        Some(&TerminalEvent::Exited {
            exit_code: Some(0),
            exit_signal: None
        })
    );
    assert!(
        session
            .text(TerminalTextRange::Viewport)
            .await
            .unwrap()
            .contains("tp-cli-ok")
    );
    assert_eq!(std::fs::read_dir(&credentials).unwrap().count(), 0);
}

// cat stands in for psql: it reads no option psql takes and exits, so the open itself is what the test checks.
#[tokio::test]
async fn a_tunnelled_client_opens_through_the_export_only_with_the_apps_relay() {
    let folder = tempfile::tempdir().unwrap();
    let credentials = folder.path().join("credentials");
    let root = credentials.to_str().unwrap();
    let relayed = TerminalCliTarget {
        relay_port: Some(61_000),
        ..target(TerminalCliEngine::Postgres, "db.test", "app")
    };

    let refused = open_terminal(
        sample_request(cli(relayed.clone(), TerminalCliRoute::RemoteFile, "/bin/cat", root)),
        listener().0,
        None,
    )
    .await;
    let (listener, wakes) = listener();
    let session = open_terminal(
        sample_request(cli(relayed, TerminalCliRoute::SshTunnel, "/bin/cat", root)),
        listener,
        None,
    )
    .await
    .unwrap();
    let (events, _) = until_exit(&session, &wakes);

    assert_eq!(failure_of(refused).0, "cli.route_unsupported");
    assert!(
        matches!(events.last(), Some(TerminalEvent::Exited { .. })),
        "{events:?}"
    );
}

#[tokio::test]
async fn a_client_the_core_cannot_start_is_refused_with_the_refusal_s_code() {
    let folder = tempfile::tempdir().unwrap();
    let credentials = folder.path().join("credentials");
    let root = credentials.to_str().unwrap();
    let postgres = |host: &str| target(TerminalCliEngine::Postgres, host, "app");
    let open = |command| open_terminal(sample_request(command), listener().0, None);

    let tunnelled = failure_of(open(cli(postgres("db"), TerminalCliRoute::SshTunnel, "/bin/cat", root)).await);
    let no_host = failure_of(open(cli(postgres(""), TerminalCliRoute::Direct, "/bin/cat", root)).await);
    let relative_tool = failure_of(open(cli(postgres("db"), TerminalCliRoute::Direct, "psql", root)).await);
    let relative_root = failure_of(open(cli(postgres("db"), TerminalCliRoute::Direct, "/bin/cat", "tp")).await);

    assert_eq!(tunnelled.0, "cli.route_unsupported");
    assert_eq!(no_host.0, "cli.missing_field");
    assert_eq!(
        no_host.2,
        Some(TerminalFailureInfo {
            field: Some(TerminalCliField::Host),
            ..TerminalFailureInfo::default()
        })
    );
    assert_eq!(
        (relative_tool.0.as_str(), relative_tool.1.as_deref()),
        ("launch.not_absolute", Some("psql"))
    );
    assert_eq!(
        (relative_root.0.as_str(), relative_root.1.as_deref()),
        ("credential.not_absolute", Some("tp"))
    );
    assert_eq!(std::fs::read_dir(&credentials).unwrap().count(), 0);
}

fn script(sql: &str, database: Option<&str>) -> TerminalCliScript {
    TerminalCliScript {
        sql: sql.to_owned(),
        database: database.map(str::to_owned),
        schema: None,
    }
}

// A psql that prints the database it was given and the file it would run.
fn reading_psql(folder: &Path) -> PathBuf {
    let tool = folder.join("psql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nfor argument; do case \"$argument\" in\n--dbname=*) echo \"$argument\" ;;\n\
         --file=*) cat \"${argument#--file=}\" ;;\nesac; done\nsleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    tool
}

#[tokio::test]
async fn a_script_runs_from_a_file_in_the_tab_s_database_and_goes_with_the_client() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = reading_psql(folder.path());
    let (session, _) = database(network("postgres"), SafeModeLevel::Silent);
    let mut open = sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false);
    open.script = Some(script("select 'tp-file';\n", Some("archive")));
    let (listener, wakes) = listener();

    let terminal = session.open_cli_terminal(open, listener, None).await.unwrap();
    let (events, _) = until_exit(&terminal, &wakes);

    assert!(matches!(
        events.last(),
        Some(TerminalEvent::Exited { exit_code: Some(0), .. })
    ));
    let text = terminal.text(TerminalTextRange::Viewport).await.unwrap();
    assert!(text.contains("--dbname=archive"), "{text}");
    assert!(text.contains("select 'tp-file';"), "{text}");
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
}

#[tokio::test]
async fn a_request_s_script_runs_from_a_file_too() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = reading_psql(folder.path());
    let mut command = cli(
        target(TerminalCliEngine::Postgres, "db.test", "app"),
        TerminalCliRoute::Direct,
        tool.to_str().unwrap(),
        root.to_str().unwrap(),
    );
    let TerminalCommand::Cli { script: run, .. } = &mut command else {
        panic!("a client")
    };
    *run = Some(script("select 'tp-request';\n", None));
    let (listener, wakes) = listener();

    let terminal = open_terminal(sample_request(command), listener, None).await.unwrap();
    until_exit(&terminal, &wakes);

    let text = terminal.text(TerminalTextRange::Viewport).await.unwrap();
    assert!(text.contains("--dbname=app"), "{text}");
    assert!(text.contains("select 'tp-request';"), "{text}");
}

// A file passes the gate of its client: an unanswered Confirm and Read-Only refuse it before the keyring.
#[tokio::test]
async fn a_script_passes_the_safe_mode_gate_and_needs_a_client_that_runs_files() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let tool = reading_psql(folder.path());
    for (engine, level, code) in [
        ("postgres", SafeModeLevel::Alert, "terminal.not_confirmed"),
        ("postgres", SafeModeLevel::ReadOnly, "terminal.read_only_connection"),
        ("redis", SafeModeLevel::Silent, "terminal.no_client"),
    ] {
        let (session, credentials) = database(network(engine), level);
        let mut open = sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false);
        open.script = Some(script("drop table t", None));

        let refused = session.open_cli_terminal(open, listener().0, None).await;

        assert_eq!(failure_of(refused).0, code, "{engine} {level:?}");
        assert!(credentials.refreshes().is_empty(), "{engine} {level:?}");
    }
    assert!(!root.exists());
}

#[test]
fn every_engine_but_redis_runs_files() {
    for engine in [
        TerminalCliEngine::Postgres,
        TerminalCliEngine::MySql,
        TerminalCliEngine::MariaDb,
        TerminalCliEngine::Sqlite,
        TerminalCliEngine::MongoDb,
        TerminalCliEngine::ClickHouse,
        TerminalCliEngine::SqlServer,
        TerminalCliEngine::Oracle,
    ] {
        assert_eq!(terminal_cli_runs_files(engine), Ok(true), "{engine:?}");
    }
    assert_eq!(terminal_cli_runs_files(TerminalCliEngine::Redis), Ok(false));
}

// The MySQL driver checks a socket's server as `localhost` when no name is given, so a target that says so opens, as
// one from the session's own request does; any other name the client cannot check is refused.
#[tokio::test]
async fn a_mysql_socket_target_named_localhost_opens_and_one_named_otherwise_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let tool = folder.path().join("mysql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'mysql  Ver 8.4.0'; exit 0; fi\nprintf 'tp-args %s\\n' \"$*\"\n\
         sleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let credentials = folder.path().join("credentials");
    let socket = |name: &str| {
        let mut target = target(TerminalCliEngine::MySql, "/var/run/mysqld/mysqld.sock", "shop");
        target.tls.mode = TlsModeTag::Require;
        target.tls.server_name = Some(name.into());
        cli(
            target,
            TerminalCliRoute::Direct,
            tool.to_str().unwrap(),
            credentials.to_str().unwrap(),
        )
    };
    let (listener, wakes) = listener();

    let session = open_terminal(sample_request(socket("LocalHost")), listener, None)
        .await
        .unwrap();
    let (events, _) = until_exit(&session, &wakes);
    let refused = failure_of(open_terminal(sample_request(socket("db.example")), self::listener().0, None).await);

    assert!(matches!(
        events.last(),
        Some(TerminalEvent::Exited { exit_code: Some(0), .. })
    ));
    assert!(
        session
            .text(TerminalTextRange::Viewport)
            .await
            .unwrap()
            .contains("--socket=/var/run/mysqld/mysqld.sock")
    );
    assert_eq!(refused.0, "cli.server_name_unsupported");
}

#[tokio::test]
async fn a_closed_session_offers_no_client() {
    let (session, _) = database(network("postgres"), SafeModeLevel::Silent);
    assert!(session.terminal_client().unwrap().is_some());

    session.close().await.unwrap();

    assert_eq!(session.terminal_client().unwrap(), None);
}

#[tokio::test]
async fn the_gates_route_and_sweep_answer_as_the_engine_does() {
    let credentials = tempfile::tempdir().unwrap();

    assert_eq!(terminal_cli_gate(SafeModeTag::Silent), Ok(TerminalCliGate::Run));
    assert_eq!(terminal_cli_gate(SafeModeTag::ReadOnly), Ok(TerminalCliGate::Refuse));
    assert!(matches!(
        terminal_cli_gate(SafeModeTag::SafeMode),
        Ok(TerminalCliGate::Confirm { .. })
    ));
    assert_eq!(terminal_cli_route(TerminalCliRoute::Direct, false), Ok(()));
    assert_eq!(terminal_cli_route(TerminalCliRoute::Socks, true), Ok(()));
    for (route, relayed) in [
        (TerminalCliRoute::Socks, false),
        (TerminalCliRoute::Direct, true),
        (TerminalCliRoute::RemoteFile, true),
    ] {
        assert_eq!(
            failure_of(terminal_cli_route(route, relayed)).0,
            "cli.route_unsupported",
            "{route:?} {relayed}"
        );
    }
    assert_eq!(
        failure_of(terminal_cli_flavour("mysql".into()).await).0,
        "launch.not_absolute"
    );
    assert_eq!(
        terminal_sweep_credentials(credentials.path().to_str().unwrap().into(), 0).await,
        Ok(0)
    );
    assert_eq!(
        failure_of(terminal_sweep_credentials("tp".into(), 0).await).0,
        "credential.not_absolute"
    );
}

// Drains after each wake, as an app does, until the viewport shows `needle`.
async fn shown(session: &TerminalSession, wakes: &Receiver<String>, needle: &str) {
    let deadline = Instant::now() + WAIT;
    loop {
        session.drain_events();
        let viewport = session.text(TerminalTextRange::Viewport).await.unwrap();
        if viewport.contains(needle) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        wakes
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("{needle:?} before the deadline, not {viewport:?}"));
    }
}

#[tokio::test]
async fn a_clear_leaves_the_cursor_s_row_alone_and_sends_the_program_nothing() {
    let (session, wakes) = sh(
        "i=0; while [ $i -lt 40 ]; do echo tp-old-$i; i=$((i+1)); done; printf 'tp-prompt '; read line; \
            printf 'tp-got-%s\\n' \"$line\"; sleep 0.2",
    );
    shown(&session, &wakes, "tp-prompt").await;

    session.clear();
    let viewport = session.text(TerminalTextRange::Viewport).await.unwrap();
    let scrollback = session.text(TerminalTextRange::Scrollback).await.unwrap();
    assert!(session.write_text("ok".into()));
    assert!(session.key(enter()));
    until_exit(&session, &wakes);

    assert_eq!(viewport.lines().next().map(str::trim_end), Some("tp-prompt"));
    assert!(!scrollback.contains("tp-old"), "{scrollback:?}");
    assert!(
        session
            .text(TerminalTextRange::Viewport)
            .await
            .unwrap()
            .contains("tp-got-ok")
    );
}

#[tokio::test]
async fn shell_integration_reaches_the_app_as_events_a_selection_and_a_folder() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().canonicalize().unwrap();
    let script = format!(
        "printf '\\033]133;A\\007$ \\033]133;B\\007ls\\r\\n\\033]133;C\\007tp-out\\r\\n\\033]133;D;0\\007'; \
            printf '\\033]7;file://localhost%s\\007\\033]133;A\\007tp-prompt ' '{}'; read line; \
            printf '\\033]52;c;aGk=\\007\\033]777;notify;tp;done\\007'",
        path.display()
    );
    let (session, wakes) = sh(&script);
    shown(&session, &wakes, "tp-prompt").await;

    assert!(session.has_prompt_marks());
    assert!(session.select_last_output().unwrap());
    assert_eq!(session.selection_text().as_deref(), Some("tp-out"));
    assert_eq!(session.local_working_directory(), path.to_str().map(str::to_owned));

    session.accept_clipboard_writes(false);
    session.focus(true);
    assert!(session.key(enter()));
    let (events, _) = until_exit(&session, &wakes);
    let told: Vec<&TerminalEvent> = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                TerminalEvent::ClipboardWrite { .. } | TerminalEvent::Notification { .. }
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            &TerminalEvent::ClipboardWrite {
                text: "hi".into(),
                primary: false
            },
            &TerminalEvent::Notification {
                title: "tp".into(),
                body: "done".into()
            },
        ]
    );
}

fn network(driver_id: &str) -> ConnectRequest {
    let mut request = FakeConnector::network_request("db.example", 5432).unwrap();
    request.metadata.driver_id = driver_id.into();
    request
}

fn tunnelled(driver_id: &str) -> ConnectRequest {
    let mut request = network(driver_id);
    let RequestTarget::Network { ssh, .. } = &mut request.target else {
        panic!("a network request")
    };
    *ssh = Some(SshConfig {
        destination: SshDestination::new("bastion.example", Some(22), Some("tp".into())).unwrap(),
        jump_hosts: Vec::new(),
        auth: SshAuth::Agent,
    });
    request
}

fn file(driver_id: &str, path: &Path) -> ConnectRequest {
    let mut request = FakeConnector::request().unwrap();
    request.metadata.driver_id = driver_id.into();
    request.target = RequestTarget::File(FileEndpoint::open_existing(path.to_path_buf()).unwrap());
    request
}

fn database_with(
    request: ConnectRequest,
    script: ConnectionScript,
    level: SafeModeLevel,
) -> (DatabaseSession, Arc<FakeCredentialSource>) {
    let script = ConnectionScript {
        read_only: level.blocks_writes(),
        ..script
    };
    let credentials = Arc::new(FakeCredentialSource::new());
    let (session, tasks) = started_with(request, script, credentials.clone());
    assert!(session.set_safe_mode(level));
    (DatabaseSession::new(session, tasks), credentials)
}

fn database(request: ConnectRequest, level: SafeModeLevel) -> (DatabaseSession, Arc<FakeCredentialSource>) {
    database_with(request, ConnectionScript::default(), level)
}

fn offer(request: ConnectRequest, level: SafeModeLevel) -> Option<TerminalCliOffer> {
    database(request, level).0.terminal_client().unwrap()
}

#[tokio::test]
async fn a_session_offers_its_engine_s_client_with_its_route_and_its_gate() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("tp.sqlite");
    std::fs::write(&path, "").unwrap();
    let mariadb = ConnectionScript {
        server_info: ServerInfo::new("MariaDB", "11.4.5-MariaDB-ubu2404", 11, 4, 5),
        ..ConnectionScript::default()
    };

    let postgres = offer(network("postgres"), SafeModeLevel::Silent).unwrap();
    let mysql = offer(network("mysql"), SafeModeLevel::Alert).unwrap();
    let maria = database_with(network("mysql"), mariadb, SafeModeLevel::Silent)
        .0
        .terminal_client()
        .unwrap()
        .unwrap();
    let redis = offer(tunnelled("redis"), SafeModeLevel::ReadOnly).unwrap();
    let sqlite = offer(file("sqlite", &path), SafeModeLevel::Silent).unwrap();

    assert_eq!(
        postgres,
        TerminalCliOffer {
            engine: TerminalCliEngine::Postgres,
            names: vec!["psql".to_owned()],
            family: ToolFamilyKind::Postgres,
            route: TerminalCliRoute::Direct,
            gate: TerminalCliGate::Run,
            runs_files: true,
            relayed: false,
        }
    );
    assert_eq!(
        (mysql.engine, mysql.names.as_slice(), mysql.family, mysql.gate),
        (
            TerminalCliEngine::MySql,
            ["mysql".to_owned(), "mariadb".to_owned()].as_slice(),
            ToolFamilyKind::MySql,
            TerminalCliGate::Confirm { asks_for_proof: false }
        )
    );
    assert_eq!(
        (maria.engine, maria.names.as_slice()),
        (
            TerminalCliEngine::MariaDb,
            ["mariadb".to_owned(), "mysql".to_owned()].as_slice()
        )
    );
    assert_eq!(
        (
            redis.names.as_slice(),
            redis.family,
            redis.route,
            redis.gate,
            redis.runs_files
        ),
        (
            ["redis-cli".to_owned()].as_slice(),
            ToolFamilyKind::Other,
            TerminalCliRoute::SshTunnel,
            TerminalCliGate::Refuse,
            false
        )
    );
    assert_eq!(
        (sqlite.engine, sqlite.names.as_slice(), sqlite.family),
        (
            TerminalCliEngine::Sqlite,
            ["sqlite3".to_owned()].as_slice(),
            ToolFamilyKind::Sqlite
        )
    );
    assert_eq!(offer(network("cassandra"), SafeModeLevel::Silent), None);
}

#[tokio::test]
async fn mongodb_clickhouse_and_sql_server_sessions_offer_their_own_clients() {
    let on_port = |driver_id: &str, port: u16| {
        let mut request = FakeConnector::network_request("db.example", port).unwrap();
        request.metadata.driver_id = driver_id.into();
        request
    };
    let names = |request: ConnectRequest| {
        offer(request, SafeModeLevel::Silent).map(|offer| (offer.engine, offer.names, offer.family))
    };

    assert_eq!(
        names(on_port("mongodb", 27017)),
        Some((
            TerminalCliEngine::MongoDb,
            vec!["mongosh".to_owned()],
            ToolFamilyKind::Mongo
        ))
    );
    assert_eq!(
        names(on_port("clickhouse", 8123)),
        Some((
            TerminalCliEngine::ClickHouse,
            vec!["clickhouse-client".to_owned(), "clickhouse".to_owned()],
            ToolFamilyKind::Other
        ))
    );
    assert_eq!(names(on_port("clickhouse", 18123)), None);
    assert_eq!(
        names(on_port("mssql", 1433)),
        Some((
            TerminalCliEngine::SqlServer,
            vec!["sqlcmd".to_owned()],
            ToolFamilyKind::Other
        ))
    );
    assert_eq!(
        offer(tunnelled("mssql"), SafeModeLevel::ReadOnly).map(|offer| (offer.route, offer.gate)),
        Some((TerminalCliRoute::SshTunnel, TerminalCliGate::Refuse))
    );
}

#[test]
fn a_macos_target_carries_its_mongodb_and_oracle_options_to_the_plan() {
    let mut target = target(TerminalCliEngine::Oracle, "db.example", "XE");
    target.mongo = Some(TerminalCliMongo {
        auth_database: Some("  ".into()),
        seed_list: true,
        replica_set: Some(" rs0 ".into()),
        more_hosts: vec![TerminalCliHost {
            host: "db2.example".into(),
            port: 27018,
        }],
        options: vec![TerminalCliMongoOption {
            name: "readPreference".into(),
            value: "secondary".into(),
        }],
    });
    target.oracle = Some(TerminalCliOracle {
        sid: true,
        role: TerminalCliOracleRole::SysOper,
        encryption: TerminalCliOracleEncryption::Requested,
    });

    let planned = CliTarget::from(target.clone());

    assert_eq!(planned.engine, tablepro_terminal::CliEngine::Oracle);
    assert_eq!(planned.mongo.auth_database, None);
    assert_eq!(planned.mongo.replica_set.as_deref(), Some("rs0"));
    assert!(planned.mongo.seed_list);
    assert_eq!(planned.mongo.more_hosts.len(), 1);
    assert_eq!(planned.mongo.options[0].name, "readPreference");
    assert_eq!(planned.mongo.options[0].value, "secondary");
    assert_eq!(
        planned.oracle,
        tablepro_terminal::CliOracle {
            sid: true,
            role: tablepro_terminal::CliOracleRole::SysOper,
            encryption: tablepro_terminal::CliOracleEncryption::Requested,
        }
    );
    let defaults = CliTarget::from(TerminalCliTarget {
        mongo: None,
        oracle: None,
        ..target
    });
    assert_eq!(defaults.oracle, tablepro_terminal::CliOracle::default());
    assert_eq!(defaults.mongo, tablepro_terminal::CliMongo::default());
}

// MariaDB's client refuses Prefer, since `--ssl` alone falls back to the clear, and MySQL's keeps it. Neither keeps
// Strict. locate_tool searches every name on PATH first, so a client that would refuse is not offered at all.
#[tokio::test]
async fn an_offer_lists_only_the_clients_whose_plan_takes_the_session_s_target() {
    let mariadb = || ConnectionScript {
        server_info: ServerInfo::new("MariaDB", "11.4.5-MariaDB-ubu2404", 11, 4, 5),
        ..ConnectionScript::default()
    };
    let named = |driver_id: &str, host: &str, mode: TlsMode, server_name: Option<&str>| {
        let mut request = FakeConnector::network_request(host, 5432).unwrap();
        request.metadata.driver_id = driver_id.into();
        let RequestTarget::Network { tls, .. } = &mut request.target else {
            panic!("a network request")
        };
        tls.mode = mode;
        tls.server_name = server_name.map(str::to_owned);
        request
    };
    let with_mode = |driver_id: &str, mode: TlsMode| named(driver_id, "db.example", mode, None);
    let offer = |request: ConnectRequest, script: ConnectionScript| {
        database_with(request, script, SafeModeLevel::Silent)
            .0
            .terminal_client()
            .unwrap()
            .map(|offer| offer.names)
    };

    let maria_prefer = offer(with_mode("mysql", TlsMode::Prefer), mariadb());
    let mysql_prefer = offer(with_mode("mysql", TlsMode::Prefer), ConnectionScript::default());
    let maria_require = offer(with_mode("mysql", TlsMode::Require), mariadb());
    let strict = offer(with_mode("mysql", TlsMode::Strict), ConnectionScript::default());
    let redis_verify_ca = offer(with_mode("redis", TlsMode::VerifyCa), ConnectionScript::default());
    let redis_verify_full = offer(with_mode("redis", TlsMode::VerifyFull), ConnectionScript::default());
    let psql_strict = offer(with_mode("postgres", TlsMode::Strict), ConnectionScript::default());
    let renamed = |driver_id: &str, host: &str, name: &str| {
        offer(
            named(driver_id, host, TlsMode::Require, Some(name)),
            ConnectionScript::default(),
        )
    };
    let psql_named_host = renamed("postgres", "db.example", "other.example");
    let psql_named_address = renamed("postgres", "10.0.0.5", "other.example");
    let socket_named = renamed("mysql", "/var/run/mysqld/mysqld.sock", "db.example");
    let socket_localhost = renamed("mysql", "/var/run/mysqld/mysqld.sock", "localhost");

    assert_eq!(maria_prefer.as_deref(), Some(&["mysql".to_owned()][..]));
    assert_eq!(mysql_prefer.as_deref(), Some(&["mysql".to_owned()][..]));
    assert_eq!(
        maria_require.as_deref(),
        Some(&["mariadb".to_owned(), "mysql".to_owned()][..])
    );
    assert_eq!(strict, None);
    assert_eq!(redis_verify_ca.as_deref(), Some(&["redis-cli".to_owned()][..]));
    assert_eq!(redis_verify_full, None);
    assert_eq!(psql_strict, None);
    assert_eq!(psql_named_host, None);
    assert_eq!(psql_named_address.as_deref(), Some(&["psql".to_owned()][..]));
    assert_eq!(socket_named, None);
    assert_eq!(
        socket_localhost.as_deref(),
        Some(&["mysql".to_owned(), "mariadb".to_owned()][..])
    );
}

#[tokio::test]
async fn a_read_only_session_refuses_its_client_before_the_keyring_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let (session, credentials) = database(network("postgres"), SafeModeLevel::ReadOnly);

    let refused = session
        .open_cli_terminal(
            sample_open("/bin/cat", root.to_str().unwrap(), true),
            listener().0,
            None,
        )
        .await;

    assert_eq!(failure_of(refused).0, "terminal.read_only_connection");
    assert!(credentials.refreshes().is_empty());
    assert!(!root.exists());
}

// sh stands in for sqlite3, as in the export's own test above.
#[tokio::test]
async fn a_session_that_asks_before_a_write_opens_its_client_only_once_confirmed() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("tp.sqlite");
    std::fs::write(&path, "printf 'tp-cli-%s\\n' ok; sleep 0.2\n").unwrap();
    let credentials = folder.path().join("credentials");
    let root = credentials.to_str().unwrap();
    let (session, _) = database(file("sqlite", &path), SafeModeLevel::Alert);
    let (wake, wakes) = listener();

    let unconfirmed = session
        .open_cli_terminal(sample_open("/bin/sh", root, false), listener().0, None)
        .await;
    let opened = session
        .open_cli_terminal(sample_open("/bin/sh", root, true), wake, None)
        .await
        .unwrap();
    let (events, _) = until_exit(&opened, &wakes);

    assert_eq!(failure_of(unconfirmed).0, "terminal.not_confirmed");
    assert_eq!(
        events.last(),
        Some(&TerminalEvent::Exited {
            exit_code: Some(0),
            exit_signal: None
        })
    );
    assert!(
        opened
            .text(TerminalTextRange::Viewport)
            .await
            .unwrap()
            .contains("tp-cli-ok")
    );
    assert_eq!(std::fs::read_dir(&credentials).unwrap().count(), 0);
}

#[tokio::test]
async fn a_tunnelled_session_s_client_is_refused_before_the_keyring_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let (session, credentials) = database(tunnelled("postgres"), SafeModeLevel::Silent);

    let refused = session
        .open_cli_terminal(
            sample_open("/bin/cat", root.to_str().unwrap(), false),
            listener().0,
            None,
        )
        .await;

    assert_eq!(failure_of(refused).0, "cli.route_unsupported");
    assert!(credentials.refreshes().is_empty());
    assert!(!root.exists());
}

// Every SSH route relayed, as on Windows, with the relay's process check answering as `admits` says.
fn relaying(admits: fn(&SessionProgram, SocketAddr, SocketAddr) -> std::io::Result<bool>) -> Relaying {
    Relaying {
        relays: |route| matches!(route, CliRoute::SshTunnel),
        admits,
    }
}

fn admitted(_: &SessionProgram, _: SocketAddr, _: SocketAddr) -> std::io::Result<bool> {
    Ok(true)
}

fn refused(_: &SessionProgram, _: SocketAddr, _: SocketAddr) -> std::io::Result<bool> {
    Ok(false)
}

// The server behind a tunnel: each connection gets `banner` on a line, then stays open until the client goes.
fn banner_server(banner: &'static str) -> NetworkEndpoint {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let _ = stream.write_all(format!("{banner}\n").as_bytes());
                let _ = stream.read(&mut [0_u8; 1]);
            });
        }
    });
    NetworkEndpoint::new("127.0.0.1", port).unwrap()
}

// A stand-in psql that dials the port it was given and shows the line it reads, then runs `then`.
fn relayed_psql(folder: &Path, then: &str) -> std::path::PathBuf {
    let tool = folder.join("psql");
    std::fs::write(
        &tool,
        format!(
            "#!/bin/bash\nfor argument in \"$@\"; do case $argument in --port=*) port=${{argument#--port=}};; esac; done\n\
             printf 'tp-port %s tp-hostaddr %s\\n' \"$port\" \"$PGHOSTADDR\"\n\
             if exec 3<>\"/dev/tcp/127.0.0.1/$port\" && IFS= read -r -t 5 line <&3 && [ -n \"$line\" ]; then\n\
             printf 'tp-got %s\\n' \"$line\"\nelse\nprintf 'tp-refused\\n'\nfi\n{then}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    tool
}

// The relay and the session run on the test's runtime, which needs workers of its own while the test blocks on the
// screen.
fn tunnelled_database(tunnel: Arc<FakeTunnel>, reconnects: FakeConnector) -> DatabaseSession {
    let (session, tasks) = started_through(
        tunnelled("postgres"),
        ConnectionScript::default(),
        Arc::new(FakeCredentialSource::new()),
        Some(tunnel),
        reconnects,
    );
    DatabaseSession::new(session, tasks)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relayed_client_reaches_the_server_through_the_session_s_tunnel() {
    let folder = tempfile::tempdir().unwrap();
    let tool = relayed_psql(folder.path(), "");
    let root = folder.path().join("credentials");
    let tunnel = FakeTunnel::to(banner_server("tp-through-the-tunnel"));
    let session = tunnelled_database(tunnel.clone(), FakeConnector::new([]));
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            relaying(admitted),
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();

    assert!(shown.contains("tp-got tp-through-the-tunnel"), "{shown:?}");
    assert!(shown.contains("tp-hostaddr 127.0.0.1"), "{shown:?}");
    assert_eq!(tunnel.targets(), [NetworkEndpoint::new("db.example", 5432).unwrap()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relay_closes_a_connection_from_a_process_it_does_not_serve_before_any_tunnel() {
    let folder = tempfile::tempdir().unwrap();
    let tool = relayed_psql(folder.path(), "");
    let root = folder.path().join("credentials");
    let tunnel = FakeTunnel::to(banner_server("tp-through-the-tunnel"));
    let session = tunnelled_database(tunnel.clone(), FakeConnector::new([]));
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            relaying(refused),
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();

    assert!(shown.contains("tp-refused"), "{shown:?}");
    assert_eq!(tunnel.forwards(), 0);
}

// The relay keeps its port until the client is gone, then lets it go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_s_shutdown_ends_a_relayed_client_and_frees_its_port() {
    let folder = tempfile::tempdir().unwrap();
    let tool = relayed_psql(folder.path(), "sleep 30");
    let root = folder.path().join("credentials");
    let session = tunnelled_database(
        FakeTunnel::to(banner_server("tp-through-the-tunnel")),
        FakeConnector::new([]),
    );
    let (wake, wakes) = listener();
    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            relaying(admitted),
        )
        .await
        .unwrap();
    shown(&opened, &wakes, "tp-got tp-through-the-tunnel").await;
    let viewport = opened.text(TerminalTextRange::Viewport).await.unwrap();
    let port: u16 = viewport
        .split_whitespace()
        .skip_while(|word| *word != "tp-port")
        .nth(1)
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("a port in {viewport:?}"));

    let started = Instant::now();
    session.close().await.unwrap();
    until_exit(&opened, &wakes);

    assert!(started.elapsed() < WAIT, "{:?}", started.elapsed());
    let deadline = Instant::now() + WAIT;
    // Linux refuses a bind to the port for a minute after its connections closed, so this asks whether anyone listens.
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(
            Instant::now() < deadline,
            "the relay kept its port after the client exited"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconnect_drops_what_the_relay_carried_and_the_next_dial_reaches_the_new_tunnel() {
    let folder = tempfile::tempdir().unwrap();
    let tool = relayed_psql(
        folder.path(),
        // A dial before the session is online again closes, so the client tries again as psql does on its next query.
        "if IFS= read -r -t 30 more <&3; then printf 'tp-kept\\n'; else printf 'tp-dropped\\n'; fi\n\
         for attempt in $(seq 50); do\n\
         if exec 4<>\"/dev/tcp/127.0.0.1/$port\" && IFS= read -r -t 5 again <&4 && [ -n \"$again\" ]; then\n\
         printf 'tp-again %s\\n' \"$again\"; break\nfi\nexec 4<&-\nsleep 0.1\ndone\nsleep 0.2",
    );
    let root = folder.path().join("credentials");
    let reconnected = FakeTunnel::to(banner_server("tp-new-tunnel"));
    let session = tunnelled_database(
        FakeTunnel::to(banner_server("tp-old-tunnel")),
        FakeConnector::new([]).always(FakeEstablish::ConnectThrough {
            script: ConnectionScript::default(),
            tunnel: reconnected.clone(),
        }),
    );
    let (wake, wakes) = listener();
    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            relaying(admitted),
        )
        .await
        .unwrap();
    shown(&opened, &wakes, "tp-got tp-old-tunnel").await;

    let started = Instant::now();
    session.reconnect();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();

    assert!(shown.contains("tp-dropped"), "{shown:?}");
    assert!(shown.contains("tp-again tp-new-tunnel"), "{shown:?}");
    assert!(started.elapsed() < WAIT, "{:?}", started.elapsed());
    assert_eq!(reconnected.forwards(), 1);
}

#[tokio::test]
async fn a_tunnelled_session_offers_a_relayed_client_where_the_platform_relays_one() {
    let relayed = |request: ConnectRequest| {
        let (session, _) = database(request, SafeModeLevel::Silent);
        live::cli_offer(session.session(), relaying(admitted)).unwrap()
    };
    let mut clickhouse = tunnelled("clickhouse");
    let RequestTarget::Network { endpoint, .. } = &mut clickhouse.target else {
        panic!("a network request")
    };
    *endpoint = NetworkEndpoint::new("db.example", 8123).unwrap();

    let postgres = relayed(tunnelled("postgres")).unwrap();
    let direct = relayed(network("postgres")).unwrap();

    assert_eq!((postgres.route, postgres.relayed), (TerminalCliRoute::SshTunnel, true));
    assert_eq!((direct.route, direct.relayed), (TerminalCliRoute::Direct, false));
    // A relay forwards ClickHouse's HTTP port, never the native one its client speaks.
    assert_eq!(relayed(clickhouse.clone()), None);
    assert_eq!(
        offer(clickhouse, SafeModeLevel::Silent).map(|offer| (offer.route, offer.relayed)),
        Some((TerminalCliRoute::SshTunnel, false))
    );
}

#[tokio::test]
async fn a_closed_session_opens_no_client_and_reads_no_secret() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let (session, credentials) = database(network("postgres"), SafeModeLevel::Silent);
    session.close().await.unwrap();

    let refused = session
        .open_cli_terminal(
            sample_open("/bin/cat", root.to_str().unwrap(), false),
            listener().0,
            None,
        )
        .await;

    assert_eq!(failure_of(refused).0, "ffi.session_closed");
    assert!(credentials.refreshes().is_empty());
    assert!(!root.exists());
}

#[tokio::test]
async fn a_call_cancelled_before_it_starts_returns_cancelled_and_reads_no_secret() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let missing = folder.path().join("psql");
    let (session, credentials) = database(network("postgres"), SafeModeLevel::Silent);
    let cancel = CancelToken::new();
    cancel.cancel();

    let opened = session
        .open_cli_terminal(
            sample_open(missing.to_str().unwrap(), root.to_str().unwrap(), false),
            listener().0,
            Some(cancel),
        )
        .await;

    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(credentials.refreshes().is_empty());
    assert!(!root.exists());
}

// A keyring that never answers, and says when it was asked and how often.
#[derive(Default)]
struct SilentKeyring {
    asked: tokio::sync::Notify,
    asks: std::sync::atomic::AtomicUsize,
}

impl CredentialSource for SilentKeyring {
    fn refresh(
        &self,
        _request: ConnectRequest,
        _interaction: CredentialInteraction,
        _demand: CredentialDemand,
    ) -> BoxFuture<'static, Result<RefreshedRequest, ConnectError>> {
        self.asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.asked.notify_one();
        Box::pin(std::future::pending())
    }
}

// No client takes Redis on Verify Full, so the open refuses as the offer does, with the keyring never asked.
#[tokio::test]
async fn a_target_no_client_takes_is_refused_before_the_keyring_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let keyring = Arc::new(SilentKeyring::default());
    let mut request = network("redis");
    let RequestTarget::Network { tls, .. } = &mut request.target else {
        panic!("a network request")
    };
    tls.mode = TlsMode::VerifyFull;
    let (session, tasks) = started_with(request, ConnectionScript::default(), keyring.clone());
    let session = DatabaseSession::new(session, tasks);

    let opening = session.open_cli_terminal(
        sample_open("/bin/cat", root.to_str().unwrap(), false),
        listener().0,
        None,
    );
    let refused = tokio::time::timeout(WAIT, opening).await.expect("the open returned");

    let (code, _, detail) = failure_of(refused);
    assert_eq!(code, "cli.tls_mode_unsupported");
    assert_eq!(
        detail,
        Some(TerminalFailureInfo {
            client: Some(TerminalCliClient::RedisCli),
            tls_mode: Some(TlsModeTag::VerifyFull),
            ..TerminalFailureInfo::default()
        })
    );
    assert_eq!(keyring.asks.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(!root.exists());
}

#[tokio::test]
async fn a_cancel_while_the_keyring_is_read_returns_cancelled_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let keyring = Arc::new(SilentKeyring::default());
    let (session, tasks) = started_with(network("postgres"), ConnectionScript::default(), keyring.clone());
    let session = DatabaseSession::new(session, tasks);
    let cancel = CancelToken::new();

    let opening = session.open_cli_terminal(
        sample_open("/bin/cat", root.to_str().unwrap(), false),
        listener().0,
        Some(cancel.clone()),
    );
    let cancelling = async {
        keyring.asked.notified().await;
        cancel.cancel();
    };
    let joined = tokio::time::timeout(WAIT, async { tokio::join!(opening, cancelling) }).await;

    let (opened, ()) = joined.expect("the keyring was asked and the call returned once cancelled");
    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(!root.exists());
}

#[tokio::test]
async fn a_close_while_the_keyring_is_read_returns_session_closed_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("credentials");
    let keyring = Arc::new(SilentKeyring::default());
    let (session, tasks) = started_with(network("postgres"), ConnectionScript::default(), keyring.clone());
    let session = DatabaseSession::new(session, tasks);

    let opening = session.open_cli_terminal(
        sample_open("/bin/cat", root.to_str().unwrap(), false),
        listener().0,
        None,
    );
    let closing = async {
        keyring.asked.notified().await;
        session.close().await.unwrap();
    };
    let joined = tokio::time::timeout(WAIT, async { tokio::join!(opening, closing) }).await;

    let (opened, ()) = joined.expect("the keyring was asked and the call returned once the session closed");
    assert_eq!(failure_of(opened).0, "ffi.session_closed");
    assert!(!root.exists());
}

// A stand-in mysql whose --version takes a second, and the markers it leaves: asked for --version, answered, started.
struct SlowClient {
    tool: std::path::PathBuf,
    probing: std::path::PathBuf,
    probed: std::path::PathBuf,
    spawned: std::path::PathBuf,
}

impl SlowClient {
    fn new(folder: &Path) -> Self {
        Self::answering(folder, "mysql  Ver 8.4.0")
    }

    fn answering(folder: &Path, version: &str) -> Self {
        let client = Self {
            tool: folder.join("mysql"),
            probing: folder.join("probing"),
            probed: folder.join("probed"),
            spawned: folder.join("spawned"),
        };
        std::fs::write(
            &client.tool,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then : > '{}'; /bin/sleep 1; : > '{}'; \
                 echo '{version}'; exit 0; fi\n: > '{}'\n/bin/sleep 0.2\n",
                client.probing.display(),
                client.probed.display(),
                client.spawned.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&client.tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        client
    }

    async fn wait_for(path: &Path, what: &str) {
        let deadline = Instant::now() + WAIT;
        while !path.exists() {
            assert!(Instant::now() < deadline, "{what} before the deadline");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    // The launch the probe held goes on to start the client next, unless something stops it.
    async fn after_the_probe(&self) {
        Self::wait_for(&self.probed, "--version answered").await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test]
async fn a_session_closed_while_its_client_launches_never_starts_the_client() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());
    let root = folder.path().join("credentials");
    let (session, _) = database(network("mysql"), SafeModeLevel::Silent);

    let opening = session.open_cli_terminal(
        sample_open(client.tool.to_str().unwrap(), root.to_str().unwrap(), false),
        listener().0,
        None,
    );
    let closing = async {
        SlowClient::wait_for(&client.probing, "the launch asked for --version").await;
        session.close().await.unwrap();
    };
    let (opened, ()) = tokio::join!(opening, closing);
    client.after_the_probe().await;

    assert_eq!(failure_of(opened).0, "ffi.session_closed");
    assert!(!client.spawned.exists());
}

// The app dropped the call, as when its view closed while --version ran: the launch off the caller starts nothing.
#[tokio::test]
async fn a_launch_whose_call_the_app_dropped_starts_no_client() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());
    let root = folder.path().join("credentials");
    let (session, _) = database(network("mysql"), SafeModeLevel::Silent);

    let opening = session.open_cli_terminal(
        sample_open(client.tool.to_str().unwrap(), root.to_str().unwrap(), false),
        listener().0,
        None,
    );
    tokio::select! {
        opened = opening => panic!("the call finished before it was dropped: {}", opened.is_ok()),
        () = SlowClient::wait_for(&client.probing, "the launch asked for --version") => {}
    }
    client.after_the_probe().await;

    assert!(!client.spawned.exists());
}

// The Windows app cannot drop the Rust future, so it cancels the token it passed.
#[tokio::test]
async fn a_launch_whose_cancel_token_the_app_cancelled_starts_no_client_and_returns_cancelled() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());
    let root = folder.path().join("credentials");
    let (session, _) = database(network("mysql"), SafeModeLevel::Silent);
    let cancel = CancelToken::new();

    let opening = session.open_cli_terminal(
        sample_open(client.tool.to_str().unwrap(), root.to_str().unwrap(), false),
        listener().0,
        Some(cancel.clone()),
    );
    let cancelling = async {
        SlowClient::wait_for(&client.probing, "the launch asked for --version").await;
        cancel.cancel();
    };
    let (opened, ()) = tokio::join!(opening, cancelling);
    client.after_the_probe().await;

    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(!client.spawned.exists());
}

// The probe finds MariaDB's client, which refuses Prefer: the cancel that came first is what the call returns.
#[tokio::test]
async fn a_cancel_during_the_probe_outranks_the_refusal_the_probe_leads_to() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::answering(folder.path(), "mariadb from 11.4.5-MariaDB, client 15.2");
    let root = folder.path().join("credentials");
    let mut request = network("mysql");
    let RequestTarget::Network { tls, .. } = &mut request.target else {
        panic!("a network request")
    };
    tls.mode = TlsMode::Prefer;
    let (session, _) = database(request, SafeModeLevel::Silent);
    let cancel = CancelToken::new();

    let opening = session.open_cli_terminal(
        sample_open(client.tool.to_str().unwrap(), root.to_str().unwrap(), false),
        listener().0,
        Some(cancel.clone()),
    );
    let cancelling = async {
        SlowClient::wait_for(&client.probing, "the launch asked for --version").await;
        cancel.cancel();
    };
    let (opened, ()) = tokio::join!(opening, cancelling);
    client.after_the_probe().await;

    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(!client.spawned.exists());
}

fn mysql_through(client: &SlowClient, root: &Path) -> TerminalRequest {
    let mut mysql = target(TerminalCliEngine::MySql, "db.test", "app");
    mysql.port = 3306;
    sample_request(cli(
        mysql,
        TerminalCliRoute::Direct,
        client.tool.to_str().unwrap(),
        root.to_str().unwrap(),
    ))
}

// The macOS app gives its own session's client to open_terminal, whose plan probes the client's --version too.
#[tokio::test]
async fn an_open_whose_cancel_token_the_app_cancelled_during_the_probe_starts_no_client() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());
    let cancel = CancelToken::new();
    let credentials = folder.path().join("credentials");

    let opening = open_terminal(mysql_through(&client, &credentials), listener().0, Some(cancel.clone()));
    let cancelling = async {
        SlowClient::wait_for(&client.probing, "the open asked for --version").await;
        cancel.cancel();
    };
    let (opened, ()) = tokio::join!(opening, cancelling);
    client.after_the_probe().await;

    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(!client.spawned.exists());
    let left = std::fs::read_dir(&credentials).map_or(0, Iterator::count);
    assert_eq!(left, 0, "the plan's credential folder goes with the cancelled call");
}

#[tokio::test]
async fn an_open_cancelled_before_it_starts_returns_cancelled_and_runs_no_probe() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());
    let cancel = CancelToken::new();
    cancel.cancel();

    let opened = open_terminal(
        mysql_through(&client, &folder.path().join("credentials")),
        listener().0,
        Some(cancel),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert!(matches!(opened, Err(CoreError::Cancelled)), "{:?}", opened.err());
    assert!(!client.probing.exists());
    assert!(!client.spawned.exists());
}

#[tokio::test]
async fn an_open_whose_call_the_app_dropped_starts_no_client() {
    let folder = tempfile::tempdir().unwrap();
    let client = SlowClient::new(folder.path());

    let opening = open_terminal(
        mysql_through(&client, &folder.path().join("credentials")),
        listener().0,
        None,
    );
    tokio::select! {
        opened = opening => panic!("the call finished before it was dropped: {}", opened.is_ok()),
        () = SlowClient::wait_for(&client.probing, "the open asked for --version") => {}
    }
    client.after_the_probe().await;

    assert!(!client.spawned.exists());
}

// The bar reads the count after each frame, as output adds matches, with no new search and no step.
#[tokio::test]
async fn the_search_state_follows_output_without_a_step() {
    let (session, wakes) = sh("echo tp-hit; read line; echo tp-hit; echo tp-hit-end; read line");
    shown(&session, &wakes, "tp-hit").await;
    assert_eq!(session.search("tp-hit".into()).await.unwrap().total, 1);
    let view = view_at(session.open_view());

    assert!(session.write_text("x".into()));
    assert!(session.key(enter()));
    fetched_until(view, &session, &wakes, |seen| {
        seen.iter().any(|line| line == "tp-hit-end")
    });

    assert_eq!(
        session.search_state(),
        TerminalSearchState {
            total: 3,
            selected: None,
            pending: false
        }
    );
    assert!(session.search_step(true).unwrap().is_some());
    assert_eq!(session.search_state().selected, Some(0));
    // SAFETY: the view came from open_view and is freed once.
    unsafe { tablepro_terminal_view_free(view) };
    assert!(session.write_text("x".into()));
    assert!(session.key(enter()));
    until_exit(&session, &wakes);
}

// The drag's first cell stays on its row's content while the viewport scrolls, as an autoscroll past the top does.
#[tokio::test]
async fn a_drag_keeps_its_first_cell_through_a_scroll() {
    let (session, wakes) = sh("i=0; while [ $i -lt 60 ]; do echo tp-row-$i; i=$((i+1)); done; read line");
    shown(&session, &wakes, "tp-row-59").await;
    let first_row = session.text(TerminalTextRange::Viewport).await.unwrap();
    assert_eq!(first_row.lines().next(), Some("tp-row-37"));

    session.begin_selection(TerminalCellPoint { x: 0, y: 0 }).unwrap();
    session.scroll(TerminalScroll::Delta { rows: -10 }).unwrap();
    assert!(
        session
            .extend_selection(TerminalCellPoint { x: 8, y: 0 }, false)
            .unwrap()
    );
    session.end_selection();

    let copied = session.selection_text().unwrap();
    assert!(copied.starts_with("7\ntp-row-28\n"), "{copied:?}");
    assert!(copied.ends_with("tp-row-36\nt"), "{copied:?}");
    assert!(
        !session
            .extend_selection(TerminalCellPoint { x: 0, y: 0 }, false)
            .unwrap()
    );
    assert!(session.write_text("x".into()));
    assert!(session.key(enter()));
    until_exit(&session, &wakes);
}

// libpq looks a socket folder no build defaults to up by its own path, so the password file names that path and no
// `localhost` line another server could match.
#[tokio::test]
async fn a_session_on_a_socket_folder_of_its_own_gives_its_client_a_password_line_for_that_folder() {
    let folder = tempfile::tempdir().unwrap();
    let tool = folder.path().join("psql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nprintf 'tp-args %s\\n' \"$*\"\nsed 's/^/tp-pass /' \"$PGPASSFILE\"\nsleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = folder.path().join("credentials");
    let mut request = FakeConnector::network_request("/srv/tp-sockets", 5432).unwrap();
    request.metadata.driver_id = "postgres".into();
    let (session, _) = database(request, SafeModeLevel::Silent);
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_terminal(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();
    let passwords: Vec<&str> = shown
        .lines()
        .map(str::trim_end)
        .filter(|line| line.starts_with("tp-pass "))
        .collect();

    assert!(shown.contains("--host=/srv/tp-sockets"), "{shown:?}");
    assert_eq!(passwords, ["tp-pass /srv/tp-sockets:5432:*:app:secret"]);
}

// A stand-in psql that shows what it was given: its argv and the password file the plan names.
#[tokio::test]
async fn a_direct_session_s_client_reads_the_stored_secret_from_its_password_file_and_never_from_argv() {
    let folder = tempfile::tempdir().unwrap();
    let tool = folder.path().join("psql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nprintf 'tp-args %s\\n' \"$*\"\nprintf 'tp-pass %s\\n' \"$(cat \"$PGPASSFILE\")\"\nsleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = folder.path().join("credentials");
    let (session, credentials) = database(network("postgres"), SafeModeLevel::Silent);
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_terminal(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
        )
        .await
        .unwrap();
    let (events, _) = until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();
    let lines: Vec<&str> = shown.lines().map(str::trim_end).collect();

    assert_eq!(
        events.last(),
        Some(&TerminalEvent::Exited {
            exit_code: Some(0),
            exit_signal: None
        })
    );
    assert!(
        lines.contains(&"tp-args --host=db.example --port=5432 --username=app"),
        "{lines:?}"
    );
    assert!(lines.contains(&"tp-pass db.example:5432:*:app:secret"), "{lines:?}");
    assert_eq!(
        credentials.refreshes(),
        [false],
        "the client's secret could have prompted"
    );
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
}

// A stand-in psql that writes the variables the plan set and the roots it was told to check against.
fn stand_in_psql(folder: &Path) -> std::path::PathBuf {
    let tool = folder.join("psql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nprintf 'tp-ssl[%s]\\n' \"${PGSSLMODE-unset}\"\n\
         [ -f \"$PGSSLROOTCERT\" ] && printf 'tp-roots-read\\n'\nsleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    tool
}

#[tokio::test]
async fn a_caller_s_removal_never_takes_a_variable_the_client_s_plan_sets() {
    let folder = tempfile::tempdir().unwrap();
    let tool = stand_in_psql(folder.path());
    let root = folder.path().join("credentials");
    let (session, _) = database(network("postgres"), SafeModeLevel::Silent);
    let mut open = sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false);
    open.env_remove = vec!["PGSSLMODE".into()];
    let (wake, wakes) = listener();

    let opened = session.open_cli_terminal(open, wake, None).await.unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();

    assert!(
        shown
            .lines()
            .any(|line| line.starts_with("tp-ssl[") && line.trim_end() != "tp-ssl[unset]"),
        "{shown:?}"
    );
}

// The roots tests read the platform's store; a dev box's SSL_CERT_FILE or SSL_CERT_DIR must not refuse them, which
// a_store_the_environment_replaces_refuses_psql_and_redis_cli_where_the_verifier_asks_the_system covers on its own.
fn no_cert_env(_: &str) -> Option<OsString> {
    None
}

// A test CA whose key was never kept; only its certificate is read.
const TEST_CA: &str = "-----BEGIN CERTIFICATE-----\nMIIBZDCCAQqgAwIBAgIJAIagx/UIL47yMAoGCCqGSM49BAMCMCQxIjAgBgNVBAMM\nGVRhYmxlUHJvIHRlcm1pbmFsIHRlc3QgQ0EwIBcNMjYxMjEzMjM1NzMzWhgPMjEy\nNjExMTkyMzU3MzNaMCQxIjAgBgNVBAMMGVRhYmxlUHJvIHRlcm1pbmFsIHRlc3Qg\nQ0EwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAT/HVccSFHDoBKH10GwuMNmUwJx\nUTJtVzBoUf4EW8AaNrgaSUdM+HUet2416q5F4qa56JqlUSZT78yjM9Ntq0htoyMw\nITAPBgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwICBDAKBggqhkjOPQQDAgNI\nADBFAiAodaMLIV7e7MxC0sZ3x+aM7IMC3PYDC6PdVg4mqLwy2gIhAJfyWLvS+8rc\nLFKtUxxLcQaca8yyX3HqCBIUS2KbWlJd\n-----END CERTIFICATE-----\n";

// A stand-in psql that copies the roots it was told to check against, since they go when it exits.
#[tokio::test]
async fn a_client_trusts_what_the_core_trusts_the_platform_s_store_and_the_ca_file() {
    let folder = tempfile::tempdir().unwrap();
    let ca = folder.path().join("ca.pem");
    std::fs::write(&ca, TEST_CA).unwrap();
    let seen = folder.path().join("seen.pem");
    let tool = folder.path().join("psql");
    std::fs::write(
        &tool,
        format!("#!/bin/sh\ncp \"$PGSSLROOTCERT\" '{}'\nsleep 0.2\n", seen.display()),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = folder.path().join("credentials");
    let mut request = network("postgres");
    let RequestTarget::Network { tls, .. } = &mut request.target else {
        panic!("a network request")
    };
    *tls = TlsConfig {
        ca_file: Some(ca),
        ..TlsConfig::verify_full()
    };
    let trusted = tablepro_net::tls::ca_bundle_pem(tls).unwrap();
    let (session, _) = database(request, SafeModeLevel::Silent);
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            RELAYING,
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let read = std::fs::read(&seen).unwrap();
    // The platform's store comes back in no fixed order, so the bundles are compared certificate by certificate.
    let certificates = |pem: &[u8]| {
        let mut blocks: Vec<String> = String::from_utf8_lossy(pem)
            .split_inclusive("-----END CERTIFICATE-----\n")
            .map(str::to_owned)
            .collect();
        blocks.sort();
        blocks
    };

    assert_eq!(certificates(&read), certificates(&trusted));
    let ca_line = TEST_CA.lines().nth(1).unwrap();
    assert!(
        String::from_utf8_lossy(&read).contains(ca_line),
        "the CA file is missing"
    );
}

// With a CA file the bundle is never empty, so the launch needs nothing from this machine's store.
#[tokio::test]
async fn a_client_s_copy_of_the_roots_goes_when_the_client_exits() {
    let folder = tempfile::tempdir().unwrap();
    let tool = stand_in_psql(folder.path());
    let ca = folder.path().join("ca.pem");
    std::fs::write(&ca, TEST_CA).unwrap();
    let root = folder.path().join("credentials");
    let mut request = network("postgres");
    let RequestTarget::Network { tls, .. } = &mut request.target else {
        panic!("a network request")
    };
    *tls = TlsConfig {
        ca_file: Some(ca),
        ..TlsConfig::verify_full()
    };
    let (session, _) = database(request, SafeModeLevel::Silent);
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_with(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
            no_cert_env,
            RELAYING,
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();

    assert!(shown.contains("tp-roots-read"), "{shown:?}");
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        0,
        "the session still holds a folder"
    );
    drop(opened);
}

// A stand-in psql that shows its argv and the variable an older libpq would ignore.
#[tokio::test]
async fn a_session_that_requires_channel_binding_has_its_client_require_it_too() {
    let folder = tempfile::tempdir().unwrap();
    let tool = folder.path().join("psql");
    std::fs::write(
        &tool,
        "#!/bin/sh\nprintf 'tp-arg %s\\n' \"$@\"\nprintf 'tp-binding %s\\n' \"${PGCHANNELBINDING-none}\"\nsleep 0.2\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = folder.path().join("credentials");
    let mut request = network("postgres");
    let RequestTarget::Network { options, .. } = &mut request.target else {
        panic!("a network request")
    };
    options.channel_binding = true;
    let (session, _) = database(request, SafeModeLevel::Silent);
    let (wake, wakes) = listener();

    let opened = session
        .open_cli_terminal(
            sample_open(tool.to_str().unwrap(), root.to_str().unwrap(), false),
            wake,
            None,
        )
        .await
        .unwrap();
    until_exit(&opened, &wakes);
    let shown = opened.text(TerminalTextRange::Viewport).await.unwrap();
    let lines: Vec<&str> = shown.lines().map(str::trim_end).collect();

    assert!(lines.contains(&"tp-arg --dbname=channel_binding=require"), "{lines:?}");
    assert!(lines.contains(&"tp-binding none"), "{lines:?}");
}
