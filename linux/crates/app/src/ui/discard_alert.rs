use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::workspace::PendingState;

const CANCEL: &str = "cancel";
const DISCARD: &str = "discard";
const SAVE: &str = "save";

/// What becomes of the unsaved changes a refresh would drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefreshChoice {
    Discard,
    Save,
}

/// Ask what to do with unsaved changes before a refresh drops them. A
/// save whose outcome nobody knows cannot run again until the table is
/// read, so one that is `unknown` offers no Save.
pub(crate) fn confirm_refresh(
    parent: Option<&impl IsA<gtk::Widget>>,
    body: &str,
    unknown: bool,
    chosen: impl Fn(RefreshChoice) + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(&crate::i18n::gettext("Discard Changes?")), Some(body));
    dialog.add_response(CANCEL, &crate::i18n::gettext("_Cancel"));
    if unknown {
        dialog.add_response(DISCARD, &crate::i18n::gettext("_Discard and Refresh"));
    } else {
        dialog.add_response(DISCARD, &crate::i18n::gettext("_Discard"));
        dialog.add_response(SAVE, &crate::i18n::gettext("_Save"));
        dialog.set_response_appearance(SAVE, adw::ResponseAppearance::Suggested);
    }
    dialog.set_response_appearance(DISCARD, adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    dialog.connect_response(None, move |_, response| match response {
        DISCARD => chosen(RefreshChoice::Discard),
        SAVE => chosen(RefreshChoice::Save),
        _ => {}
    });
    dialog.present(parent);
}

pub(crate) fn confirm_discard(
    parent: &impl IsA<gtk::Widget>,
    pending: usize,
    state: impl Fn() -> PendingState + 'static,
    discard: impl Fn() + 'static,
) {
    present(parent.as_ref(), pending, Rc::new(state), Rc::new(discard));
}

fn present(parent: &gtk::Widget, pending: usize, state: Rc<dyn Fn() -> PendingState>, discard: Rc<dyn Fn()>) {
    let current = state();
    if current == PendingState::Saving {
        return;
    }
    let unknown = matches!(current, PendingState::OutcomeUnknown(_));
    let body = if unknown {
        crate::i18n::gettext(
            "The last save may have changed the database. Discarding this draft does not undo changes already saved.",
        )
    } else {
        crate::i18n::ngettext_f(
            "{n} unsaved change on this tab will be lost, and Undo cannot bring it back.",
            "{n} unsaved changes on this tab will be lost, and Undo cannot bring them back.",
            pending,
            &[("n", &pending.to_string())],
        )
    };
    let dialog = adw::AlertDialog::new(Some(&crate::i18n::gettext("Discard Changes?")), Some(&body));
    dialog.add_response(CANCEL, &crate::i18n::gettext("_Cancel"));
    dialog.add_response(DISCARD, &crate::i18n::gettext("_Discard"));
    dialog.set_response_appearance(DISCARD, adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    let weak = parent.downgrade();
    dialog.connect_response(None, move |_, response| {
        if response != DISCARD {
            return;
        }
        match state() {
            PendingState::Saving => {}
            PendingState::OutcomeUnknown(_) if !unknown => {
                // A save can settle while the prompt is open; its first warning no longer applies.
                if let Some(parent) = weak.upgrade() {
                    present(&parent, pending, state.clone(), discard.clone());
                }
            }
            _ => discard(),
        }
    });
    dialog.present(Some(parent));
}
