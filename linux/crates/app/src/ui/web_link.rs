// What the app opens from text it did not write, a reply's link or a terminal program's: a web page over http or
// https. A file, a share or an app's own scheme could start something the user did not mean to, so it is only ever
// copied.

use gtk4::glib;
#[cfg(feature = "terminal")]
use gtk4::{gio, prelude::*};

// GLib takes a host with a space or a control character in it, which no address has.
pub(crate) fn openable(uri: &str) -> bool {
    if uri
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return false;
    }
    // Encoded, so a path or query that is not UTF-8 once decoded, as %E9 is, still parses.
    let Ok(parsed) = glib::Uri::parse(uri, glib::UriFlags::ENCODED) else {
        return false;
    };
    let web = ["http", "https"]
        .iter()
        .any(|scheme| parsed.scheme().eq_ignore_ascii_case(scheme));
    let host_ok = parsed.host().is_some_and(|host| {
        !host.is_empty()
            && host
                .chars()
                .all(|character| character.is_alphanumeric() || matches!(character, '-' | '.' | '_' | ':'))
    });
    web && host_ok
}

// False, and nothing opens, for a link `openable` refuses. A desktop that then fails to open it rings the widget's
// bell, as a refusal does.
#[cfg(feature = "terminal")]
pub(crate) fn open(widget: &impl IsA<gtk4::Widget>, uri: &str) -> bool {
    if !openable(uri) {
        return false;
    }
    let window = widget.root().and_downcast::<gtk4::Window>();
    let asked = widget.upcast_ref::<gtk4::Widget>().downgrade();
    gtk4::UriLauncher::new(uri).launch(window.as_ref(), gio::Cancellable::NONE, move |launched| {
        // The address stays out of the log: a program's link can carry a token.
        if let Err(error) = launched {
            tracing::warn!(%error, "the link was not opened");
            if let Some(widget) = asked.upgrade() {
                widget.error_bell();
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_web_page_with_a_host_opens() {
        for uri in [
            "https://example.com",
            "http://example.com/a?b=1",
            "HTTPS://Example.com/x",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080/",
            "https://example.com/search?q=caf%E9",
        ] {
            assert!(openable(uri), "{uri}");
        }
        for uri in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "mailto:me@example.com",
            "javascript:alert(1)",
            "tablepro://connect",
            "https://",
            "https:example.com",
            "https://exa mple.com/",
            "https://example.com/a b",
            "https://example.com/\u{7}",
            "https://exa<mple.com/",
            "example.com",
            "",
        ] {
            assert!(!openable(uri), "{uri}");
        }
    }
}
