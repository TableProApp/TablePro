use std::ffi::OsString;
use std::mem::offset_of;
use std::ptr::with_exposed_provenance_mut;
use std::slice;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use tablepro_process::Program;
use tablepro_terminal::{FrameCell, FrameRow, Key, SessionCommand, SessionConfig, TermSize};

use super::live;
use super::*;
use crate::terminal_abi::*;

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
    let (session, wakes) = sh("read line; printf 'tp-ffi-%s\\n' \"$line\"");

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
        [TP_TERM_ROW_DIRTY, TP_TERM_ROW_SELECTED],
        [FrameRow::DIRTY, FrameRow::SELECTED]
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

fn cli(target: TerminalCliTarget, route: TerminalCliRoute, tool_path: &str, root: &str) -> TerminalCommand {
    TerminalCommand::Cli {
        target,
        route,
        secret: None,
        tool_path: tool_path.into(),
        roots_file: None,
        credential_root: root.into(),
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

    let session = open_terminal(sample_request(command), listener).await.unwrap();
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

#[tokio::test]
async fn a_client_the_core_cannot_start_is_refused_with_the_refusal_s_code() {
    let folder = tempfile::tempdir().unwrap();
    let credentials = folder.path().join("credentials");
    let root = credentials.to_str().unwrap();
    let postgres = |host: &str| target(TerminalCliEngine::Postgres, host, "app");
    let open = |command| open_terminal(sample_request(command), listener().0);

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

#[tokio::test]
async fn the_gates_route_and_sweep_answer_as_the_engine_does() {
    let credentials = tempfile::tempdir().unwrap();

    assert_eq!(terminal_cli_gate(SafeModeTag::Silent), Ok(TerminalCliGate::Run));
    assert_eq!(terminal_cli_gate(SafeModeTag::ReadOnly), Ok(TerminalCliGate::Refuse));
    assert!(matches!(
        terminal_cli_gate(SafeModeTag::SafeMode),
        Ok(TerminalCliGate::Confirm { .. })
    ));
    assert_eq!(terminal_cli_route(TerminalCliRoute::Direct), Ok(()));
    assert_eq!(
        failure_of(terminal_cli_route(TerminalCliRoute::Socks)).0,
        "cli.route_unsupported"
    );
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
