use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita::prelude::*;
use tablepro_account::support::{AskAnswer, Purchase, Referrer};
use uuid::Uuid;

use super::TableProApplication;
use super::about_dialog::build_about_dialog;
use super::support_dialog::{present_support, referrer_of};
use crate::runtime::DeliverInput;
use crate::ui::{PreferencesDialog, SessionWindowInput};

const DOCS_URL: &str = "https://docs.tablepro.app";

pub fn install_app_actions(app: &TableProApplication) {
    let new_window = gio::ActionEntry::builder("new-window")
        .activate(|app: &TableProApplication, _, _| app.open_launch_windows())
        .build();
    let quit = gio::ActionEntry::builder("quit")
        .activate(|app: &TableProApplication, _, _| app.request_quit())
        .build();
    let preferences = gio::ActionEntry::builder("preferences")
        .activate(|app: &TableProApplication, _, _| present_preferences(app))
        .build();
    let about = gio::ActionEntry::builder("about")
        .activate(|app: &TableProApplication, _, _| present_about(app))
        .build();
    let shortcuts = gio::ActionEntry::builder("shortcuts")
        .activate(|app: &TableProApplication, _, _| present_shortcuts(app))
        .build();
    let help = gio::ActionEntry::builder("help")
        .activate(|app: &TableProApplication, _, _| open_page(app, DOCS_URL))
        .build();
    // The license ask's Buy a License.
    let buy_license = gio::ActionEntry::builder("buy-license")
        .activate(|app: &TableProApplication, _, _| open_purchase(app))
        .build();
    // Support TablePro: the primary menu's item, the ask a person can find whenever they look for it, the link at the
    // foot of the picker and the heart in the sidebar header.
    let support = gio::ActionEntry::builder("support")
        .parameter_type(Some(&String::static_variant_type()))
        .activate(|app: &TableProApplication, _, target| present_support(app, referrer_of(target)))
        .build();
    let shared_links = gio::ActionEntry::builder("manage-shared-links")
        .activate(|app: &TableProApplication, _, _| open_shared_links(app))
        .build();
    // A notification's default action, with the window and the tab it
    // is about.
    let focus_tab = gio::ActionEntry::builder("focus-tab")
        .parameter_type(Some(&<(u32, String)>::static_variant_type()))
        .activate(|app: &TableProApplication, _, target| focus_tab(app, target))
        .build();
    app.add_action_entries([
        new_window,
        quit,
        preferences,
        about,
        shortcuts,
        help,
        buy_license,
        support,
        shared_links,
        focus_tab,
    ]);
}

/// Bring the tab forward in its window. A notification can outlive both,
/// and is clicked after a restart too, so one that names neither brings
/// TablePro forward instead.
fn focus_tab(app: &TableProApplication, target: Option<&glib::Variant>) {
    let named = target
        .and_then(|target| target.get::<(u32, String)>())
        .and_then(|(window_id, tab)| Some((window_id, Uuid::parse_str(&tab).ok()?)));
    let sender = named.and_then(|(window_id, tab)| Some((window_id, tab, app.imp().windows.sender(window_id)?)));
    match sender {
        Some((window_id, tab, sender)) => {
            sender.deliver(SessionWindowInput::FocusTab(tab));
            app.present_window(window_id);
        }
        None => {
            tracing::warn!(?target, "a notification named a window or tab that is gone");
            match app.active_window() {
                Some(window) => window.present(),
                None => app.activate(),
            }
        }
    }
}

fn present_preferences(app: &TableProApplication) {
    let Some(services) = app.services() else {
        return;
    };
    PreferencesDialog::new(
        &services.settings,
        &services.storage,
        services.history(),
        &services.tasks,
        services.file_revealer.clone(),
        services.mcp(),
        services.ai.clone(),
        services.account(),
        services.telemetry(),
        services.policy().watch(),
    )
    .present(app.active_window().as_ref());
}

fn open_purchase(app: &TableProApplication) {
    let purchase = match app.services() {
        Some(services) => {
            let telemetry = services.telemetry();
            telemetry.support_ask_answered(AskAnswer::Buy);
            telemetry.upgrade_clicked(&Referrer::Ask.code());
            services.account().purchase(&Referrer::Ask)
        }
        None => Purchase::signed_out(&Referrer::Ask),
    };
    open_page(app, &purchase.url);
}

pub(super) fn open_page(app: &TableProApplication, uri: &str) {
    let shown = uri.to_owned();
    gtk4::UriLauncher::new(uri).launch(app.active_window().as_ref(), gio::Cancellable::NONE, move |launched| {
        if let Err(error) = launched {
            tracing::warn!(%error, uri = %shown, "the page was not opened");
        }
    });
}

// The account portal the build signs in to keeps the list of links.
fn shared_links_page(portal: &str) -> String {
    format!("{}/shared-links", portal.trim_end_matches('/'))
}

fn open_shared_links(app: &TableProApplication) {
    let Some(services) = app.services() else {
        return;
    };
    let page = shared_links_page(&services.account().portal);
    gtk4::UriLauncher::new(&page).launch(app.active_window().as_ref(), gio::Cancellable::NONE, |launched| {
        if let Err(error) = launched {
            tracing::warn!(%error, "the shared links page was not opened");
        }
    });
}

// Built again on each activation, so it shows the keys of the preset chosen since.
fn present_shortcuts(app: &TableProApplication) {
    let builder = gtk4::Builder::from_resource(&format!(
        "{}/builder/shortcuts-dialog.ui",
        crate::config::RESOURCE_BASE_PATH
    ));
    let Some(dialog) = builder.object::<libadwaita::ShortcutsDialog>("shortcuts_dialog") else {
        tracing::error!("the keyboard shortcuts dialog is not in the resources");
        return;
    };
    let terminal_on = cfg!(feature = "terminal")
        && app
            .services()
            .is_some_and(|services| services.settings.terminal_enabled());
    super::keymap::fill_shortcuts_dialog(&builder, terminal_on);
    dialog.present(app.active_window().as_ref());
}

fn present_about(app: &TableProApplication) {
    let Some(services) = app.services() else {
        return;
    };
    build_about_dialog(&services.drivers).present(app.active_window().as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_links_page_is_on_the_portal_the_build_signs_in_to() {
        assert_eq!(
            shared_links_page("https://account.tablepro.app"),
            "https://account.tablepro.app/shared-links"
        );
        assert_eq!(
            shared_links_page("http://account.localhost:5284/"),
            "http://account.localhost:5284/shared-links"
        );
    }
}
