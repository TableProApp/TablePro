use super::*;
use crate::vt::{RenderView, ScrollTarget, Terminal};

struct Screen {
    terminal: Terminal,
    view: RenderView,
    announcer: Announcer,
}

impl Screen {
    fn new(cols: u16, rows: u16) -> Self {
        let terminal = Terminal::new(cols, rows, 1000).unwrap();
        let view = RenderView::new(&terminal).unwrap();
        Self {
            terminal,
            view,
            announcer: Announcer::new(),
        }
    }

    fn write(&mut self, text: &str) -> Option<String> {
        self.terminal.write(text.as_bytes());
        self.announce()
    }

    fn announce(&mut self) -> Option<String> {
        let frame = self.view.fetch(&mut self.terminal).unwrap();
        self.announcer.announce(frame)
    }

    fn visible(&mut self) -> String {
        visible_text(self.view.fetch(&mut self.terminal).unwrap())
    }
}

#[test]
fn new_lines_are_announced_once() {
    let mut screen = Screen::new(20, 5);

    assert_eq!(screen.write("one\r\ntwo  \r\n").as_deref(), Some("one\ntwo"));
    assert_eq!(screen.announce(), None);
    assert_eq!(screen.write("three\r\n").as_deref(), Some("three"));
}

#[test]
fn neither_the_prompt_nor_the_typed_command_is_read() {
    let mut screen = Screen::new(20, 5);

    assert_eq!(screen.write("$ "), None);
    screen.announcer.note_input();
    assert_eq!(screen.write("ls"), None);
    screen.announcer.note_input();
    assert_eq!(screen.write("\r\nfile.sql\r\n$ ").as_deref(), Some("file.sql"));
}

#[test]
fn a_result_fetched_before_its_line_end_is_read_when_the_line_ends() {
    let mut screen = Screen::new(20, 5);

    assert_eq!(screen.write("result"), None);
    assert_eq!(screen.write("\r\n").as_deref(), Some("result"));
    assert_eq!(screen.announce(), None);
}

#[test]
fn a_prompt_the_user_answered_stays_unread_and_what_follows_is_read() {
    let mut screen = Screen::new(30, 5);

    assert_eq!(screen.write("Password: "), None);
    screen.announcer.note_input();

    assert_eq!(screen.write("\r\nWelcome\r\n").as_deref(), Some("Welcome"));
}

#[test]
fn a_line_finished_after_the_cursor_left_it_is_read_with_its_end() {
    let mut screen = Screen::new(30, 5);

    assert_eq!(screen.write("Copying..."), None);
    assert_eq!(screen.write(" done\r\n").as_deref(), Some("Copying... done"));
}

#[test]
fn output_that_scrolls_up_is_not_read_again() {
    let mut screen = Screen::new(10, 3);

    assert_eq!(screen.write("a\r\nb\r\n").as_deref(), Some("a\nb"));
    assert_eq!(screen.write("c\r\nd\r\n").as_deref(), Some("c\nd"));
    assert_eq!(screen.write("e\r\n").as_deref(), Some("e"));
    assert_eq!(screen.visible(), "d\ne");
}

#[test]
fn history_scrolled_back_to_is_not_announced() {
    let mut screen = Screen::new(10, 3);
    let lines: String = (0..20).map(|line| format!("l{line}\r\n")).collect();
    screen.write(&lines);

    screen.terminal.scroll_viewport(ScrollTarget::Top).unwrap();
    assert_eq!(screen.announce(), None);
    screen.terminal.scroll_viewport(ScrollTarget::Bottom).unwrap();
    assert_eq!(screen.announce(), None);
}

#[test]
fn leaving_a_full_screen_program_does_not_read_the_old_screen_again() {
    let mut screen = Screen::new(20, 4);
    assert_eq!(screen.write("row one\r\n").as_deref(), Some("row one"));

    assert_eq!(screen.write("\x1b[?1049hpager\r\n").as_deref(), Some("pager"));
    assert_eq!(screen.write("\x1b[?1049l"), None);
    assert_eq!(screen.visible(), "row one");
}

#[test]
fn lines_seen_between_two_announcements_all_wait_for_the_second() {
    let mut screen = Screen::new(10, 2);
    let mut announcer = Announcer::new();

    for line in ["x1", "x2", "x3"] {
        screen.terminal.write(format!("{line}\r\n").as_bytes());
        announcer.observe(screen.view.fetch(&mut screen.terminal).unwrap());
    }

    assert_eq!(announcer.take().as_deref(), Some("x1\nx2\nx3"));
    assert_eq!(announcer.take(), None);
}

#[test]
fn the_visible_text_is_one_trimmed_line_per_row() {
    let mut screen = Screen::new(20, 6);

    screen.write("  indented  \r\n\r\nlast\r\n");

    assert_eq!(screen.visible(), "  indented\n\nlast");
}

#[test]
fn an_owner_that_never_asks_keeps_only_the_newest_lines() {
    let mut screen = Screen::new(12, 4);
    let mut announcer = Announcer::new();

    for line in 0..5000 {
        screen.terminal.write(format!("n{line}\r\n").as_bytes());
        announcer.observe(screen.view.fetch(&mut screen.terminal).unwrap());
    }

    let text = announcer.take().unwrap();
    assert_eq!(text.lines().count(), PENDING_LIMIT);
    assert_eq!(text.lines().next(), Some("n4000"));
    assert!(announcer.seen.len() <= SEEN_LIMIT);
}

#[test]
fn a_reflow_is_not_read_as_new_output() {
    let mut screen = Screen::new(20, 4);
    assert_eq!(screen.write("first line\r\n").as_deref(), Some("first line"));

    screen.terminal.resize(30, 5, 8, 16).unwrap();
    assert_eq!(screen.announce(), None);
    assert_eq!(screen.write("second\r\n").as_deref(), Some("second"));
}
