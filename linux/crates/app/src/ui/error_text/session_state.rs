use std::collections::BTreeSet;

use tablepro_core::sql_syntax::SessionStateKind;

pub fn session_state_names(state: &BTreeSet<SessionStateKind>) -> String {
    let names: Vec<String> = state.iter().map(|kind| name(*kind)).collect();
    names.join(", ")
}

fn name(kind: SessionStateKind) -> String {
    match kind {
        SessionStateKind::TemporaryObjects => crate::i18n::gettext("temporary tables"),
        SessionStateKind::SessionSettings => crate::i18n::gettext("session settings"),
        SessionStateKind::UserVariables => crate::i18n::gettext("user variables"),
        SessionStateKind::PreparedStatements => crate::i18n::gettext("prepared statements"),
        SessionStateKind::HeldCursors => crate::i18n::gettext("cursors"),
        SessionStateKind::SessionLocks => crate::i18n::gettext("session locks"),
        SessionStateKind::Listeners => crate::i18n::gettext("LISTEN registrations"),
    }
}
