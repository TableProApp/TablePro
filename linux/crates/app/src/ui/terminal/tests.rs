use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use tablepro_process::Program;
use tablepro_session::fakes::FakeConnector;
use tablepro_session::{ClientRelay, RelayPeer, RequestTarget};
use tablepro_ssh::{SshAuth, SshConfig, SshDestination};
use tablepro_terminal::{SessionCommand, SessionConfig, SessionError, TermSize};
use tablepro_test_support::ConnectionScript;

use super::{TerminalState, TerminalTab, TerminalTabInit};
use crate::runtime::AppRuntime;
use crate::test_support::{FakeSession, MemorySettings, OwnedWindow, test_runtime, wait_until};

pub(super) const WAIT: Duration = Duration::from_secs(20);

pub(crate) fn sh(script: &str) -> SessionConfig {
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

pub(super) struct Shown {
    pub(super) tab: TerminalTab,
    _window: OwnedWindow<adw::ApplicationWindow>,
    _settings: MemorySettings,
}

pub(super) fn shown() -> Shown {
    shown_tab(false)
}

fn shown_tab(runs_file: bool) -> Shown {
    crate::register_test_resources();
    let settings = MemorySettings::new();
    let tab = TerminalTab::new(TerminalTabInit {
        settings: Rc::clone(settings.get()),
        runs_file,
    });
    let window = OwnedWindow::presented(adw::ApplicationWindow::builder().content(&tab).build());
    Shown {
        tab,
        _window: window,
        _settings: settings,
    }
}

pub(crate) fn started(tab: &TerminalTab, config: SessionConfig) {
    started_with(tab, config, None);
}

fn started_with(tab: &TerminalTab, config: SessionConfig, relay: Option<ClientRelay>) {
    let result: Rc<RefCell<Option<Result<(), SessionError>>>> = Rc::default();
    let slot = Rc::clone(&result);
    tab.start(config, relay, move |started| {
        slot.replace(Some(started));
    });
    wait_until(WAIT, || result.borrow().is_some()).expect("the session to start");
    assert_eq!(result.take(), Some(Ok(())));
}

pub(crate) fn screen_text(tab: &TerminalTab) -> String {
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

// A session through an SSH tunnel, and the relay a client of it would dial.
fn tunnelled(runtime: &AppRuntime) -> (FakeSession, ClientRelay) {
    let mut request = FakeConnector::network_request("db.internal", 5432).expect("a request");
    if let RequestTarget::Network { ssh, .. } = &mut request.target {
        *ssh = Some(SshConfig {
            destination: SshDestination::new("bastion.example.com", None, None).expect("a host"),
            jump_hosts: Vec::new(),
            auth: SshAuth::Agent,
        });
    }
    let fake = FakeSession::start_for(request, ConnectionScript::default(), [], runtime.tasks());
    let relay = fake.session.open_client_relay(RelayPeer::Process).expect("a relay");
    (fake, relay)
}

#[gtk4::test]
fn a_client_whose_session_stopped_its_relay_ends_and_one_opened_again_runs() {
    let shown = shown();
    let runtime = test_runtime();
    let (closing, lost) = tunnelled(&runtime);
    let (_open, relay) = tunnelled(&runtime);
    let exits = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&exits);
    shown.tab.connect_exited(move |_, _, _| *counted.borrow_mut() += 1);
    started_with(&shown.tab, sh("sleep 60"), Some(lost));

    drop(closing.session.begin_shutdown());

    wait_until(WAIT, || *exits.borrow() == 1).expect("the client to end");
    assert_eq!(shown.tab.banner().as_deref(), Some("The connection was lost"));
    assert!(!shown.tab.is_running());

    started_with(&shown.tab, sh("echo tp-again; sleep 60"), Some(relay));
    wait_until(WAIT, || screen_text(&shown.tab).contains("tp-again")).expect("the new client's screen");
    assert!(shown.tab.is_running());
    assert_eq!(shown.tab.banner(), None);
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_refusal_shows_its_page_and_no_host_access_offers_no_reopen() {
    let shown = shown();

    shown.tab.show_state(TerminalState::Refused {
        title: "Could Not Open psql".to_owned(),
        description: "The connection goes through an SSH tunnel.".to_owned(),
    });
    assert_eq!(shown.tab.status_title().as_deref(), Some("Could Not Open psql"));

    shown.tab.show_state(TerminalState::NoHostAccess);
    assert_eq!(shown.tab.status_title().as_deref(), Some("No Access to the Host"));

    shown.tab.show_state(TerminalState::ConnectionLost);
    assert_eq!(shown.tab.status_title(), None);
    assert_eq!(shown.tab.banner().as_deref(), Some("The connection was lost"));
}

#[gtk4::test]
fn a_page_in_place_of_the_terminal_keeps_the_keyboard_in_the_tab() {
    let refused = TerminalState::Refused {
        title: "Could Not Start the Shell".to_owned(),
        description: "No login shell was found for your account.".to_owned(),
    };
    for (state, on_reopen) in [(refused, true), (TerminalState::NoHostAccess, false)] {
        let shown = shown();
        let view = shown.tab.view();
        wait_until(WAIT, || view.is_mapped()).expect("the terminal on screen");
        view.grab_focus();
        let focused = || shown.tab.root().and_then(|root| root.focus());
        assert_eq!(focused(), Some(view.clone().upcast::<gtk::Widget>()));

        shown.tab.show_state(state);

        let focus = focused().expect("a widget with the keyboard");
        assert!(focus.is_ancestor(&shown.tab), "{focus:?} is outside the tab");
        assert_eq!(focus.is::<gtk::Button>(), on_reopen, "{focus:?}");
    }
}

// A button outside the tab, pressed while a client's plan or a new shell's folder was read.
#[gtk4::test]
fn a_start_leaves_the_keyboard_where_it_went_while_the_open_was_prepared() {
    let shown = shown();
    let view = shown.tab.view();
    let window = shown
        .tab
        .root()
        .and_downcast::<adw::ApplicationWindow>()
        .expect("the window");
    window.set_content(gtk::Widget::NONE);
    let beside = gtk::Button::with_label("Beside");
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    columns.append(&beside);
    columns.append(&shown.tab);
    window.set_content(Some(&columns));
    wait_until(WAIT, || view.is_mapped()).expect("the terminal on screen");
    view.grab_focus();
    let launch = shown.tab.begin_preparing().expect("the open");

    beside.grab_focus();
    assert!(shown.tab.finish_preparing(launch));
    started(&shown.tab, sh("sleep 30"));

    assert_eq!(RootExt::focus(&window), Some(beside.upcast::<gtk::Widget>()));
    shown.tab.shutdown();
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

    shown.tab.start(sh("true"), None, move |started| {
        slot.replace(Some(started));
    });

    assert_eq!(result.take(), Some(Err(SessionError::Closed)));
}

const LINKS: &str = "printf '\\033]8;;https://example.com/docs\\033\\\\docs\\033]8;;\\033\\\\ \
                     \\033]8;;file:///etc/hosts\\033\\\\hosts\\033]8;;\\033\\\\ plain\\n'; sleep 30";

#[gtk4::test]
fn a_link_is_read_from_the_cells_drawn_under_the_point() {
    let shown = shown();
    started(&shown.tab, sh(LINKS));
    wait_until(WAIT, || screen_text(&shown.tab).contains("plain")).expect("the links");
    let view = shown.tab.view();

    let (x, y) = view.cell_center(1, 0);
    assert_eq!(view.link_at(x, y).as_deref(), Some("https://example.com/docs"));
    let (x, y) = view.cell_center(6, 0);
    assert_eq!(view.link_at(x, y).as_deref(), Some("file:///etc/hosts"));
    let (x, y) = view.cell_center(12, 0);
    assert_eq!(view.link_at(x, y), None, "plain text");
    assert_eq!(view.link_at(1.0, 1.0), None, "the padding around the grid");
    shown.tab.shutdown();
}

#[gtk4::test]
fn the_menu_offers_a_link_it_was_opened_on() {
    let shown = shown();
    started(&shown.tab, sh(LINKS));
    wait_until(WAIT, || screen_text(&shown.tab).contains("plain")).expect("the links");
    let view = shown.tab.view();
    let item = |items: &[(String, bool)], action: &str| {
        items
            .iter()
            .find(|(found, _)| found == action)
            .map(|(_, enabled)| *enabled)
    };

    let (x, y) = view.cell_center(1, 0);
    let on_web = shown.tab.menu_at(x, y);
    assert_eq!(
        on_web.first().map(|(action, _)| action.as_str()),
        Some("terminal.open-link")
    );
    assert_eq!(item(&on_web, "terminal.open-link"), Some(true));
    assert_eq!(item(&on_web, "terminal.copy-link"), Some(true));

    let (x, y) = view.cell_center(6, 0);
    let on_file = shown.tab.menu_at(x, y);
    assert_eq!(
        item(&on_file, "terminal.open-link"),
        Some(false),
        "a file is only copied"
    );
    assert_eq!(item(&on_file, "terminal.copy-link"), Some(true));

    let (x, y) = view.cell_center(12, 0);
    let plain = shown.tab.menu_at(x, y);
    assert_eq!(item(&plain, "terminal.open-link"), None);
    assert_eq!(item(&plain, "terminal.copy"), Some(false));
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_menu_from_the_keyboard_offers_the_link_under_the_cursor() {
    let shown = shown();
    started(
        &shown.tab,
        sh("printf '\\033]8;;https://example.com/a\\033\\\\aaaa\\033]8;;\\033\\\\\\nbbbb\\033[1;2H'; sleep 30"),
    );
    wait_until(WAIT, || screen_text(&shown.tab).contains("bbbb")).expect("the output");
    let view = shown.tab.view();

    wait_until(WAIT, || {
        view.refresh_now();
        view.link_at_cursor().is_some()
    })
    .expect("the cursor on the link");
    assert_eq!(view.link_at_cursor().as_deref(), Some("https://example.com/a"));
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_right_to_left_word_is_hit_where_it_is_drawn() {
    let shown = shown();
    started(
        &shown.tab,
        sh("printf 'ab \\327\\220\\327\\221\\327\\222 c\\n'; sleep 30"),
    );
    wait_until(WAIT, || screen_text(&shown.tab).contains("c")).expect("the row");
    let view = shown.tab.view();
    view.refresh_now();

    // The first Hebrew letter, logical column 3, is drawn rightmost of its word.
    let (first, _) = view.cell_center(3, 0);
    let (last, _) = view.cell_center(5, 0);
    let (before, _) = view.cell_center(2, 0);
    assert!(first > last, "{first} {last}");
    assert!(last > before);
    let vtable = accessible_text::Calls::of(&view);
    let (x, y) = view.cell_center(3, 0);
    assert_eq!(vtable.offset(x, y), Some(3));
    shown.tab.shutdown();
}

// The drag's first cell stays on its line while the view scrolls up under a pointer resting above the grid.
#[gtk4::test]
fn a_drag_above_the_grid_scrolls_into_the_scrollback_and_keeps_its_first_line() {
    let shown = shown();
    started(
        &shown.tab,
        sh("i=1; while [ $i -le 100 ]; do printf 'tp-line-%03d\\n' $i; i=$((i + 1)); done; sleep 30"),
    );
    wait_until(WAIT, || screen_text(&shown.tab).contains("tp-line-100")).expect("the output");
    let top: u32 = screen_text(&shown.tab)
        .lines()
        .find_map(|line| line.trim().strip_prefix("tp-line-")?.parse().ok())
        .expect("a numbered line at the top");
    let view = shown.tab.view();
    let (x, y) = view.cell_center(0, 0);

    view.press((x, y));
    view.drag_by((x, y), (0.0, -200.0 - y));
    assert!(view.autoscrolling());
    assert!(view.autoscroll_tick());
    assert!(view.autoscroll_tick());

    let selected = view
        .session()
        .and_then(|session| session.selection_text())
        .unwrap_or_default();
    assert!(selected.contains(&format!("tp-line-{:03}", top - 2)), "{selected}");
    assert!(selected.contains(&format!("tp-line-{:03}", top - 1)), "{selected}");
    assert!(!selected.contains(&format!("tp-line-{:03}", top + 1)), "{selected}");
    view.drag_by((x, y), (0.0, 0.0));
    assert!(
        !view.autoscrolling(),
        "back at the press point the view stops scrolling"
    );
    shown.tab.shutdown();
}

// Every GtkAccessibleText method as GTK calls it, through the interface's table, on a live terminal: the path a
// screen reader's request takes past the AT-SPI bus, which CI's GTK test backend does not run (Linux ADR 0055).
#[gtk4::test]
fn every_accessible_text_method_answers_through_gtk() {
    let shown = shown();
    started(
        &shown.tab,
        sh("printf 'echo hello_world\\n\\346\\227\\245 b\\n'; sleep 30"),
    );
    // Each line can arrive in a read of its own, and the test reads both.
    wait_until(WAIT, || screen_text(&shown.tab).contains("\u{65e5} b")).expect("the output");
    let view = shown.tab.view();
    let session = view.session().expect("a session");
    assert_eq!(session.select_all(), Ok(true));
    view.refresh_now();
    let text = accessible_text::Calls::of(&view);

    assert_eq!(text.contents(0, 4), "echo");
    assert_eq!(text.contents(5, 1), "", "an end before the start");
    assert_eq!(
        text.contents_at(6, gtk::AccessibleTextGranularity::Word),
        (5, 16, "hello_world".to_owned())
    );
    assert_eq!(
        text.contents_at(0, gtk::AccessibleTextGranularity::Character),
        (0, 1, "e".to_owned())
    );
    for granularity in [
        gtk::AccessibleTextGranularity::Line,
        gtk::AccessibleTextGranularity::Sentence,
        gtk::AccessibleTextGranularity::Paragraph,
    ] {
        let (start, end, line) = text.contents_at(2, granularity);
        assert_eq!((start, line.trim_end()), (0, "echo hello_world"), "{granularity:?}");
        assert!(end > start);
    }
    let (_, _, wide) = text.contents_at(17, gtk::AccessibleTextGranularity::Character);
    assert_eq!(wide, "\u{65e5}", "the wide character is one scalar");
    assert!(text.caret() >= 17, "the caret is on the prompt after the output");
    let selection = text.selection();
    assert_eq!(selection.len(), 1);
    assert_eq!(selection[0].0, 0);
    let attributes = text.attributes(3);
    assert!(
        attributes.iter().any(|(name, _)| name == "family-name"),
        "{attributes:?}"
    );
    let defaults = text.default_attributes();
    assert!(defaults.iter().any(|(name, _)| name == "size"), "{defaults:?}");
    let extents = text.extents(0, 4).expect("the extents of echo");
    assert!(extents.width() > 0.0 && extents.height() > 0.0);
    let (x, y) = view.cell_center(2, 0);
    assert_eq!(text.offset(x, y), Some(2));
    assert!(!text.set_caret(3), "only the program moves its cursor");
    assert!(!text.set_selection(0, 2), "the selection is the terminal's own");
    shown.tab.shutdown();
}

mod accessible_text {
    use std::ffi::{CStr, c_char};

    use gtk4 as gtk;
    use gtk4::glib::translate::{FromGlibPtrFull, IntoGlib, ToGlibPtr, ToGlibPtrMut};
    use gtk4::prelude::*;
    use gtk4::{glib, graphene};

    use crate::ui::terminal::view::TerminalView;

    pub(super) struct Calls {
        text: *mut gtk::ffi::GtkAccessibleText,
        table: &'static gtk::ffi::GtkAccessibleTextInterface,
        _view: TerminalView,
    }

    // A NULL-terminated list GTK hands over, freed after it is read.
    fn strings(list: *mut *mut c_char) -> Vec<String> {
        let mut found = Vec::new();
        if list.is_null() {
            return found;
        }
        // SAFETY: GTK gives a NULL-terminated array of NUL-terminated strings, which is freed here once.
        unsafe {
            let mut at = list;
            while !(*at).is_null() {
                found.push(CStr::from_ptr(*at).to_string_lossy().into_owned());
                at = at.add(1);
            }
            glib::ffi::g_strfreev(list);
        }
        found
    }

    impl Calls {
        pub(super) fn of(view: &TerminalView) -> Self {
            let object: *mut glib::gobject_ffi::GObject = view.upcast_ref::<glib::Object>().as_ptr();
            // SAFETY: the view implements GtkAccessibleText, so its class holds the interface for the program's life.
            let table = unsafe {
                let class = (*object.cast::<glib::gobject_ffi::GTypeInstance>()).g_class;
                let found = glib::gobject_ffi::g_type_interface_peek(
                    class.cast(),
                    gtk::AccessibleText::static_type().into_glib(),
                );
                &*found.cast::<gtk::ffi::GtkAccessibleTextInterface>()
            };
            Self {
                text: object.cast(),
                table,
                _view: view.clone(),
            }
        }

        pub(super) fn contents(&self, start: u32, end: u32) -> String {
            let call = self.table.get_contents.expect("get_contents");
            // SAFETY: the view is alive for self's life, and GTK owns the returned bytes' only reference.
            let bytes = unsafe { glib::Bytes::from_glib_full(call(self.text, start, end)) };
            let text = bytes.as_ref();
            assert_eq!(text.last(), Some(&0), "the contents end with a NUL");
            String::from_utf8(text[..text.len() - 1].to_vec()).expect("UTF-8")
        }

        pub(super) fn contents_at(&self, at: u32, granularity: gtk::AccessibleTextGranularity) -> (u32, u32, String) {
            let call = self.table.get_contents_at.expect("get_contents_at");
            let (mut start, mut end) = (0, 0);
            // SAFETY: as in contents, with out pointers to locals.
            let bytes = unsafe {
                glib::Bytes::from_glib_full(call(self.text, at, granularity.into_glib(), &mut start, &mut end))
            };
            let text = bytes.as_ref();
            let text = String::from_utf8(text[..text.len().saturating_sub(1)].to_vec()).expect("UTF-8");
            (start, end, text)
        }

        pub(super) fn caret(&self) -> u32 {
            let call = self.table.get_caret_position.expect("get_caret_position");
            // SAFETY: the view is alive.
            unsafe { call(self.text) }
        }

        pub(super) fn selection(&self) -> Vec<(usize, usize)> {
            let call = self.table.get_selection.expect("get_selection");
            let mut count = 0;
            let mut ranges = std::ptr::null_mut();
            // SAFETY: out pointers to locals; GTK gives the ranges array to the caller to free.
            unsafe {
                if call(self.text, &mut count, &mut ranges) == glib::ffi::GFALSE {
                    return Vec::new();
                }
                let found = (0..count)
                    .map(|at| {
                        let range = &*ranges.add(at);
                        (range.start, range.length)
                    })
                    .collect();
                glib::ffi::g_free(ranges.cast());
                found
            }
        }

        pub(super) fn attributes(&self, at: u32) -> Vec<(String, String)> {
            let call = self.table.get_attributes.expect("get_attributes");
            let mut count = 0;
            let mut ranges = std::ptr::null_mut();
            let mut names = std::ptr::null_mut();
            let mut values = std::ptr::null_mut();
            // SAFETY: out pointers to locals; each array is the caller's to free.
            let answered = unsafe { call(self.text, at, &mut count, &mut ranges, &mut names, &mut values) };
            // SAFETY: allocated by GLib, or null.
            unsafe { glib::ffi::g_free(ranges.cast()) };
            assert_ne!(answered, glib::ffi::GFALSE, "no attributes at {at}");
            let names = strings(names);
            assert_eq!(names.len(), count);
            names.into_iter().zip(strings(values)).collect()
        }

        pub(super) fn default_attributes(&self) -> Vec<(String, String)> {
            let call = self.table.get_default_attributes.expect("get_default_attributes");
            let mut names = std::ptr::null_mut();
            let mut values = std::ptr::null_mut();
            // SAFETY: out pointers to locals.
            unsafe { call(self.text, &mut names, &mut values) };
            strings(names).into_iter().zip(strings(values)).collect()
        }

        pub(super) fn extents(&self, start: u32, end: u32) -> Option<graphene::Rect> {
            let call = self.table.get_extents.expect("get_extents");
            let mut rect = graphene::Rect::zero();
            // SAFETY: the out rect is a local graphene_rect_t GTK writes through.
            let found = unsafe { call(self.text, start, end, rect.to_glib_none_mut().0) };
            (found != glib::ffi::GFALSE).then_some(rect)
        }

        pub(super) fn offset(&self, x: f64, y: f64) -> Option<u32> {
            let call = self.table.get_offset.expect("get_offset");
            let point = graphene::Point::new(x as f32, y as f32);
            let mut offset = 0;
            // SAFETY: the point and the out offset are locals.
            let found = unsafe { call(self.text, point.to_glib_none().0, &mut offset) };
            (found != glib::ffi::GFALSE).then_some(offset)
        }

        pub(super) fn set_caret(&self, at: u32) -> bool {
            let call = self.table.set_caret_position.expect("set_caret_position");
            // SAFETY: the view is alive.
            unsafe { call(self.text, at) != glib::ffi::GFALSE }
        }

        pub(super) fn set_selection(&self, start: usize, length: usize) -> bool {
            let call = self.table.set_selection.expect("set_selection");
            let mut range = gtk::ffi::GtkAccessibleTextRange { start, length };
            // SAFETY: one range, a local.
            unsafe { call(self.text, 0, &mut range) != glib::ffi::GFALSE }
        }
    }
}

#[gtk4::test]
fn a_tab_that_ran_a_file_offers_to_run_it_again() {
    let prompt = shown().tab;
    assert_eq!(prompt.banner_button().as_deref(), Some("_Reopen"));
    assert_eq!(prompt.status_button().as_deref(), Some("_Reopen"));

    let file = shown_tab(true).tab;
    assert_eq!(file.banner_button().as_deref(), Some("_Run Again"));
    assert_eq!(file.status_button().as_deref(), Some("_Run File"));
}
