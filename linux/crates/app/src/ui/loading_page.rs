//! What a page shows while what belongs on it is read: a spinner over a
//! title, and Stop where the read can stop.

use gtk4 as gtk;
use gtk4::gdk;
use libadwaita as adw;
use libadwaita::prelude::*;

pub(crate) fn loading_page(title: &str) -> adw::StatusPage {
    let page = adw::StatusPage::builder().title(title).build();
    show_spinner(&page, true);
    page
}

/// libadwaita draws a status page's spinner as its paintable, the size of
/// the icon it stands in for.
pub(crate) fn show_spinner(page: &adw::StatusPage, spinning: bool) {
    let spinner = spinning.then(|| adw::SpinnerPaintable::new(Some(page)).upcast::<gdk::Paintable>());
    page.set_paintable(spinner.as_ref());
}

pub(crate) fn stop_button() -> gtk::Button {
    let button = gtk::Button::builder()
        .label(crate::i18n::gettext("_Stop"))
        .use_underline(true)
        .halign(gtk::Align::Center)
        .build();
    button.add_css_class("pill");
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk4::test]
    fn a_page_spins_under_its_title_until_it_says_something_else() {
        let _ = adw::init();
        let page = loading_page("Loading Rows");

        assert_eq!(page.title(), "Loading Rows");
        assert!(
            page.paintable()
                .is_some_and(|shown| shown.is::<adw::SpinnerPaintable>())
        );

        show_spinner(&page, false);
        assert!(page.paintable().is_none());
    }
}
