//! What every page of a window shares in its header bar, and the Support TablePro link of the picker and of the
//! workspace's header bar.

mod primary_menu_button;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use tablepro_session::runtime::WatchForwarder;
use tokio::sync::watch;

pub(crate) use primary_menu_button::{SESSION_MENU, TAB_OVERVIEW_MENU, app_menu, primary_menu_button};

pub(crate) fn follow_support_prompt(link: &gtk::Button, shows: watch::Receiver<bool>) -> WatchForwarder {
    let link = link.downgrade();
    WatchForwarder::new(
        shows,
        move |shown| {
            if let Some(link) = link.upgrade() {
                link.set_visible(shown);
            }
        },
        |future| {
            glib::spawn_future_local(future);
        },
    )
}
