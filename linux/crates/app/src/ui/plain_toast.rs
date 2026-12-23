use gtk4::prelude::*;
use libadwaita as adw;

/// Toast text carries file names, column names, paths and server
/// messages, which an `&` or `<` would break as markup, leaving an
/// empty toast. A toast of one sentence has no period, and many of
/// these messages are also a dialog's body, which has one.
pub(crate) fn plain_toast(message: &str) -> adw::Toast {
    let toast = adw::Toast::new(without_only_period(message));
    toast.set_use_markup(false);
    toast
}

fn without_only_period(message: &str) -> &str {
    match message.strip_suffix('.') {
        Some(sentence)
            if !sentence.ends_with('.') && ![". ", "? ", "! ", "\n"].iter().any(|end| sentence.contains(end)) =>
        {
            sentence
        }
        _ => message,
    }
}

/// For a toast on an overlay that a window's page may own, such as the workspace's or the picker's, so the window
/// can let it past the license ask, which stays until dismissed. A tab's or a dialog's own overlay never shows the
/// ask and takes its toasts directly.
pub(crate) fn add_page_toast(overlay: &adw::ToastOverlay, toast: adw::Toast) {
    match overlay.root().and_downcast::<crate::ui::SessionWindow>() {
        Some(window) => window.add_toast_to(overlay, toast),
        None => overlay.add_toast(toast),
    }
}

#[cfg(test)]
mod tests {
    use super::{plain_toast, without_only_period};
    use crate::test_support::rust_sources;

    #[gtk4::test]
    fn a_toast_shows_its_text_as_written() {
        let text = "ssh-keygen could not open /home/a&b/<known_hosts>";

        let toast = plain_toast(text);

        assert!(!toast.uses_markup());
        assert_eq!(toast.title().as_deref(), Some(text));
    }

    #[test]
    fn a_toast_of_one_sentence_loses_its_period() {
        for (message, shown) in [
            ("The connection was deleted.", "The connection was deleted"),
            ("Saved shop.db.", "Saved shop.db"),
            ("Copied to clipboard", "Copied to clipboard"),
            ("The file moved. Open it again.", "The file moved. Open it again."),
            ("Still connecting...", "Still connecting..."),
            ("Still connecting…", "Still connecting…"),
            ("", ""),
        ] {
            assert_eq!(without_only_period(message), shown);
        }
    }

    #[gtk4::test]
    fn a_toast_is_built_without_the_period() {
        let toast = plain_toast("The connection was deleted.");

        assert_eq!(toast.title().as_deref(), Some("The connection was deleted"));
    }

    /// Every toast is plain text, so a name with an `&` in it still
    /// shows.
    #[test]
    fn every_toast_is_built_as_plain_text() {
        let mut offenders = Vec::new();
        for (path, text) in rust_sources() {
            if path.ends_with("ui/plain_toast.rs") {
                continue;
            }
            if text.contains("adw::Toast::new(") {
                offenders.push(format!("{path}: adw::Toast::new"));
            }
            for (start, _) in text.match_indices("Toast::builder()") {
                let chain = &text[start..];
                let chain = &chain[..chain.find(".build()").unwrap_or(chain.len())];
                if !chain.contains(".use_markup(false)") {
                    offenders.push(format!("{path}: a Toast::builder() without use_markup(false)"));
                }
            }
        }
        assert!(offenders.is_empty(), "build toasts with plain_toast: {offenders:#?}");
    }
}
