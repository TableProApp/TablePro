use tablepro_core::ConnectionWarning;

use crate::i18n::{gettext, ngettext_f};

pub fn connection_warning_message(warning: ConnectionWarning) -> String {
    match warning {
        ConnectionWarning::EncryptionKeyNotUsed => {
            gettext("This file is not encrypted, so its encryption key was not used.")
        }
        ConnectionWarning::TlsNotUsed => {
            gettext("This connection is not encrypted. To encrypt it, set TLS to Require or a stricter mode.")
        }
        ConnectionWarning::PasswordExpires { days: Some(0) } => gettext("This account’s password expires today"),
        ConnectionWarning::PasswordExpires { days: Some(days) } => ngettext_f(
            "This account’s password expires in {n} day",
            "This account’s password expires in {n} days",
            days,
            &[("n", &days.to_string())],
        ),
        ConnectionWarning::PasswordExpires { days: None } => {
            gettext("This account’s password has expired. Change it now.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_in_its_last_days_says_how_many_are_left() {
        let expires = |days| connection_warning_message(ConnectionWarning::PasswordExpires { days });

        assert_eq!(expires(Some(7)), "This account’s password expires in 7 days");
        assert_eq!(expires(Some(1)), "This account’s password expires in 1 day");
        assert_eq!(expires(Some(0)), "This account’s password expires today");
        assert_eq!(expires(None), "This account’s password has expired. Change it now.");
    }
}
