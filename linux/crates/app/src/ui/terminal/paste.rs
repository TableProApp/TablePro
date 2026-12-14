use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_terminal::{PASTE_LIMIT, Session, SessionError};

use super::view::TerminalView;

const CANCEL: &str = "cancel";
const PASTE: &str = "paste";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Clipboard,
    Primary,
}

pub(crate) fn paste(view: &TerminalView, source: Source, toast: impl Fn(String) + 'static) {
    let clipboard = match source {
        Source::Clipboard => view.clipboard(),
        Source::Primary => view.primary_clipboard(),
    };
    // The session the paste was asked for: a Reopen while the clipboard answers must not get it.
    let Some(session) = view.session() else {
        return;
    };
    let view = view.downgrade();
    glib::spawn_future_local(async move {
        let text = read(&clipboard).await;
        let Some(view) = view.upgrade() else {
            return;
        };
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        send(&view, &session, text, toast).await;
    });
}

async fn read(clipboard: &gdk::Clipboard) -> Option<String> {
    match clipboard.read_text_future().await {
        Ok(text) => text.map(|text| text.to_string()),
        Err(error) => {
            tracing::debug!(%error, "nothing to paste");
            None
        }
    }
}

// The terminal decides what could run on its own: a line break, or a control character outside bracketed paste.
async fn send(view: &TerminalView, session: &Session, text: String, toast: impl Fn(String)) {
    match session.paste(&text, false) {
        Ok(()) => view.follow_input(session),
        Err(SessionError::Closed) => {}
        Err(SessionError::Paste(_)) => {
            if !confirm(view, &text).await {
                return;
            }
            match session.paste(&text, true) {
                Ok(()) => view.follow_input(session),
                Err(error) => refused(&error, &toast),
            }
        }
        Err(error) => refused(&error, &toast),
    }
}

fn refused(error: &SessionError, toast: &impl Fn(String)) {
    match error {
        SessionError::PasteTooLarge { .. } => toast(crate::i18n::gettext_f(
            "The text is over {limit} MB, too much to paste at once",
            &[("limit", &(PASTE_LIMIT / (1024 * 1024)).to_string())],
        )),
        SessionError::InputFull { .. } => toast(crate::i18n::gettext(
            "The program has not read what was sent before. Wait, then paste again",
        )),
        SessionError::Closed => {}
        other => tracing::debug!(code = other.code(), "the paste did not reach the program"),
    }
}

pub(crate) fn dialog(text: &str) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some(&crate::i18n::gettext("Paste Text That Runs Commands?")),
        Some(&crate::i18n::gettext(
            "The text holds a line break or a control character, so the program may run it as soon as it arrives.",
        )),
    );
    dialog.set_heading_use_markup(false);
    dialog.set_body_use_markup(false);
    dialog.add_response(CANCEL, &crate::i18n::gettext("_Cancel"));
    dialog.add_response(PASTE, &crate::i18n::gettext("_Paste"));
    dialog.set_response_appearance(PASTE, adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    let preview = gtk::Label::new(Some(&preview(text)));
    preview.add_css_class("monospace");
    preview.set_wrap(true);
    preview.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    preview.set_xalign(0.0);
    preview.set_selectable(true);
    dialog.set_extra_child(Some(&preview));
    dialog
}

// Enough of the text to recognise it, with its control characters shown rather than acted on.
fn preview(text: &str) -> String {
    const SHOWN: usize = 400;
    let mut shown: String = text
        .chars()
        .take(SHOWN)
        .map(|character| match character {
            '\n' => '\u{21b5}',
            character if character.is_control() => '\u{fffd}',
            character => character,
        })
        .collect();
    if text.chars().count() > SHOWN {
        shown.push('\u{2026}');
    }
    shown
}

async fn confirm(view: &TerminalView, text: &str) -> bool {
    let dialog = dialog(text);
    crate::workspace::respond(&dialog, view.upcast_ref()).await == PASTE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_shows_line_breaks_and_hides_control_characters() {
        assert_eq!(preview("ls\nrm -rf x\u{1b}"), "ls\u{21b5}rm -rf x\u{fffd}");
    }

    #[test]
    fn a_long_preview_is_cut() {
        let shown = preview(&"a".repeat(1000));

        assert_eq!(shown.chars().count(), 401);
        assert!(shown.ends_with('\u{2026}'));
    }

    #[gtk4::test]
    fn the_dialog_asks_before_it_pastes() {
        let dialog = dialog("echo hi\n");

        assert_eq!(dialog.heading().as_deref(), Some("Paste Text That Runs Commands?"));
        assert_eq!(dialog.close_response(), CANCEL);
        assert_eq!(dialog.default_response().as_deref(), Some(CANCEL));
        assert_eq!(dialog.response_appearance(PASTE), adw::ResponseAppearance::Destructive);
    }
}
