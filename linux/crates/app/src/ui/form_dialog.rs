//! The frame the app's action dialogs share: Cancel at the start of the
//! header bar, the suggested action at its end and no window buttons, as
//! in GNOME Settings' Add dialogs. `ActionHeader` is that header bar,
//! for a dialog with content of its own; the Connect and Import CSV
//! templates write the same one out.
//!
//! `FormDialog` is a whole form in that frame, with the fields on a
//! preferences page. The HIG keeps AlertDialog for confirmations.
//!
//! A form is checked on every change. Submit is on only while it is
//! valid, so Enter, which reaches it as the default widget, does
//! nothing until then; the first problem the user can act on shows
//! under the fields.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

/// Cancel, which closes the dialog, and the action, which is its default
/// widget.
pub(crate) struct ActionHeader {
    pub bar: adw::HeaderBar,
    pub cancel: gtk::Button,
    pub action: gtk::Button,
}

impl ActionHeader {
    pub(crate) fn new(dialog: &adw::Dialog, action_label: &str) -> Self {
        let bar = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        let cancel = gtk::Button::with_mnemonic(&crate::i18n::gettext("_Cancel"));
        let action = gtk::Button::with_mnemonic(action_label);
        action.add_css_class("suggested-action");
        bar.pack_start(&cancel);
        bar.pack_end(&action);
        // A row reaches this only with activates-default set, which is
        // why every entry row of a form sets it.
        dialog.set_default_widget(Some(&action));
        let closing = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        Self { bar, cancel, action }
    }
}

pub(crate) struct FormDialog {
    /// Weak, since the dialog owns the state the form lives in
    /// (`give_state`), and a strong reference back would keep both.
    dialog: glib::WeakRef<adw::Dialog>,
    pub page: adw::PreferencesPage,
    pub submit: gtk::Button,
    caption: gtk::Label,
    /// As tall as its rows, which `prompt` asks for.
    fits_rows: bool,
}

impl FormDialog {
    /// The form, and the dialog it is drawn in, which nothing else holds
    /// until it is presented.
    pub(crate) fn new(title: &str, submit_label: &str) -> (Self, adw::Dialog) {
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(420)
            .content_height(560)
            .build();
        let ActionHeader {
            bar, action: submit, ..
        } = ActionHeader::new(&dialog, submit_label);
        submit.set_sensitive(false);

        let page = adw::PreferencesPage::new();
        let caption = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .margin_top(6)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .visible(false)
            .build();
        caption.add_css_class("caption");

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&bar);
        toolbar.set_content(Some(&page));
        toolbar.add_bottom_bar(&caption);
        dialog.set_child(Some(&toolbar));
        let form = Self {
            dialog: dialog.downgrade(),
            page,
            submit,
            caption,
            fits_rows: false,
        };
        (form, dialog)
    }

    /// A form of a row or two, as tall as its rows.
    pub(crate) fn prompt(title: &str, submit_label: &str) -> (Self, adw::Dialog) {
        let (mut form, dialog) = Self::new(title, submit_label);
        form.fits_rows = true;
        // The rows come after this, and -1 measures the dialog as it is set.
        dialog.connect_map(fit_height);
        (form, dialog)
    }

    /// An entry row that submits the form on Enter. A name typed into it
    /// is never markup.
    pub(crate) fn entry_row(title: &str) -> adw::EntryRow {
        adw::EntryRow::builder()
            .title(title)
            .use_markup(false)
            .activates_default(true)
            .build()
    }

    /// Submit on only for a valid form, and `problem` under the fields.
    /// A new problem is said: Enter does nothing until it is fixed, and
    /// the caption sits below the field that has the focus.
    pub(crate) fn show_state(&self, valid: bool, problem: Option<String>) {
        self.submit.set_sensitive(valid);
        match problem {
            Some(problem) => self.show_caption(&problem, "error"),
            None => {
                self.caption.set_visible(false);
                self.fit_rows();
            }
        }
    }

    /// Something to know about a form that can be submitted as it is.
    pub(crate) fn show_warning(&self, warning: &str) {
        self.submit.set_sensitive(true);
        self.show_caption(warning, "warning");
    }

    fn show_caption(&self, text: &str, class: &str) {
        let news = !self.caption.is_visible() || self.caption.label() != text;
        self.caption.set_css_classes(&["caption", class]);
        self.caption.set_label(text);
        self.caption.set_visible(true);
        self.fit_rows();
        if news {
            crate::ui::a11y::announce(&self.caption, text, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    /// The problem under the fields takes room of its own.
    fn fit_rows(&self) {
        if self.fits_rows
            && let Some(dialog) = self.dialog.upgrade()
        {
            fit_height(&dialog);
        }
    }

    /// Present `dialog`, which this form is drawn in, on `parent` and
    /// wait for the user. False for Cancel, Escape and a window that went
    /// with the form open.
    pub(crate) async fn submitted(&self, dialog: &adw::Dialog, parent: &gtk::Widget) -> bool {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let sender = Rc::new(RefCell::new(Some(sender)));
        let reply = move |submitted: bool| {
            if let Some(sender) = sender.borrow_mut().take() {
                let _ = sender.send(submitted);
            }
        };
        let (on_submit, closing) = (reply.clone(), dialog.downgrade());
        self.submit.connect_clicked(move |_| {
            on_submit(true);
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        let on_closed = reply.clone();
        dialog.connect_closed(move |_| on_closed(false));
        let _watch = crate::workspace::WindowWatch::new(parent, move || reply(false));
        dialog.present(Some(parent));
        receiver.await.unwrap_or(false)
    }

    #[cfg(test)]
    pub(crate) fn caption(&self) -> Option<String> {
        self.caption.is_visible().then(|| self.caption.label().to_string())
    }

    pub(crate) fn close(&self) {
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.close();
        }
    }
}

/// Takes the height of what the dialog holds now.
fn fit_height(dialog: &adw::Dialog) {
    dialog.set_content_height(-1);
}

/// The dialog keeps `state` until GTK lets the dialog go, once it closes
/// or with its window. The form's handlers hold the state weakly, and
/// the row that opens a form keeps nothing, so without this every
/// control would stop answering as soon as the form opened.
pub(crate) fn give_state<T: 'static>(dialog: &adw::Dialog, state: Rc<T>) {
    // Never disconnected: it runs once, as the dialog is disposed.
    let _owner = dialog.add_weak_ref_notify_local(move || drop(state));
}

/// The `error` style on a field the problem shown is about, and the
/// problem on the field a screen reader is on.
pub(crate) fn mark_invalid(widget: &impl IsA<gtk::Widget>, problem: Option<&str>) {
    match problem {
        Some(_) => widget.add_css_class("error"),
        None => widget.remove_css_class("error"),
    }
    crate::ui::a11y::show_invalid(widget, problem);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use super::*;
    use crate::test_support::OwnedWindow;

    pub(crate) const WAIT: Duration = Duration::from_secs(5);

    /// The GtkText inside an AdwEntryRow. Enter reaches the row through
    /// this delegate, so that is where a test presses it.
    pub(crate) fn press_enter(row: &adw::EntryRow) {
        let text = gtk::prelude::EditableExt::delegate(row)
            .and_then(|delegate| delegate.downcast::<gtk::Text>().ok())
            .expect("an AdwEntryRow delegates to a GtkText");
        text.emit_activate();
    }

    /// A mapped window: GtkButton refuses to activate an unrealized
    /// button, so a form that is not on screen would pass an Enter test
    /// for the wrong reason.
    pub(crate) fn window() -> OwnedWindow<adw::Window> {
        adw::init().expect("libadwaita initialises under the test backend");
        OwnedWindow::presented(adw::Window::new())
    }

    /// A form handed to its dialog as the add dialogs hand theirs: the
    /// state holds the form, and the form its dialog.
    fn open_form(window: &adw::Window) -> (glib::WeakRef<adw::Dialog>, std::rc::Weak<FormDialog>) {
        let (form, dialog) = FormDialog::new("Add Index", "_Add");
        let state = Rc::new(form);
        let held = Rc::downgrade(&state);
        give_state(&dialog, state);
        dialog.present(Some(window.upcast_ref::<gtk::Widget>()));
        crate::test_support::drain_main_context();
        (dialog.downgrade(), held)
    }

    #[gtk4::test]
    fn a_prompt_shows_its_row_and_its_problem_whole() {
        let window = window();
        window.set_default_size(800, 600);
        let (form, dialog) = FormDialog::prompt("New Group", "_Create");
        let group = adw::PreferencesGroup::new();
        group.add(&FormDialog::entry_row("Name"));
        form.page.add(&group);
        dialog.present(Some(window.upcast_ref::<gtk::Widget>()));
        let wanted = |form: &FormDialog| form.page.measure(gtk::Orientation::Vertical, form.page.width()).1;
        let whole = |form: &FormDialog| form.page.height() > 0 && form.page.height() >= wanted(form);

        crate::test_support::wait_until(WAIT, || whole(&form)).unwrap_or_else(|_| {
            panic!("the row needs {} and has {}", wanted(&form), form.page.height());
        });

        form.show_state(false, Some("This name is taken.".to_owned()));
        crate::test_support::wait_until(WAIT, || form.caption.height() > 0 && whole(&form)).unwrap_or_else(|_| {
            panic!(
                "with a problem the row needs {} and has {}",
                wanted(&form),
                form.page.height()
            );
        });
        dialog.force_close();
    }

    #[gtk4::test]
    fn an_open_form_keeps_its_state_until_it_closes() {
        let window = window();
        let (dialog, held) = open_form(&window);

        assert!(held.upgrade().is_some(), "the state went while the form was open");
        dialog.upgrade().expect("the open form").force_close();

        crate::test_support::wait_until(WAIT, || held.upgrade().is_none()).expect("a closed form kept its state");
        assert!(dialog.upgrade().is_none(), "a closed form stayed alive");
    }

    #[gtk4::test]
    fn a_form_lets_go_of_its_state_with_its_window() {
        let window = window();
        let (dialog, held) = open_form(&window);

        // AdwWindow lets its dialogs go as it is finalized, not as it is
        // destroyed, so the test's own reference has to go too.
        window.destroy();
        drop(window);

        crate::test_support::wait_until(WAIT, || held.upgrade().is_none())
            .expect("a form torn down with its window kept its state");
        assert!(
            dialog.upgrade().is_none(),
            "a form torn down with its window stayed alive"
        );
    }

    #[gtk4::test]
    fn a_form_dialog_starts_with_submit_off_and_as_its_default() {
        adw::init().expect("libadwaita initialises under the test backend");
        let (form, dialog) = FormDialog::new("Add Index", "_Add");

        crate::test_support::assert_button_access_keys(&dialog);
        assert_eq!(dialog.default_widget().as_ref(), Some(form.submit.upcast_ref()));
        assert!(!form.submit.is_sensitive());
        assert_eq!(form.caption(), None);
        form.show_state(false, Some("Index name is required.".to_owned()));
        assert_eq!(form.caption().as_deref(), Some("Index name is required."));
        form.show_state(true, None);
        assert!(form.submit.is_sensitive());
        assert_eq!(form.caption(), None);
    }
}
