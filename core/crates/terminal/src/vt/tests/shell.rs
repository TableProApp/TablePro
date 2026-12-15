use std::time::{Duration, Instant};

use super::*;
use crate::vt::effects::NotificationBudget;

fn focused(cols: u16, rows: u16) -> Terminal {
    let mut terminal = terminal(cols, rows);
    terminal.set_focused(true);
    terminal
}

fn clipboard(text: &str, primary: bool) -> Effect {
    Effect::ClipboardWrite {
        text: text.into(),
        primary,
    }
}

fn notification(title: &str, body: &str) -> Effect {
    Effect::Notification {
        title: title.into(),
        body: body.into(),
    }
}

#[test]
fn a_clipboard_write_needs_the_keyboard_focus() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]52;c;aGk=\x07");
    assert_eq!(terminal.take_effects(), []);

    terminal.set_focused(true);
    terminal.write(b"\x1b]52;c;aGk=\x07");
    assert_eq!(terminal.take_effects(), [clipboard("hi", false)]);

    terminal.set_focused(false);
    terminal.write(b"\x1b]52;c;aGk=\x07");
    assert_eq!(terminal.take_effects(), []);
}

#[test]
fn every_write_form_names_its_target() {
    let mut terminal = focused(20, 5);

    terminal.write(b"\x1b]52;;aGk=\x07\x1b]52;p;aGk=\x07\x1b]52;s;aGk=\x07\x1b]1337;Copy=:aGk=\x07");

    assert_eq!(
        terminal.take_effects(),
        [
            clipboard("hi", false),
            clipboard("hi", true),
            clipboard("hi", true),
            clipboard("hi", false),
        ]
    );
}

#[test]
fn a_clear_a_read_and_text_that_is_not_utf8_change_nothing() {
    let mut terminal = focused(20, 5);

    terminal.write(b"\x1b]52;c;\x07");
    terminal.write(b"\x1b]52;c;?\x07");
    terminal.write(b"\x1b]52;c;/w==\x07");

    assert_eq!(terminal.take_effects(), []);
}

// An OSC 5522 write of one text/plain representation, its MIME type and data in base64.
fn osc_5522_write(data: &str) -> Vec<u8> {
    format!(
        "\x1b]5522;type=write\x1b\\\x1b]5522;type=wdata:mime=dGV4dC9wbGFpbg==;{data}\x1b\\\x1b]5522;type=wdata\x1b\\"
    )
    .into_bytes()
}

fn replied(effects: &[Effect], status: &str) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::WritePty(bytes) if String::from_utf8_lossy(bytes).contains(&format!("status={status}")))
    })
}

#[test]
fn an_osc_5522_write_is_held_to_the_same_rules_and_told_the_result() {
    let mut terminal = terminal(20, 5);

    terminal.write(&osc_5522_write("aGk="));
    let refused = terminal.take_effects();
    assert!(!refused.contains(&clipboard("hi", false)));
    assert!(replied(&refused, "EPERM"), "{refused:?}");

    terminal.set_focused(true);
    terminal.write(&osc_5522_write("aGk="));
    let accepted = terminal.take_effects();
    assert!(accepted.contains(&clipboard("hi", false)), "{accepted:?}");
    assert!(replied(&accepted, "DONE"), "{accepted:?}");

    terminal.write(&osc_5522_write(""));
    let empty = terminal.take_effects();
    assert!(!empty.contains(&clipboard("", false)), "{empty:?}");
}

#[test]
fn an_osc_5522_read_gets_no_data() {
    let mut terminal = focused(20, 5);

    terminal.write(b"\x1b]5522;type=read;dGV4dC9wbGFpbg==\x1b\\");

    let effects = terminal.take_effects();
    assert!(!replied(&effects, "DATA") && !replied(&effects, "OK"), "{effects:?}");
}

#[test]
fn a_write_past_the_limit_is_refused_whole() {
    let mut terminal = focused(20, 5);
    // Each QUFB decodes to three bytes of text.
    let fits = CLIPBOARD_LIMIT / 3;
    let sequence = |quads: usize| [b"\x1b]52;c;".as_slice(), &b"QUFB".repeat(quads), b"\x07"].concat();

    terminal.write(&sequence(fits));
    let accepted = terminal.take_effects();
    assert!(matches!(
        accepted.as_slice(),
        [Effect::ClipboardWrite { text, primary: false }] if text.len() == fits * 3
    ));

    terminal.write(&sequence(fits + 1));
    assert_eq!(terminal.take_effects(), []);
}

#[test]
fn osc_9_and_osc_777_raise_a_notification() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]9;build done\x07\x1b]777;notify;Tests;all passed\x07");

    assert_eq!(
        terminal.take_effects(),
        [notification("", "build done"), notification("Tests", "all passed")]
    );
}

#[test]
fn progress_and_working_directory_reports_are_not_notifications() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]9;4;1;50\x07\x1b]9;9;/tmp\x07");

    assert_eq!(terminal.take_effects(), [Effect::WorkingDirectory("/tmp".into())]);
}

#[test]
fn control_characters_are_removed_and_an_empty_notification_is_dropped() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]9;a\x7fb\xc2\x85c\x07\x1b]777;notify; ; \x07");

    assert_eq!(terminal.take_effects(), [notification("", "ab c")]);
}

#[test]
fn a_burst_of_notifications_is_cut_at_the_budget() {
    let mut terminal = terminal(20, 5);

    for _ in 0..NOTIFICATION_BURST + 2 {
        terminal.write(b"\x1b]9;tick\x07");
    }

    assert_eq!(terminal.take_effects().len(), NOTIFICATION_BURST);
}

#[test]
fn the_budget_refills_as_the_window_moves() {
    let mut budget = NotificationBudget::default();
    let start = Instant::now();
    let second = Duration::from_secs(1);

    assert!(budget.admit(start));
    for _ in 1..NOTIFICATION_BURST {
        assert!(budget.admit(start + second));
    }
    assert!(!budget.admit(start + second));
    assert!(!budget.admit(start + NOTIFICATION_WINDOW - second));
    assert!(budget.admit(start + NOTIFICATION_WINDOW));
    assert!(!budget.admit(start + NOTIFICATION_WINDOW));
}

const FIRST: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07file1\r\nfile2\r\n\x1b]133;D;0\x07";
const SILENT: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07cd\r\n\x1b]133;C\x07\x1b]133;D;0\x07";
const LAST: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07seq\r\n\x1b]133;C\x07one\r\ntwo\r\nthree\r\n\x1b]133;D;1\x07";
const PROMPT: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07";

#[test]
fn without_marks_there_is_nothing_to_jump_to_or_select() {
    let mut terminal = terminal(20, 6);

    terminal.write(b"$ ls\r\nfile1\r\nfile2\r\n$ ");

    assert!(!terminal.has_prompt_marks());
    assert!(!terminal.select_last_output().expect("select"));
    assert!(!terminal.has_selection());
}

#[test]
fn at_a_prompt_the_last_command_s_output_is_selected() {
    let mut terminal = terminal(20, 6);

    terminal.write(&[FIRST, SILENT, LAST, PROMPT].concat());

    assert!(terminal.has_prompt_marks());
    assert!(terminal.select_last_output().expect("select"));
    assert_eq!(terminal.selection_text().as_deref(), Some("one\ntwo\nthree"));
}

#[test]
fn a_command_that_printed_nothing_selects_nothing() {
    let mut terminal = terminal(20, 6);

    terminal.write(&[FIRST, SILENT, PROMPT].concat());

    assert!(!terminal.select_last_output().expect("select"));
    assert!(!terminal.has_selection());
}

#[test]
fn a_running_command_s_output_so_far_is_selected() {
    let mut terminal = terminal(20, 6);

    terminal.write(b"\x1b]133;A\x07$ \x1b]133;B\x07make\r\n\x1b]133;C\x07");
    assert!(!terminal.select_last_output().expect("select"));

    terminal.write(b"step1\r\nstep2\r\n");
    assert!(terminal.select_last_output().expect("select"));
    assert_eq!(terminal.selection_text().as_deref(), Some("step1\nstep2"));
}

#[test]
fn a_two_line_prompt_and_wrapped_input_are_passed_over() {
    let mut terminal = terminal(10, 8);

    terminal.write(b"\x1b]133;A\x07user@host\r\n$ \x1b]133;B\x07echo 0123456789abc\r\n\x1b]133;C\x07out\r\n");
    terminal.write(b"\x1b]133;D;0\x07\x1b]133;A\x07user@host\r\n$ \x1b]133;B\x07");

    assert!(terminal.select_last_output().expect("select"));
    assert_eq!(terminal.selection_text().as_deref(), Some("out"));
}

#[test]
fn a_full_reset_forgets_the_prompts() {
    let mut terminal = terminal(20, 6);

    terminal.write(&[FIRST, PROMPT].concat());
    terminal.write(b"\x1bc");
    assert!(!terminal.has_prompt_marks());

    terminal.write(PROMPT);
    assert!(terminal.has_prompt_marks());
}

#[test]
fn the_alternate_screen_has_no_prompts() {
    let mut terminal = terminal(20, 6);

    terminal.write(&[FIRST, PROMPT].concat());
    terminal.write(b"\x1b[?1049h");

    assert!(!terminal.has_prompt_marks());
    assert!(!terminal.select_last_output().expect("select"));
}

#[test]
fn a_prompt_jump_puts_that_prompt_at_the_top() {
    let mut terminal = terminal(20, 4);

    terminal.write(&[FIRST, LAST, PROMPT].concat());
    terminal.scroll_viewport(ScrollTarget::Prompt(-1)).expect("scroll");

    assert_eq!(viewport_lines(&mut terminal).first().map(String::as_str), Some("$ seq"));
}
