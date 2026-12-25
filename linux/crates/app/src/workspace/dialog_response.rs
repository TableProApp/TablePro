use std::cell::{Cell, RefCell};
use std::rc::Rc;

use futures::channel::oneshot;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;

/// Present `dialog` on `parent` and wait for the response it closes
/// with. A dialog closed without one, torn down with its window or
/// forced shut, answers with its close response.
///
/// `choose_future` is not used: it never resolves when the window goes
/// with the dialog open, and its callback aborts the process when the
/// call is cancelled (docs/toolkit-workarounds.md, "AdwAlertDialog.choose").
pub(crate) async fn respond(dialog: &adw::AlertDialog, parent: &gtk::Widget) -> String {
    let fallback = dialog.close_response().to_string();
    let (sender, receiver) = oneshot::channel();
    let sender = Rc::new(RefCell::new(Some(sender)));
    let reply = move |response: String| {
        if let Some(sender) = sender.borrow_mut().take() {
            let _ = sender.send(response);
        }
    };
    let on_response = reply.clone();
    dialog.connect_response(None, move |_, response| on_response(response.to_owned()));
    let (on_closed, closed_fallback) = (reply.clone(), fallback.clone());
    dialog.connect_closed(move |_| {
        // AdwAlertDialog emits `closed` before the response a click
        // chose, so the close response waits until that has had its turn.
        let (on_closed, fallback) = (on_closed.clone(), closed_fallback.clone());
        glib::idle_add_local_once(move || on_closed(fallback));
    });
    let (on_gone, gone_fallback) = (reply, fallback.clone());
    let _watch = WindowWatch::new(parent, move || on_gone(gone_fallback.clone()));
    dialog.present(Some(parent));
    receiver.await.unwrap_or(fallback)
}

/// Calls back when `parent`'s window is destroyed while a dialog on it
/// still waits for an answer, until it is dropped.
///
/// The window takes its dialogs down with neither `response` nor
/// `closed`. `gtk_window_destroy` unrealizes it at once; its `destroy`
/// waits for the last reference, which the caller awaiting an answer
/// holds.
pub(crate) struct WindowWatch {
    window: Option<(glib::WeakRef<gtk::Widget>, glib::SignalHandlerId)>,
    gone: Rc<Cell<bool>>,
}

impl WindowWatch {
    pub(crate) fn new(parent: &gtk::Widget, on_gone: impl Fn() + 'static) -> Self {
        let gone = Rc::new(Cell::new(false));
        let window = parent.root().map(|root| root.upcast::<gtk::Widget>()).map(|window| {
            let went = gone.clone();
            let handler = window.connect_unrealize(move |_| {
                went.set(true);
                on_gone();
            });
            (window.downgrade(), handler)
        });
        Self { window, gone }
    }
}

impl Drop for WindowWatch {
    fn drop(&mut self) {
        if let Some((window, handler)) = self.window.take()
            && !self.gone.get()
            && let Some(window) = window.upgrade()
        {
            window.disconnect(handler);
        }
    }
}

/// Answer the alert `window` shows with `response` by clicking its
/// button, so the signals come in the order a user's click sends them.
#[cfg(test)]
pub(crate) fn answer(window: &impl AsRef<gtk::Widget>, response: &str) -> bool {
    visible_alert(window).is_some_and(|dialog| crate::test_support::click_response(&dialog, response))
}

/// The alert `window` shows, if any. `window` is an `AdwWindow` or an
/// `AdwApplicationWindow`, the two that host dialogs.
#[cfg(test)]
pub(crate) fn visible_alert(window: &impl AsRef<gtk::Widget>) -> Option<adw::AlertDialog> {
    visible_dialog(window).and_downcast::<adw::AlertDialog>()
}

/// The dialog in front on `window`, an alert or not.
#[cfg(test)]
pub(crate) fn visible_dialog(window: &impl AsRef<gtk::Widget>) -> Option<adw::Dialog> {
    let widget = window.as_ref();
    match widget.downcast_ref::<adw::ApplicationWindow>() {
        Some(window) => window.visible_dialog(),
        None => widget.downcast_ref::<adw::Window>()?.visible_dialog(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::test_support::{OwnedWindow, wait_until};

    const WAIT: Duration = Duration::from_secs(10);

    fn alert(window: &adw::Window) -> (adw::AlertDialog, Rc<RefCell<Option<String>>>) {
        let dialog = adw::AlertDialog::new(Some("Saving Changes"), None);
        dialog.add_response("keep", "_Keep Open");
        dialog.add_response("stop", "_Stop Saving");
        dialog.set_close_response("keep");
        let answer = Rc::new(RefCell::new(None));
        let sink = answer.clone();
        let (shown, parent) = (dialog.clone(), window.clone().upcast::<gtk::Widget>());
        glib::spawn_future_local(async move {
            sink.replace(Some(respond(&shown, &parent).await));
        });
        wait_until(WAIT, || visible_alert(window).is_some()).expect("the alert");
        (dialog, answer)
    }

    #[gtk4::test]
    fn a_clicked_response_answers_and_closes_the_alert() {
        adw::init().expect("libadwaita initialises under the test backend");
        let window = OwnedWindow::presented(adw::Window::new());
        let (_dialog, answered) = alert(&window);

        assert!(answer(&window, "stop"));

        wait_until(WAIT, || answered.borrow().is_some()).expect("an answer");
        assert_eq!(answered.borrow().as_deref(), Some("stop"));
        wait_until(WAIT, || visible_alert(&window).is_none()).expect("the alert to close itself");
    }

    // The waiting future holds the window, as every caller's does, so its `destroy` cannot come first.
    #[gtk4::test]
    fn an_alert_whose_window_is_destroyed_answers_with_its_close_response() {
        adw::init().expect("libadwaita initialises under the test backend");
        let window = adw::Window::new();
        window.present();
        let (_dialog, answer) = alert(&window);

        window.destroy();

        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().as_deref(), Some("keep"));
    }

    #[gtk4::test]
    fn an_alert_forced_shut_answers_with_its_close_response() {
        adw::init().expect("libadwaita initialises under the test backend");
        let window = OwnedWindow::presented(adw::Window::new());
        let (dialog, answer) = alert(&window);

        dialog.force_close();

        wait_until(WAIT, || answer.borrow().is_some()).expect("an answer");
        assert_eq!(answer.borrow().as_deref(), Some("keep"));
    }
}
