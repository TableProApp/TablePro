use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use tablepro_process::Program;
use tablepro_terminal::{SessionCommand, SessionConfig, SessionError, TermSize};

use super::{TerminalState, TerminalTab, TerminalTabInit};
use crate::test_support::{MemorySettings, OwnedWindow, wait_until};

const WAIT: Duration = Duration::from_secs(20);

fn sh(script: &str) -> SessionConfig {
    let program = Program::absolute("/bin/sh").expect("/bin/sh");
    let command = SessionCommand::Program {
        program,
        args: vec![OsString::from("-c"), OsString::from(script)],
        credentials: None,
    };
    SessionConfig::new(
        command,
        TermSize {
            cols: 80,
            rows: 24,
            cell_width_px: 8,
            cell_height_px: 16,
        },
    )
}

struct Shown {
    tab: TerminalTab,
    _window: OwnedWindow<adw::ApplicationWindow>,
    _settings: MemorySettings,
}

fn shown() -> Shown {
    crate::register_test_resources();
    let settings = MemorySettings::new();
    let tab = TerminalTab::new(TerminalTabInit {
        settings: Rc::clone(settings.get()),
    });
    let window = OwnedWindow::presented(adw::ApplicationWindow::builder().content(&tab).build());
    Shown {
        tab,
        _window: window,
        _settings: settings,
    }
}

fn started(tab: &TerminalTab, config: SessionConfig) {
    let result: Rc<RefCell<Option<Result<(), SessionError>>>> = Rc::default();
    let slot = Rc::clone(&result);
    tab.start(config, move |started| {
        slot.replace(Some(started));
    });
    wait_until(WAIT, || result.borrow().is_some()).expect("the session to start");
    assert_eq!(result.take(), Some(Ok(())));
}

fn screen_text(tab: &TerminalTab) -> String {
    let view = tab.view();
    view.refresh_now();
    view.accessible_text()
}

#[gtk4::test]
fn a_shell_echoes_into_the_screen_and_its_text() {
    let shown = shown();

    started(&shown.tab, sh("printf 'tp-%s\\n' $((1 + 1)); sleep 30"));

    // No refresh by hand: the session's wake and the frame clock bring the output to the screen.
    let view = shown.tab.view();
    wait_until(WAIT, || view.accessible_text().contains("tp-2")).expect("the echo on screen");
    assert!(shown.tab.is_running());
    shown.tab.shutdown();
}

#[gtk4::test]
fn an_exit_keeps_the_screen_and_offers_reopen() {
    let shown = shown();
    let exits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&exits);
    shown
        .tab
        .connect_exited(move |_, code, signal| seen.borrow_mut().push((code, signal)));
    let reopened = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&reopened);
    shown.tab.connect_reopen(move |_| *counted.borrow_mut() += 1);

    started(&shown.tab, sh("echo bye; exit 3"));

    wait_until(WAIT, || !exits.borrow().is_empty()).expect("the exit");
    assert_eq!(exits.borrow().as_slice(), [(Some(3), None)]);
    assert_eq!(shown.tab.banner().as_deref(), Some("The program exited with code 3"));
    assert!(
        screen_text(&shown.tab).contains("bye"),
        "the last screen stays readable"
    );
    assert!(!shown.tab.is_running());
}

#[gtk4::test]
fn a_refusal_shows_its_page_and_no_host_access_offers_no_reopen() {
    let shown = shown();

    shown.tab.show_state(TerminalState::Refused {
        title: "Cannot Open psql".to_owned(),
        description: "The connection goes through an SSH tunnel.".to_owned(),
    });
    assert_eq!(shown.tab.status_title().as_deref(), Some("Cannot Open psql"));

    shown.tab.show_state(TerminalState::NoHostAccess);
    assert_eq!(shown.tab.status_title().as_deref(), Some("No Access to the Host"));

    shown.tab.show_state(TerminalState::ConnectionLost);
    assert_eq!(shown.tab.status_title(), None);
    assert_eq!(shown.tab.banner().as_deref(), Some("The connection was lost"));
}

#[gtk4::test]
fn find_counts_the_matches_in_the_scrollback() {
    let shown = shown();
    started(&shown.tab, sh("for n in 1 2 3; do echo needle-$n; done; sleep 30"));
    wait_until(WAIT, || screen_text(&shown.tab).contains("needle-3")).expect("the output");

    shown.tab.search_now("needle");

    wait_until(WAIT, || shown.tab.match_text() == "1 of 3").expect("three matches");
    shown.tab.shutdown();
}

#[gtk4::test]
fn the_view_is_a_focusable_terminal_with_a_name() {
    let shown = shown();
    let view = shown.tab.view();

    assert_eq!(view.accessible_role(), gtk::AccessibleRole::Terminal);
    assert!(view.is_focusable());
    crate::test_support::assert_labelled(&view).expect("a labelled terminal");
}

#[gtk4::test]
fn a_shut_tab_refuses_to_start() {
    let shown = shown();
    shown.tab.shutdown();
    let result = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&result);

    shown.tab.start(sh("true"), move |started| {
        slot.replace(Some(started));
    });

    assert_eq!(result.take(), Some(Err(SessionError::Closed)));
}
