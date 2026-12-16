use std::sync::Arc;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_session::fakes::{FakeEstablish, FakeShellTunnel};
use tablepro_test_support::{ConnectionScript, FakeReply};

use super::shell_of;
use crate::runtime::DeliverInput;
use crate::test_support::{first_descendant_of_type, wait_until};
use crate::ui::session_window::tests::{Script, TestWindow, WAIT};
use crate::ui::session_window::{SessionWindow, SessionWindowInput};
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

fn ssh_shell_enabled(window: &SessionWindow) -> Option<bool> {
    window.lookup_action("open-ssh-shell").map(|action| action.is_enabled())
}

fn connected_through(name: &str, tunnel: &Arc<FakeShellTunnel>) -> TestWindow {
    let mut script = ConnectionScript::default();
    script.probe.always(FakeReply::ok(()));
    script.list_schemas.always(FakeReply::ok(Vec::new()));
    script.list_objects.always(FakeReply::ok(Vec::new()));
    let test = TestWindow::with_script(
        name,
        Script {
            establish: vec![FakeEstablish::ConnectWithShells {
                script,
                tunnel: Arc::clone(tunnel),
            }],
            ..Script::default()
        },
    );
    test.services
        .settings
        .set_terminal_enabled(true)
        .expect("the terminal on");
    test.window
        .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
    test.wait_for_page("workspace");
    test
}

#[gtk4::test]
fn an_ssh_shell_opens_from_the_menu_and_ends_with_its_tunnel() {
    let tunnel = FakeShellTunnel::new();
    let test = connected_through("TerminalSshShell", &tunnel);
    wait_until(WAIT, || ssh_shell_enabled(&test.window) == Some(true)).expect("the action on for a tunnel");

    WidgetExt::activate_action(&test.window, "win.open-ssh-shell", None).expect("win.open-ssh-shell");
    wait_until(WAIT, || tunnel.shells().len() == 1).expect("a shell on the SSH server");
    let tab = first_descendant_of_type::<TerminalTab>(test.window.upcast_ref()).expect("the shell's tab");
    wait_until(WAIT, || tab.is_running()).expect("the shell in its tab");
    let shell = Arc::clone(&tunnel.shells()[0].1);
    assert!(
        tab.view()
            .session()
            .is_some_and(|session| session.write_text("uptime\r"))
    );
    assert_eq!(shell.typed(WAIT).expect("what was typed"), b"uptime\r");

    tunnel.close();

    wait_until(WAIT, || tab.banner().as_deref() == Some("The connection was lost")).expect("the lost connection");
    assert!(shell.is_closed());
    assert!(!tab.is_running());
}

#[gtk4::test]
fn a_connection_without_a_tunnel_offers_no_ssh_shell() {
    let test = TestWindow::connected("TerminalNoSshShell");
    test.services
        .settings
        .set_terminal_enabled(true)
        .expect("the terminal on");

    wait_until(WAIT, || ssh_shell_enabled(&test.window).is_some()).expect("the action");
    assert_eq!(ssh_shell_enabled(&test.window), Some(false));
}
