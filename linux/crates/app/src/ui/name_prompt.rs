//! The one prompt for a name: a `FormDialog` with a Name row, which says
//! why a name cannot be used as it is typed.

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::form_dialog::{FormDialog, give_state, mark_invalid};

/// What a prompt makes of the name typed so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NameCheck {
    Usable,
    /// Not a name to submit, with nothing to say about it: an empty one,
    /// or the one it already has.
    Waiting,
    /// Why the name cannot be used.
    Refused(String),
}

impl NameCheck {
    /// The check for a name that only has to be there.
    pub(crate) fn not_blank(typed: &str) -> Self {
        match typed.trim() {
            "" => Self::Waiting,
            _ => Self::Usable,
        }
    }
}

pub(crate) struct NamePrompt {
    form: Rc<FormDialog>,
    dialog: adw::Dialog,
    group: adw::PreferencesGroup,
    entry: adw::EntryRow,
}

impl NamePrompt {
    /// `current` is the name to start from. `check` runs on every change.
    pub(crate) fn new(
        title: &str,
        submit_label: &str,
        current: &str,
        check: impl Fn(&str) -> NameCheck + 'static,
    ) -> Self {
        let (form, dialog) = FormDialog::prompt(title, submit_label);
        let entry = FormDialog::entry_row(&crate::i18n::gettext("Name"));
        entry.set_text(current);
        let group = adw::PreferencesGroup::new();
        group.add(&entry);
        form.page.add(&group);
        dialog.set_focus(Some(&entry));
        let form = Rc::new(form);
        let weak = Rc::downgrade(&form);
        let show = move |entry: &adw::EntryRow| {
            let Some(form) = weak.upgrade() else {
                return;
            };
            let (usable, problem) = match check(&entry.text()) {
                NameCheck::Usable => (true, None),
                NameCheck::Waiting => (false, None),
                NameCheck::Refused(problem) => (false, Some(problem)),
            };
            mark_invalid(entry, problem.as_deref());
            form.show_state(usable, problem);
        };
        show(&entry);
        entry.connect_changed(show);
        give_state(&dialog, form.clone());
        Self {
            form,
            dialog,
            group,
            entry,
        }
    }

    /// A line above the name, such as where the new thing goes.
    pub(crate) fn describe(&self, text: &str) {
        // The group reads its description as markup.
        self.group.set_description(Some(&glib::markup_escape_text(text)));
    }

    /// A row under the name.
    pub(crate) fn add_row(&self, row: &impl IsA<gtk::Widget>) {
        self.group.add(row);
    }

    pub(crate) fn typed(&self) -> String {
        self.entry.text().to_string()
    }

    /// Show the prompt on `parent` and wait. True once the user submits a
    /// name the check let through.
    pub(crate) async fn submitted(&self, parent: &gtk::Widget) -> bool {
        self.form.submitted(&self.dialog, parent).await
    }

    /// Show the prompt on `parent`, and hand over the name if the user
    /// submits one, without the spaces around it.
    pub(crate) fn present(self, parent: Option<&impl IsA<gtk::Widget>>, named: impl Fn(String) + 'static) {
        let (closing, entry) = (self.dialog.downgrade(), self.entry.downgrade());
        self.form.submit.connect_clicked(move |submit| {
            let (Some(dialog), Some(entry)) = (closing.upgrade(), entry.upgrade()) else {
                return;
            };
            // The dialog is still on screen while it closes, and answers once.
            submit.set_sensitive(false);
            let name = entry.text().trim().to_owned();
            dialog.close();
            named(name);
        });
        self.dialog.present(parent);
    }
}

#[cfg(test)]
impl NamePrompt {
    pub(crate) fn dialog(&self) -> &adw::Dialog {
        &self.dialog
    }

    pub(crate) fn entry(&self) -> &adw::EntryRow {
        &self.entry
    }

    pub(crate) fn description(&self) -> Option<String> {
        // A group with no description gives an empty one.
        self.group
            .description()
            .filter(|text| !text.is_empty())
            .map(|text| text.to_string())
    }

    pub(crate) fn can_submit(&self) -> bool {
        self.form.submit.is_sensitive()
    }

    pub(crate) fn problem(&self) -> Option<String> {
        self.form.caption()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::test_support::{descendants, wait_until};
    use crate::ui::form_dialog::tests::{WAIT, press_enter, window};
    use crate::workspace::visible_dialog;

    /// The name prompt a window shows, for a test to type in and answer.
    pub(crate) struct ShownPrompt {
        dialog: adw::Dialog,
        pub(crate) entry: adw::EntryRow,
    }

    impl ShownPrompt {
        pub(crate) fn find(window: &impl AsRef<gtk::Widget>) -> Option<Self> {
            let dialog = visible_dialog(window)?;
            let entry = descendants(&dialog)
                .into_iter()
                .find_map(|widget| widget.downcast::<adw::EntryRow>().ok())?;
            Some(Self { dialog, entry })
        }

        /// The prompt once it is drawn: before that GTK ignores Enter.
        pub(crate) fn wait(window: &impl AsRef<gtk::Widget>) -> Self {
            let mut shown = None;
            wait_until(WAIT, || {
                shown = Self::find(window).filter(|prompt| prompt.entry.is_mapped());
                shown.is_some()
            })
            .expect("the name prompt");
            shown.expect("the name prompt")
        }

        pub(crate) fn title(&self) -> String {
            self.dialog.title().to_string()
        }

        fn submit_button(&self) -> gtk::Button {
            self.dialog
                .default_widget()
                .and_downcast::<gtk::Button>()
                .expect("the prompt's default button")
        }

        pub(crate) fn can_submit(&self) -> bool {
            self.submit_button().is_sensitive()
        }

        pub(crate) fn submit(&self) {
            assert!(self.can_submit(), "the prompt does not take “{}”", self.entry.text());
            self.submit_button().emit_clicked();
        }

        pub(crate) fn cancel(&self) {
            descendants(&self.dialog)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
                .find(|button| button.label().as_deref() == Some("_Cancel"))
                .expect("the prompt's Cancel")
                .emit_clicked();
        }
    }

    fn not_acme(typed: &str) -> NameCheck {
        match typed {
            "Acme" => NameCheck::Refused("“Acme” is taken.".to_owned()),
            _ => NameCheck::not_blank(typed),
        }
    }

    #[gtk4::test]
    fn a_refused_name_says_why_and_keeps_submit_off() {
        let window = window();
        let prompt = NamePrompt::new("New Group", "C_reate", "", not_acme);
        prompt.dialog().present(Some(&*window));

        assert!(!prompt.can_submit(), "an empty name can be submitted");
        assert_eq!(prompt.problem(), None, "an empty prompt already shows a problem");

        prompt.entry().set_text("Acme");
        assert!(!prompt.can_submit());
        assert_eq!(prompt.problem().as_deref(), Some("“Acme” is taken."));
        assert!(prompt.entry().has_css_class("error"));
        let said = crate::ui::a11y::announced_in(prompt.dialog());
        assert_eq!(
            said.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(),
            ["“Acme” is taken."],
            "the reason was not said once"
        );

        prompt.entry().set_text("Acme 2");
        assert!(prompt.can_submit());
        assert_eq!(prompt.problem(), None);
        assert!(!prompt.entry().has_css_class("error"));
    }

    #[gtk4::test]
    fn enter_submits_only_a_usable_name() {
        let window = window();
        let named = Rc::new(RefCell::new(Vec::new()));
        let sink = named.clone();
        NamePrompt::new("New Group", "C_reate", "", not_acme)
            .present(Some(&*window), move |name| sink.borrow_mut().push(name));
        let shown = ShownPrompt::wait(&*window);

        shown.entry.set_text("Acme");
        press_enter(&shown.entry);
        assert!(named.borrow().is_empty(), "Enter submitted a refused name");

        shown.entry.set_text("  Side gig ");
        press_enter(&shown.entry);
        wait_until(WAIT, || !named.borrow().is_empty()).expect("the name");
        assert_eq!(*named.borrow(), ["Side gig"]);
        wait_until(WAIT, || visible_dialog(&*window).is_none()).expect("the prompt to close");
    }

    #[gtk4::test]
    fn cancel_names_nothing() {
        let window = window();
        let named = Rc::new(Cell::new(false));
        let sink = named.clone();
        NamePrompt::new("New Group", "C_reate", "Side", NameCheck::not_blank)
            .present(Some(&*window), move |_| sink.set(true));

        ShownPrompt::wait(&*window).cancel();

        wait_until(WAIT, || visible_dialog(&*window).is_none()).expect("the prompt to close");
        assert!(!named.get());
    }

    fn asked(window: &adw::Window) -> Rc<Cell<Option<bool>>> {
        let answer = Rc::new(Cell::new(None));
        let (sink, parent) = (answer.clone(), window.clone().upcast::<gtk::Widget>());
        glib::spawn_future_local(async move {
            let prompt = NamePrompt::new("New Group", "C_reate", "Side", NameCheck::not_blank);
            sink.set(Some(prompt.submitted(&parent).await));
        });
        answer
    }

    #[gtk4::test]
    fn a_waited_for_prompt_says_whether_it_was_submitted() {
        let window = window();

        let answer = asked(&window);
        ShownPrompt::wait(&*window).submit();
        wait_until(WAIT, || answer.get().is_some()).expect("an answer");
        assert_eq!(answer.get(), Some(true));
        wait_until(WAIT, || visible_dialog(&*window).is_none()).expect("the prompt to close");

        let answer = asked(&window);
        ShownPrompt::wait(&*window).cancel();
        wait_until(WAIT, || answer.get().is_some()).expect("an answer");
        assert_eq!(answer.get(), Some(false));
    }

    // The waiting future holds the window, as every caller's does, so its `destroy` cannot come first.
    #[gtk4::test]
    fn a_prompt_whose_window_is_destroyed_is_not_submitted() {
        let _ = adw::init();
        let window = adw::Window::new();
        window.present();
        let answer = asked(&window);
        let _shown = ShownPrompt::wait(&window);

        window.destroy();

        wait_until(WAIT, || answer.get().is_some()).expect("an answer");
        assert_eq!(answer.get(), Some(false));
    }
}
