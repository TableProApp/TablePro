use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;

use super::shell_of;
use crate::runtime::DeliverInput;
use crate::test_support::wait_until;
use crate::ui::session_window::tests::{TestWindow, WAIT};
use crate::ui::terminal::TerminalTab;
use crate::ui::terminal::view::TerminalView;
use crate::ui::workspace::{TerminalInput, TerminalOpen, WorkspaceInput};

#[gtk4::test]
fn a_new_terminal_tab_takes_the_keyboard_from_the_sidebar_search() {
    let test = TestWindow::connected("TerminalTakesFocus");
    test.services
        .settings
        .set_terminal_enabled(true)
        .expect("the terminal on");
    let workspace = test.workspace();
    let shell = shell_of(&workspace);
    shell.imp().table_search_bar.set_search_mode(true);
    let search = shell.imp().table_search.get();
    wait_until(WAIT, || search.is_mapped()).expect("the sidebar's search on screen");
    search.grab_focus();
    let focused = || test.window.root().and_then(|root| root.focus());
    assert!(focused().is_some_and(|focus| focus.is_ancestor(&search) || focus == *search.upcast_ref::<gtk4::Widget>()));

    workspace
        .sender()
        .expect("the workspace's input")
        .deliver(WorkspaceInput::Terminal(TerminalInput::Open(TerminalOpen::Shell)));

    // flatpak-builder's test sandbox may not reach the host, so the tab shows its page there (Linux ADR 0053).
    let in_the_tab = |focus: gtk4::Widget| {
        focus
            .ancestor(TerminalTab::static_type())
            .and_downcast::<TerminalTab>()
            .is_some_and(|tab| focus.is::<TerminalView>() || tab.status_title().is_some())
    };
    wait_until(WAIT, || focused().is_some_and(in_the_tab)).expect("the new terminal tab with the keyboard");
}

// The tab in front, once its start ended: none where the sandbox has no host to run a shell on.
fn front_terminal(test: &TestWindow) -> Option<TerminalTab> {
    let shell = shell_of(&test.workspace());
    let front = || {
        shell
            .tab_view()
            .selected_page()
            .and_then(|page| page.child().downcast::<TerminalTab>().ok())
    };
    wait_until(WAIT, || {
        front().is_some_and(|tab| tab.is_running() || tab.status_title().is_some())
    })
    .expect("a terminal in front");
    front().filter(TerminalTab::is_running)
}

fn open_shell(test: &TestWindow) {
    let shell = shell_of(&test.workspace());
    let pages = shell.tab_view().n_pages();
    test.workspace()
        .sender()
        .expect("the workspace's input")
        .deliver(WorkspaceInput::Terminal(TerminalInput::Open(TerminalOpen::Shell)));
    wait_until(WAIT, || shell.tab_view().n_pages() == pages + 1).expect("the new tab");
}

#[gtk4::test]
fn a_shell_opened_from_a_terminal_starts_in_its_folder() {
    let test = TestWindow::connected("TerminalFolder");
    test.services
        .settings
        .set_terminal_enabled(true)
        .expect("the terminal on");
    let folder = tempfile::tempdir().expect("a folder");
    let folder = folder.path().canonicalize().expect("its real path");
    open_shell(&test);
    let Some(first) = front_terminal(&test) else {
        return;
    };
    let uri = glib::filename_to_uri(&folder, None).expect("a file URL");
    crate::ui::terminal::tests::started(
        &first,
        crate::ui::terminal::tests::sh(&format!("printf '\\033]7;%s\\007' '{uri}'; echo there; sleep 30")),
    );
    wait_until(WAIT, || {
        crate::ui::terminal::tests::screen_text(&first).contains("there")
    })
    .expect("the folder's report");

    open_shell(&test);

    let second = front_terminal(&test).expect("the second shell");
    assert_ne!(second, first);
    let session = second.view().session().expect("a session");
    let at = std::fs::read_link(format!("/proc/{}/cwd", session.pid())).expect("the shell's folder");
    assert_eq!(at, folder);
}
