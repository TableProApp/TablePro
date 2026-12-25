use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;

use super::super::tests::{WAIT, screen_text, sh, shown, started};
use super::folder_within;
use crate::test_support::{finish_on_main, wait_until};
use crate::ui::terminal::{TerminalState, TerminalTab};

// "copied" and "marked" in base64, each written once the test presses Return: a write from before the view had the
// session is refused by the core.
const COPIES: &str = "stty -echo; echo ready; read line; printf '\\033]52;c;Y29waWVk\\007'; \
                      printf '\\033]52;p;bWFya2Vk\\007'; echo done; sleep 30";

fn text_of(clipboard: &gtk::gdk::Clipboard) -> Option<String> {
    let clipboard = clipboard.clone();
    finish_on_main(WAIT, async move { clipboard.read_text_future().await })
        .expect("the clipboard to answer")
        .ok()
        .flatten()
        .map(|text| text.to_string())
}

// The screen says so once the program has written: its title comes after both writes in the same stream.
fn copy_from_the_program(tab: &TerminalTab) {
    started(tab, sh(COPIES));
    wait_until(WAIT, || screen_text(tab).contains("ready")).expect("the program");
    let session = tab.view().session().expect("a session");
    assert!(session.write_text("\r"));
    wait_until(WAIT, || screen_text(tab).contains("done")).expect("the writes");
    crate::test_support::drain_main_context();
}

#[gtk4::test]
fn a_program_s_copy_lands_on_both_clipboards_while_the_tab_has_the_keyboard() {
    let shown = shown();
    let view = shown.tab.view();
    wait_until(WAIT, || view.is_mapped()).expect("the terminal on screen");
    view.grab_focus();
    view.set_window_active_for_test(true);

    copy_from_the_program(&shown.tab);

    assert_eq!(text_of(&view.clipboard()).as_deref(), Some("copied"));
    assert_eq!(text_of(&view.primary_clipboard()).as_deref(), Some("marked"));

    // A second program in the same tab, which had the keyboard all along, as through a Reopen.
    view.clipboard().set_text("before");
    copy_from_the_program(&shown.tab);
    assert_eq!(text_of(&view.clipboard()).as_deref(), Some("copied"));
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_copy_from_a_window_behind_another_is_dropped() {
    let shown = shown();
    let view = shown.tab.view();
    wait_until(WAIT, || view.is_mapped()).expect("the terminal on screen");
    view.clipboard().set_text("before");
    view.grab_focus();
    view.set_window_active_for_test(false);

    copy_from_the_program(&shown.tab);

    assert_eq!(text_of(&view.clipboard()).as_deref(), Some("before"));
    shown.tab.shutdown();
}

// Two commands with their prompts marked, the first long enough to scroll its prompt away.
const PROMPTS: &str = "mark() { printf '\\033]133;%s\\007' \"$1\"; }; \
                       mark A; printf 'one$ '; mark B; echo first; mark C; \
                       i=1; while [ $i -le 60 ]; do echo line-$i; i=$((i + 1)); done; mark D; \
                       mark A; printf 'two$ '; mark B; echo second; mark C; echo answer; mark D; \
                       mark A; printf 'three$ '; mark B; sleep 30";

#[gtk4::test]
fn the_prompts_are_jumped_between_and_the_last_output_is_selected() {
    let shown = shown();
    let view = shown.tab.view();
    started(&shown.tab, sh(PROMPTS));
    wait_until(WAIT, || screen_text(&shown.tab).contains("three$")).expect("the last prompt");
    let top = || {
        let text = screen_text(&shown.tab);
        text.lines().next().unwrap_or_default().trim().to_owned()
    };

    shown.tab.activate_for_test("select-output");
    let selected = view.session().and_then(|session| session.selection_text());
    assert_eq!(selected.as_deref().map(str::trim), Some("answer"));

    shown.tab.activate_for_test("previous-prompt");
    assert_eq!(top(), "one$ first");
    shown.tab.activate_for_test("next-prompt");
    assert_ne!(top(), "one$ first");
    shown.tab.shutdown();
}

#[gtk4::test]
fn the_menu_offers_the_prompts_only_while_the_shell_marks_them() {
    let commands = [
        "terminal.select-output",
        "terminal.previous-prompt",
        "terminal.next-prompt",
    ];
    let offered = |tab: &TerminalTab| -> Vec<String> {
        tab.menu_at(20.0, 20.0)
            .into_iter()
            .filter(|(action, enabled)| *enabled && commands.contains(&action.as_str()))
            .map(|(action, _)| action)
            .collect()
    };
    let shown = shown();

    started(&shown.tab, sh("echo plain; sleep 30"));
    wait_until(WAIT, || screen_text(&shown.tab).contains("plain")).expect("the output");
    assert!(offered(&shown.tab).is_empty());

    started(&shown.tab, sh(PROMPTS));
    wait_until(WAIT, || screen_text(&shown.tab).contains("three$")).expect("the last prompt");
    assert_eq!(offered(&shown.tab), commands);
    shown.tab.shutdown();
}

#[gtk4::test]
fn the_jump_keys_stay_the_program_s_until_a_prompt_is_marked() {
    let shown = shown();
    let view = shown.tab.view();
    let held = gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::SHIFT_MASK;

    started(&shown.tab, sh("echo plain; sleep 30"));
    wait_until(WAIT, || screen_text(&shown.tab).contains("plain")).expect("the output");
    assert!(!view.jumps_for_test(gtk::gdk::Key::Left, held));

    started(&shown.tab, sh(PROMPTS));
    wait_until(WAIT, || screen_text(&shown.tab).contains("three$")).expect("the last prompt");
    assert!(view.jumps_for_test(gtk::gdk::Key::Left, held));
    assert!(view.jumps_for_test(gtk::gdk::Key::KP_Right, held));
    assert!(!view.jumps_for_test(gtk::gdk::Key::Left, gtk::gdk::ModifierType::SHIFT_MASK));
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_program_s_notification_reaches_the_tab_with_its_title() {
    let shown = shown();
    let heard: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let seen = Rc::clone(&heard);
    shown.tab.connect_notification(move |_, title, body| {
        seen.borrow_mut().push((title.to_owned(), body.to_owned()));
    });

    started(
        &shown.tab,
        sh("printf '\\033]9;made\\007\\033]777;notify;Build;done\\007'; sleep 30"),
    );

    wait_until(WAIT, || heard.borrow().len() == 2).expect("both messages");
    assert_eq!(
        heard.borrow().as_slice(),
        [
            (String::new(), "made".to_owned()),
            ("Build".to_owned(), "done".to_owned())
        ]
    );
    shown.tab.shutdown();
}

#[gtk4::test]
fn a_folder_that_does_not_answer_is_not_waited_for() {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let folder = finish_on_main(
        WAIT,
        folder_within(Duration::from_millis(50), move || {
            let _ = held.recv_timeout(WAIT);
            Some(PathBuf::from("/late"))
        }),
    );
    assert_eq!(folder.expect("an answer"), None);
    drop(release);

    let folder = finish_on_main(WAIT, folder_within(WAIT, || Some(PathBuf::from("/here"))));
    assert_eq!(folder.expect("an answer"), Some(PathBuf::from("/here")));
}

// The button that had the keyboard is hidden on the next page, both straight from a refusal and after a start that put
// the terminal back for a moment.
#[gtk4::test]
fn a_reopen_that_finds_no_host_access_leaves_the_keyboard_on_the_page() {
    for restarted in [false, true] {
        let shown = shown();
        let view = shown.tab.view();
        wait_until(WAIT, || view.is_mapped()).expect("the terminal on screen");
        view.grab_focus();
        shown.tab.show_state(TerminalState::Refused {
            title: "Could Not Open psql".to_owned(),
            description: String::new(),
        });
        let focused = || shown.tab.root().and_then(|root| root.focus());
        assert!(
            focused().is_some_and(|focus| focus.is::<gtk::Button>()),
            "Reopen has the keyboard"
        );
        if restarted {
            started(&shown.tab, sh("sleep 30"));
        }

        shown.tab.show_state(TerminalState::NoHostAccess);

        let focus = focused().expect("a widget with the keyboard");
        assert!(focus.is_ancestor(&shown.tab), "{focus:?} is outside the tab");
        assert!(focus.is_mapped(), "{focus:?} is hidden");
        shown.tab.shutdown();
    }
}
