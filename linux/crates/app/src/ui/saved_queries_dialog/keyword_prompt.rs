use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::sql_syntax::keyword_snippet::CARET_MARKER;
use tablepro_session::runtime::Tasks;
use tablepro_storage::saved_queries::{keyword_form, shadows_sql_keyword};
use tablepro_storage::{SavedQueries, StorageError};
use uuid::Uuid;

use crate::i18n::{gettext, gettext_f, ngettext_f};
use crate::runtime::spawn_and_deliver;

// The macOS app's keyword field checks, in its wording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KeywordCheck {
    Valid,
    Error(String),
    Warning(String),
}

pub(super) fn keyword_check(trimmed: &str, available: bool) -> KeywordCheck {
    if trimmed.is_empty() {
        return KeywordCheck::Valid;
    }
    if trimmed.chars().any(char::is_whitespace) {
        return KeywordCheck::Error(gettext("Keyword cannot contain spaces"));
    }
    if let Err(error) = keyword_form(trimmed) {
        return KeywordCheck::Error(invalid_text(&error));
    }
    if !available {
        return KeywordCheck::Error(gettext("This keyword is already in use"));
    }
    if shadows_sql_keyword(trimmed) {
        return KeywordCheck::Warning(gettext_f(
            "Shadows the SQL keyword “{keyword}”",
            &[("keyword", &trimmed.to_uppercase())],
        ));
    }
    KeywordCheck::Valid
}

pub(super) fn asks_availability(trimmed: &str) -> bool {
    matches!(keyword_form(trimmed), Ok(Some(_)))
}

pub(super) fn keyword_failure_text(error: &StorageError) -> String {
    match error {
        StorageError::KeywordTaken => gettext("This keyword is already in use"),
        StorageError::KeywordInvalid { .. } => invalid_text(error),
        StorageError::NotFound => gettext("That saved query was deleted elsewhere."),
        _ => gettext("The keyword could not be set."),
    }
}

fn invalid_text(error: &StorageError) -> String {
    match error {
        StorageError::KeywordInvalid { max } => {
            let count = max.to_string();
            ngettext_f(
                "A keyword is one word of at most {count} visible character",
                "A keyword is one word of at most {count} visible characters",
                *max,
                &[("count", &count)],
            )
        }
        _ => gettext("Keyword cannot contain spaces"),
    }
}

// The handlers hold the widgets weakly, so the alert goes once it closes.
#[derive(Clone)]
pub(super) struct KeywordPrompt {
    pub(super) alert: adw::AlertDialog,
    pub(super) entry: adw::EntryRow,
    pub(super) message: gtk::Label,
}

pub(super) const SET: &str = "set";

impl KeywordPrompt {
    pub(super) fn new(current: &str) -> Self {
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
        alert.add_response("cancel", &gettext("Cancel"));
        alert.add_response(SET, &gettext("Set"));
        alert.set_response_appearance(SET, adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some(SET));
        alert.set_close_response("cancel");
        Self { alert, entry, message }
    }

    pub(super) fn follow(&self, store: SavedQueries, tasks: Tasks, connection: Option<Uuid>, id: Uuid) {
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
}

pub(super) fn keyword_in(entry: &adw::EntryRow) -> String {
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
