use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_account::support::{Referrer, SupportPage, page_url};

use super::TableProApplication;
use super::app_actions::open_page;
use crate::i18n::gettext;

const CLOSE: &str = "close";
const SPONSOR: &str = "sponsor";
const BUY: &str = "buy";

// A dialog, where the ask is a toast: it opens only from a click on its menu item, the deliberate action the GNOME
// HIG requires before any dialog.
fn support_dialog(has_paid: bool) -> adw::AlertDialog {
    let (first, second) = match has_paid {
        false => (
            gettext(
                "TablePro takes no funding, sells no data, and has no investors to answer to. Licenses are the whole \
                 business model.",
            ),
            gettext(
                "The app stays free, all of it, at work too. If TablePro saves you time, please buy a license. It is \
                 a request, not a condition, and it pays for the next release.",
            ),
        ),
        true => (
            gettext("Thanks. Your license is what pays for the next release."),
            gettext(
                "TablePro takes no funding and sells no data. If you want to do more, sponsorship goes to the same \
                 place.",
            ),
        ),
    };
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Support TablePro")),
        Some(&format!("{first}\n\n{second}")),
    );
    dialog.add_response(CLOSE, &gettext("_Close"));
    dialog.add_response(SPONSOR, &gettext("_Sponsor on GitHub"));
    if !has_paid {
        dialog.add_response(BUY, &gettext("_Buy a License"));
        dialog.set_response_appearance(BUY, adw::ResponseAppearance::Suggested);
    }
    dialog.set_default_response(Some(CLOSE));
    dialog.set_close_response(CLOSE);
    dialog
}

// app.support's target is the referrer code of the place it opened from, which the site counts.
pub(super) fn referrer_of(target: Option<&glib::Variant>) -> Referrer {
    let code = target.and_then(glib::Variant::str);
    [Referrer::Welcome, Referrer::Sidebar]
        .into_iter()
        .find(|referrer| code == Some(referrer.code().as_str()))
        .unwrap_or(Referrer::Support)
}

pub(super) fn present_support(app: &TableProApplication, referrer: Referrer) {
    let Some(services) = app.services() else {
        return;
    };
    // Until the account has restored, the person reads as not having paid: here that only offers Buy a License,
    // which they can pass over, where the ask would interrupt them.
    let account = services.account();
    let dialog = support_dialog(account.has_paid().unwrap_or(false));
    let telemetry = services.telemetry();
    let app_ref = app.downgrade();
    dialog.connect_response(None, move |_, response| {
        let Some(app) = app_ref.upgrade() else {
            return;
        };
        match response {
            BUY => {
                telemetry.upgrade_clicked(&referrer.code());
                open_page(&app, &account.purchase(&referrer).url);
            }
            SPONSOR => open_page(&app, &page_url(SupportPage::Sponsors, &referrer)),
            _ => {}
        }
    });
    dialog.present(app.active_window().as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn responses(dialog: &adw::AlertDialog) -> Vec<&'static str> {
        [CLOSE, SPONSOR, BUY]
            .into_iter()
            .filter(|response| dialog.has_response(response))
            .collect()
    }

    #[gtk4::test]
    fn someone_who_has_not_paid_is_offered_a_license_and_sponsorship() {
        adw::init().expect("libadwaita initialises under the test backend");

        let dialog = support_dialog(false);

        assert_eq!(dialog.heading().as_deref(), Some("Support TablePro"));
        assert!(
            dialog
                .body()
                .starts_with("TablePro takes no funding, sells no data, and has no investors to answer to."),
            "{}",
            dialog.body()
        );
        assert_eq!(responses(&dialog), [CLOSE, SPONSOR, BUY]);
        assert_eq!(dialog.response_appearance(BUY), adw::ResponseAppearance::Suggested);
        assert_eq!(dialog.close_response(), CLOSE);
    }

    #[gtk4::test]
    fn someone_who_paid_is_thanked_and_offered_sponsorship_only() {
        adw::init().expect("libadwaita initialises under the test backend");

        let dialog = support_dialog(true);

        assert!(dialog.body().starts_with("Thanks. Your license"), "{}", dialog.body());
        assert_eq!(responses(&dialog), [CLOSE, SPONSOR]);
        assert_eq!(dialog.close_response(), CLOSE);
    }

    #[test]
    fn each_place_that_opens_the_dialog_tells_the_site_where_it_was() {
        let opened_from = |code: &str| referrer_of(Some(&code.to_variant()));

        assert_eq!(opened_from("app-support"), Referrer::Support);
        assert_eq!(opened_from("app-welcome"), Referrer::Welcome);
        assert_eq!(opened_from("app-sidebar"), Referrer::Sidebar);
        assert_eq!(referrer_of(None), Referrer::Support);
    }
}
