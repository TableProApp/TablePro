//! What every page of a window shares in its header bar, and the picker's and the sidebar header's Support TablePro.

mod primary_menu_button;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use tablepro_session::runtime::WatchForwarder;
use tokio::sync::watch;

pub(crate) use primary_menu_button::{SESSION_MENU, TAB_OVERVIEW_MENU, app_menu, primary_menu_button};

pub(crate) fn follow_support_prompt(button: &gtk::Button, shows: watch::Receiver<bool>) -> WatchForwarder {
    let button = button.downgrade();
    WatchForwarder::new(
        shows,
        move |shown| {
            if let Some(button) = button.upgrade() {
                button.set_visible(shown);
            }
        },
        |future| {
            glib::spawn_future_local(future);
        },
    )
}
