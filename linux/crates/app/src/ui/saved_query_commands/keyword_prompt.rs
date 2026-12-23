use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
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

// The handlers hold the widgets weakly, so the alert goes once it closes.
#[derive(Clone)]
pub(crate) struct KeywordPrompt {
    pub(crate) alert: adw::AlertDialog,
    pub(crate) entry: adw::EntryRow,
    pub(crate) message: gtk::Label,
}

pub(crate) const SET: &str = "set";

impl KeywordPrompt {
    pub(crate) fn new(current: &str) -> Self {
        let alert = adw::AlertDialog::new(
            Some(&gettext("Set Keyword")),
            Some(&gettext_f(
                "Type the keyword in the SQL editor to write this query. After keyword expansion, Tab moves \
                 through fields such as {field}, and {marker} marks where the cursor ends up.",
                &[("field", "${1:name}"), ("marker", CARET_MARKER)],
            )),
        );
        let entry = adw::EntryRow::builder()
            .title(gettext("Keyword"))
            .activates_default(true)
            .build();
        entry.set_text(current);
        let group = adw::PreferencesGroup::new();
        group.add(&entry);
        let message = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.append(&group);
        content.append(&message);
        alert.set_extra_child(Some(&content));
        alert.add_response("cancel", &gettext("_Cancel"));
        alert.add_response(SET, &gettext("_Set"));
        alert.set_response_appearance(SET, adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some(SET));
        alert.set_close_response("cancel");
        Self { alert, entry, message }
    }

    pub(crate) fn follow(&self, store: SavedQueries, tasks: Tasks, connection: Option<Uuid>, id: Uuid) {
        let checks = Rc::new(Cell::new(0_u64));
        let (alert, message) = (self.alert.downgrade(), self.message.downgrade());
        let check = move |entry: &adw::EntryRow| {
            let (Some(alert), Some(message)) = (alert.upgrade(), message.upgrade()) else {
                return;
            };
            let check = checks.get().wrapping_add(1);
            checks.set(check);
            let keyword = keyword_in(entry);
            if !asks_availability(&keyword) {
                show(&alert, entry, &message, &keyword_check(&keyword, true));
                return;
            }
            let (alert, entry, message, checks) = (
                alert.downgrade(),
                entry.downgrade(),
                message.downgrade(),
                checks.clone(),
            );
            let (store, asked) = (store.clone(), keyword.clone());
            drop(spawn_and_deliver(
                &tasks,
                async move { store.keyword_available(&asked, connection, Some(id)).await },
                move |answer| {
                    let (Some(alert), Some(entry), Some(message)) =
                        (alert.upgrade(), entry.upgrade(), message.upgrade())
                    else {
                        return;
                    };
                    if checks.get() != check {
                        return;
                    }
                    // A read that failed leaves the answer to the save, which checks again.
                    let available = !matches!(answer, Ok(Ok(false)));
                    show(&alert, &entry, &message, &keyword_check(&keyword, available));
                },
            ));
        };
        check(&self.entry);
        self.entry.connect_changed(check);
    }

    // A blank keyword takes the query's away.
    pub(crate) fn connect_set(&self, set: impl Fn(String) + 'static) {
        let entry = self.entry.downgrade();
        self.alert.connect_response(None, move |_, response| {
            if response == SET
                && let Some(entry) = entry.upgrade()
            {
                set(keyword_in(&entry));
            }
        });
    }
}

fn keyword_in(entry: &adw::EntryRow) -> String {
    entry.text().trim().to_owned()
}

fn show(alert: &adw::AlertDialog, entry: &adw::EntryRow, message: &gtk::Label, check: &KeywordCheck) {
    for class in ["error", "warning"] {
        message.remove_css_class(class);
    }
    entry.remove_css_class("error");
    match check {
        KeywordCheck::Valid => message.set_visible(false),
        KeywordCheck::Error(text) => {
            message.set_label(text);
            message.add_css_class("error");
            message.set_visible(true);
            entry.add_css_class("error");
        }
        KeywordCheck::Warning(text) => {
            message.set_label(text);
            message.add_css_class("warning");
            message.set_visible(true);
        }
    }
    alert.set_response_enabled(SET, !matches!(check, KeywordCheck::Error(_)));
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
