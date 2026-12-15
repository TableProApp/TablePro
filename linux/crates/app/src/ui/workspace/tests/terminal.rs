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
