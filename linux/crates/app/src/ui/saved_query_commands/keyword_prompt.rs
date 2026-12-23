use std::cell::Cell;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::sql_syntax::keyword_snippet::CARET_MARKER;
use tablepro_session::runtime::Tasks;
use tablepro_storage::saved_queries::{self, keyword_form};
use tablepro_storage::{SavedQueries, StorageError};
use uuid::Uuid;

use crate::i18n::{gettext, gettext_f, ngettext_f};
use crate::runtime::spawn_and_deliver;
use crate::ui::form_dialog::{FormDialog, give_state, mark_invalid};

// The macOS app's keyword field checks, in its wording.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeywordCheck {
    Valid,
    Error(String),
    Warning(String),
}

// The core's check (`saved_queries::keyword_check`), in the macOS field's words.
fn keyword_check(trimmed: &str, available: bool) -> KeywordCheck {
    match saved_queries::keyword_check(trimmed, available) {
        saved_queries::KeywordCheck::Valid => KeywordCheck::Valid,
        saved_queries::KeywordCheck::HasWhitespace => KeywordCheck::Error(gettext("Keyword cannot contain spaces")),
        saved_queries::KeywordCheck::Invalid { max } => KeywordCheck::Error(invalid_text(max)),
        saved_queries::KeywordCheck::Taken => KeywordCheck::Error(gettext("This keyword is already in use")),
        saved_queries::KeywordCheck::ShadowsSqlWord => KeywordCheck::Warning(gettext_f(
            "Shadows the SQL keyword “{keyword}”",
            &[("keyword", &trimmed.to_uppercase())],
        )),
    }
}

fn asks_availability(trimmed: &str) -> bool {
    matches!(keyword_form(trimmed), Ok(Some(_)))
}

pub(super) fn keyword_failure_text(error: &StorageError) -> String {
    match error {
        StorageError::KeywordTaken => gettext("This keyword is already in use"),
        StorageError::KeywordInvalid { max } => invalid_text(*max),
        StorageError::NotFound => gettext("That saved query was deleted elsewhere."),
        _ => gettext("The keyword could not be set."),
    }
}

fn invalid_text(max: usize) -> String {
    let count = max.to_string();
    ngettext_f(
        "A keyword is one word of at most {count} visible character",
        "A keyword is one word of at most {count} visible characters",
        max,
        &[("count", &count)],
    )
}

// A name prompt's frame, but the check asks the store and may only warn.
pub(crate) struct KeywordPrompt {
    pub(crate) form: Rc<FormDialog>,
    pub(crate) dialog: adw::Dialog,
    pub(crate) entry: adw::EntryRow,
}

impl KeywordPrompt {
    pub(crate) fn new(current: &str) -> Self {
        let (form, dialog) = FormDialog::prompt(&gettext("Set Keyword"), &gettext("_Set"));
        let entry = FormDialog::entry_row(&gettext("Keyword"));
        entry.set_text(current);
        let description = gettext_f(
            "Type the keyword in the SQL editor to write this query. After keyword expansion, Tab moves \
             through fields such as {field}, and {marker} marks where the cursor ends up.",
            &[("field", "${1:name}"), ("marker", CARET_MARKER)],
        );
        // The group reads its description as markup.
        let group = adw::PreferencesGroup::builder()
            .description(glib::markup_escape_text(&description))
            .build();
        group.add(&entry);
        form.page.add(&group);
        dialog.set_focus(Some(&entry));
        let form = Rc::new(form);
        give_state(&dialog, form.clone());
        Self { form, dialog, entry }
    }

    // A blank keyword takes the query's away.
    pub(crate) fn connect_set(&self, set: impl Fn(String) + 'static) {
        let (closing, entry) = (self.dialog.downgrade(), self.entry.downgrade());
        self.form.submit.connect_clicked(move |submit| {
            let (Some(dialog), Some(entry)) = (closing.upgrade(), entry.upgrade()) else {
                return;
            };
            // The dialog is still on screen while it closes, and answers once.
            submit.set_sensitive(false);
            dialog.close();
            set(keyword_in(&entry));
        });
    }

    pub(crate) fn follow(&self, store: SavedQueries, tasks: Tasks, connection: Option<Uuid>, id: Uuid) {
        let checks = Rc::new(Cell::new(0_u64));
        let form = Rc::downgrade(&self.form);
        let check = move |entry: &adw::EntryRow| {
            let Some(shown) = form.upgrade() else {
                return;
            };
            let check = checks.get().wrapping_add(1);
            checks.set(check);
            let keyword = keyword_in(entry);
            if !asks_availability(&keyword) {
                show(&shown, entry, &keyword_check(&keyword, true));
                return;
            }
            let (form, entry, checks) = (form.clone(), entry.downgrade(), checks.clone());
            let (store, asked) = (store.clone(), keyword.clone());
            drop(spawn_and_deliver(
                &tasks,
                async move { store.keyword_available(&asked, connection, Some(id)).await },
                move |answer| {
                    let (Some(form), Some(entry)) = (form.upgrade(), entry.upgrade()) else {
                        return;
                    };
                    if checks.get() != check {
                        return;
                    }
                    // A read that failed leaves the answer to the save, which checks again.
                    let available = !matches!(answer, Ok(Ok(false)));
                    show(&form, &entry, &keyword_check(&keyword, available));
                },
            ));
        };
        // A blank keyword, or the query's own, can be set until a check says otherwise.
        self.form.show_state(true, None);
        check(&self.entry);
        self.entry.connect_changed(check);
    }
}

fn keyword_in(entry: &adw::EntryRow) -> String {
    entry.text().trim().to_owned()
}

fn show(form: &FormDialog, entry: &adw::EntryRow, check: &KeywordCheck) {
    match check {
        KeywordCheck::Valid => {
            mark_invalid(entry, None);
            form.show_state(true, None);
        }
        KeywordCheck::Error(text) => {
            mark_invalid(entry, Some(text));
            form.show_state(false, Some(text.clone()));
        }
        KeywordCheck::Warning(text) => {
            mark_invalid(entry, None);
            form.show_warning(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_check_says_what_the_macos_field_says() {
        assert_eq!(keyword_check("", false), KeywordCheck::Valid);
        assert_eq!(
            keyword_check("a b", true),
            KeywordCheck::Error("Keyword cannot contain spaces".to_owned())
        );
        assert_eq!(
            keyword_check("cnt", false),
            KeywordCheck::Error("This keyword is already in use".to_owned())
        );
        assert_eq!(
            keyword_check("From", true),
            KeywordCheck::Warning("Shadows the SQL keyword “FROM”".to_owned())
        );
        assert_eq!(
            keyword_check(&"k".repeat(65), true),
            KeywordCheck::Error("A keyword is one word of at most 64 visible characters".to_owned())
        );
        assert!(!asks_availability("a b"));
        assert!(asks_availability("cnt"));
    }

    #[test]
    fn a_keyword_the_store_refuses_says_why() {
        assert_eq!(
            keyword_failure_text(&StorageError::KeywordTaken),
            "This keyword is already in use"
        );
        assert_eq!(
            keyword_failure_text(&StorageError::NotFound),
            "That saved query was deleted elsewhere."
        );
        assert_eq!(
            keyword_failure_text(&StorageError::NotInitialised),
            "The keyword could not be set."
        );
    }
}
