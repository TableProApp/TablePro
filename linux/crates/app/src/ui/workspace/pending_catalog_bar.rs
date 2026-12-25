use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::subclass::prelude::*;

use super::catalog_ops::CatalogInput;
use crate::i18n::{gettext_f, ngettext_f};
use crate::ui::a11y::{pass_focus, show_status};

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/pending-catalog-bar.ui")]
    pub struct PendingCatalogBar {
        #[template_child]
        pub revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub changes_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub saving_spinner: TemplateChild<adw::Spinner>,
        #[template_child]
        pub preview_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub discard_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub save_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub stop_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PendingCatalogBar {
        const NAME: &'static str = "TableProPendingCatalogBar";
        type Type = super::PendingCatalogBar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for PendingCatalogBar {}
    impl WidgetImpl for PendingCatalogBar {}
    impl BinImpl for PendingCatalogBar {}
}

glib::wrapper! {
    /// The drops and truncates a session has waiting for Save, above the
    /// tabs: what they are, their SQL, Save and Discard, and Stop Saving
    /// while they run.
    pub struct PendingCatalogBar(ObjectSubclass<imp::PendingCatalogBar>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for PendingCatalogBar {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// What the bar shows of what waits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct BarState {
    pub(super) saving: bool,
    /// Nobody knows what the last save did, so only Discard is left.
    pub(super) unknown: bool,
}

impl PendingCatalogBar {
    pub(super) fn connect_request(&self, request: impl Fn(CatalogInput) + Clone + 'static) {
        let imp = self.imp();
        let buttons: [(gtk::Button, fn() -> CatalogInput); 4] = [
            (imp.preview_button.get(), || CatalogInput::PreviewPending),
            (imp.discard_button.get(), || CatalogInput::DiscardPending),
            (imp.save_button.get(), || CatalogInput::SavePending),
            (imp.stop_button.get(), || CatalogInput::StopPending),
        ];
        for (button, asked) in buttons {
            let request = request.clone();
            button.connect_clicked(move |_| request(asked()));
        }
    }

    /// Show what waits. It names the connection, since the window can hold
    /// another with a table of the same name.
    pub(super) fn show_pending(&self, connection: &str, titles: &[String], state: BarState) {
        let imp = self.imp();
        let shown = !titles.is_empty() || state.unknown;
        if shown {
            let listed = titles.join(", ");
            imp.changes_label.set_label(&listed);
            imp.changes_label.set_tooltip_text(Some(&listed));
            show_status(&imp.count_label, &summary(connection, titles.len(), state));
        }
        imp.save_button.set_sensitive(!state.unknown);
        imp.preview_button.set_sensitive(!titles.is_empty());
        self.show_saving(state.saving);
        imp.revealer.set_reveal_child(shown);
    }

    /// Stop Saving takes the place of the other buttons while they run, the
    /// focus with it.
    fn show_saving(&self, saving: bool) {
        let imp = self.imp();
        let stop = imp.stop_button.get();
        let others = [
            imp.save_button.get(),
            imp.discard_button.get(),
            imp.preview_button.get(),
        ];
        if stop.get_visible() == saving {
            return;
        }
        if saving {
            stop.set_visible(true);
            for button in &others {
                pass_focus(button, &stop);
                button.set_visible(false);
            }
        } else {
            for button in &others {
                button.set_visible(true);
            }
            let back = if imp.save_button.is_sensitive() {
                &imp.save_button
            } else {
                &imp.discard_button
            };
            pass_focus(&stop, &back.get());
            stop.set_visible(false);
        }
        imp.saving_spinner.set_visible(saving);
    }
}

fn summary(connection: &str, count: usize, state: BarState) -> String {
    let n = count.to_string();
    let args = [("n", n.as_str()), ("connection", connection)];
    if state.unknown {
        return gettext_f(
            "The last save on {connection} may already be in the database. Check it, then discard these changes.",
            &args,
        );
    }
    if state.saving {
        return ngettext_f(
            "Saving {n} change on {connection}…",
            "Saving {n} changes on {connection}…",
            count,
            &args,
        );
    }
    ngettext_f(
        "{n} change on {connection} waits for Save",
        "{n} changes on {connection} wait for Save",
        count,
        &args,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    const WAITING: BarState = BarState {
        saving: false,
        unknown: false,
    };
    const SAVING: BarState = BarState {
        saving: true,
        unknown: false,
    };
    const UNKNOWN: BarState = BarState {
        saving: false,
        unknown: true,
    };

    fn bar() -> PendingCatalogBar {
        adw::init().expect("libadwaita initialises under the test backend");
        crate::register_test_resources();
        PendingCatalogBar::default()
    }

    fn titles(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| format!("Drop {name}")).collect()
    }

    #[gtk4::test]
    fn it_shows_only_while_something_waits_and_names_it() {
        let bar = bar();
        let imp = bar.imp();
        assert!(!imp.revealer.reveals_child());

        bar.show_pending("Shop", &titles(&["users", "orders"]), WAITING);
        assert!(imp.revealer.reveals_child());
        assert_eq!(imp.count_label.label(), "2 changes on Shop wait for Save");
        assert_eq!(imp.changes_label.label(), "Drop users, Drop orders");
        assert_eq!(
            imp.changes_label.tooltip_text().as_deref(),
            Some("Drop users, Drop orders")
        );

        bar.show_pending("Shop", &[], WAITING);
        assert!(!imp.revealer.reveals_child());
    }

    #[gtk4::test]
    fn after_a_save_nobody_can_vouch_for_only_discard_is_left() {
        let bar = bar();
        let imp = bar.imp();

        bar.show_pending("Shop", &titles(&["users"]), UNKNOWN);

        assert!(imp.count_label.label().starts_with("The last save on Shop"));
        assert!(!imp.save_button.is_sensitive());
        assert!(imp.discard_button.is_sensitive());
    }

    #[gtk4::test]
    fn each_button_asks_for_its_own() {
        let bar = bar();
        let asked: Rc<RefCell<Vec<CatalogInput>>> = Rc::default();
        let log = asked.clone();
        bar.connect_request(move |request| log.borrow_mut().push(request));
        let imp = bar.imp();

        imp.preview_button.emit_clicked();
        imp.discard_button.emit_clicked();
        imp.save_button.emit_clicked();
        imp.stop_button.emit_clicked();

        assert!(matches!(
            asked.borrow()[..],
            [
                CatalogInput::PreviewPending,
                CatalogInput::DiscardPending,
                CatalogInput::SavePending,
                CatalogInput::StopPending
            ]
        ));
    }

    #[gtk4::test]
    fn the_focus_follows_save_to_stop_saving_and_back() {
        let bar = bar();
        let window = crate::test_support::OwnedWindow::presented(gtk::Window::builder().child(&bar).build());
        let imp = bar.imp();
        let waiting = titles(&["users"]);
        bar.show_pending("Shop", &waiting, WAITING);
        crate::test_support::wait_until(std::time::Duration::from_secs(10), || imp.save_button.is_mapped())
            .expect("the bar on screen");
        assert!(imp.save_button.grab_focus());
        let focus = || gtk::prelude::GtkWindowExt::focus(&*window);

        bar.show_pending("Shop", &waiting, SAVING);
        assert!(!imp.save_button.get_visible() && !imp.discard_button.get_visible());
        assert_eq!(focus().as_ref(), Some(imp.stop_button.upcast_ref()));

        bar.show_pending("Shop", &waiting, WAITING);
        assert!(!imp.stop_button.get_visible());
        assert_eq!(focus().as_ref(), Some(imp.save_button.upcast_ref()));
    }
}
