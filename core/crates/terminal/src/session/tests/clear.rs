use super::*;
use crate::vt::{Clear, KeyOptions, TextRange};

fn screen() -> Screen {
    Screen::new(Terminal::new(20, 4, 1_000).unwrap(), KeyOptions::default())
}

fn lines(screen: &mut Screen) -> Vec<String> {
    screen
        .terminal
        .text(TextRange::Viewport)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_clear_asked_while_a_program_leaves_the_alternate_screen_never_reaches_the_primary_one() {
    let mut screen = screen();
    screen.output(b"shell\r\n$ \x1b[?1049h\x1b[Hfull\x1b[?1049");

    assert_eq!(screen.clear(), Clear::AlternateScreen);

    assert_eq!(screen.output(b"l"), None);
    assert_eq!(lines(&mut screen), ["shell", "$"]);
}

#[test]
fn a_clear_that_waited_reports_the_scrollback_only_clear_it_became() {
    let mut screen = screen();
    for line in 0..10 {
        screen.output(format!("l{line}\r\n").as_bytes());
    }
    screen.output(b"$ \x1b[?6");

    assert_eq!(screen.clear(), Clear::MidSequence);

    assert_eq!(screen.output(b"h"), Some(Clear::ScrollbackOnly));
    assert_eq!(screen.terminal.scrollbar().total, 4);
    assert_eq!(lines(&mut screen), ["l7", "l8", "l9", "$"]);
    assert_eq!(screen.output(b"more"), None);
}

#[test]
fn a_clear_that_waited_while_a_program_entered_the_alternate_screen_does_nothing() {
    let mut screen = screen();
    screen.output(b"shell\r\n\x1b[?1049");

    assert_eq!(screen.clear(), Clear::MidSequence);

    assert_eq!(screen.output(b"h\x1b[Hfull"), Some(Clear::AlternateScreen));
    assert_eq!(lines(&mut screen), ["full"]);
    assert_eq!(screen.end_output(), None);
}

#[test]
fn a_clear_waiting_when_the_output_ends_runs_then() {
    let mut screen = screen();
    for line in 0..10 {
        screen.output(format!("l{line}\r\n").as_bytes());
    }
    screen.output(b"$ \x1b[3");

    assert_eq!(screen.clear(), Clear::MidSequence);

    assert_eq!(screen.end_output(), Some(Clear::Done));
    assert_eq!(lines(&mut screen), ["$"]);
}
