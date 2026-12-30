use tablepro_core::AuthMode;

use super::{SavedConnection, core_driver};

const MSSQL: &str = "mssql";

// The fields the Mac and iOS keep a SQL Server connection's sign-in in, which sync and the connections file carry.
const METHOD_FIELD: &str = "mssqlAuthMethod";
const ENTRA_SIGN_IN_FIELD: &str = "entraSignIn";

// The Apple apps' store and the sync records name the engine as the Mac does.
fn is_sql_server(driver: &str) -> bool {
    core_driver(driver) == MSSQL
}

// How a connection signs in, by its engine's name, its `auth_mode` and its fields, for a stored one and a sync record.
pub fn login_mode_of<'a>(
    driver: &str,
    auth_mode: AuthMode,
    field: impl Fn(&'static str) -> Option<&'a str>,
) -> AuthMode {
    if !is_sql_server(driver) || auth_mode != AuthMode::Password {
        return auth_mode;
    }
    // A method of `windows` stays a password login: signing in with this computer's own ticket or account would need
    // the person's consent on a shared connection first.
    match (field(METHOD_FIELD), field(ENTRA_SIGN_IN_FIELD)) {
        (Some("entra"), Some("token")) => AuthMode::EntraToken,
        _ => AuthMode::Password,
    }
}

impl SavedConnection {
    // How the connection signs in. `auth_mode` alone misses what a Mac wrote, so everything but the store and the sync
    // record reads this.
    pub fn login_mode(&self) -> AuthMode {
        login_mode_of(&self.driver_id, self.auth_mode, |key| {
            self.details.additional_fields.get(key).map(String::as_str)
        })
    }

    pub fn set_login_mode(&mut self, mode: AuthMode) {
        if !is_sql_server(&self.driver_id) {
            self.auth_mode = mode;
            return;
        }
        let was = self.login_mode();
        self.auth_mode = match mode {
            AuthMode::Kerberos => AuthMode::Kerberos,
            AuthMode::Password | AuthMode::EntraToken => AuthMode::Password,
        };
        let fields = &mut self.details.additional_fields;
        match mode {
            AuthMode::Kerberos => {
                fields.insert(METHOD_FIELD.to_owned(), "windows".to_owned());
            }
            AuthMode::EntraToken => {
                fields.insert(METHOD_FIELD.to_owned(), "entra".to_owned());
                fields.insert(ENTRA_SIGN_IN_FIELD.to_owned(), "token".to_owned());
            }
            // A browser sign-in reads as Password here, so only a real change takes the Mac's method away.
            AuthMode::Password if was != AuthMode::Password => {
                if let Some(method) = fields.get_mut(METHOD_FIELD) {
                    *method = "sql".to_owned();
                }
            }
            AuthMode::Password => {}
        }
    }

    // A whole-library write carries the details a Mac edited beside the `auth_mode` it was last given. A sign-in chosen
    // there takes the Kerberos mode with it, which would otherwise win. `sql` on a record that named no method is no
    // choice: a Mac's form starts from it.
    pub fn follow_login_fields(&mut self, before: &SavedConnection) {
        let sign_in = |saved: &SavedConnection| {
            [METHOD_FIELD, ENTRA_SIGN_IN_FIELD].map(|key| saved.details.additional_fields.get(key).cloned())
        };
        let (was, now) = (sign_in(before), sign_in(self));
        let left_windows = was[0] != now[0] && was[0].as_deref() == Some("windows");
        let chose_entra = was != now && now[0].as_deref() == Some("entra");
        if is_sql_server(&self.driver_id) && (left_windows || chose_entra) {
            self.auth_mode = AuthMode::Password;
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]
mod tests {
    use super::*;
    use crate::connections::field_trust::syncable_fields;

    fn connection(driver: &str, fields: &[(&str, &str)]) -> SavedConnection {
        let mut saved: SavedConnection = serde_json::from_value(serde_json::json!({
            "id": "6f1f0f0e-0000-4000-8000-000000000002",
            "name": "Sales",
            "driver_id": driver,
            "host": "sales.example.com",
            "port": 1433,
            "database": "sales",
            "username": "",
            "tls": tablepro_core::TlsConfig::verify_full(),
            "safe_mode": tablepro_core::SafeModeLevel::Silent,
            "external_access": tablepro_core::ExternalAccess::ReadOnly,
            "ai_policy": tablepro_core::AiPolicy::Ask,
        }))
        .unwrap();
        for (key, value) in fields {
            saved
                .details
                .additional_fields
                .insert((*key).to_owned(), (*value).to_owned());
        }
        saved
    }

    fn method(saved: &SavedConnection) -> (AuthMode, Option<&str>, Option<&str>) {
        let field = |key: &str| saved.details.additional_fields.get(key).map(String::as_str);
        (saved.auth_mode, field(METHOD_FIELD), field(ENTRA_SIGN_IN_FIELD))
    }

    #[test]
    fn a_connection_from_the_mac_signs_in_as_its_form_says() {
        let cases: [(&[(&str, &str)], AuthMode); 7] = [
            (&[], AuthMode::Password),
            (&[(METHOD_FIELD, "sql")], AuthMode::Password),
            (&[(METHOD_FIELD, "windows")], AuthMode::Password),
            (&[(METHOD_FIELD, "entra")], AuthMode::Password),
            (
                &[(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "browser")],
                AuthMode::Password,
            ),
            (
                &[(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "token")],
                AuthMode::EntraToken,
            ),
            // Left behind by a method the person moved away from.
            (
                &[(METHOD_FIELD, "sql"), (ENTRA_SIGN_IN_FIELD, "token")],
                AuthMode::Password,
            ),
        ];
        for (fields, expected) in cases {
            for driver in ["mssql", "SQL Server"] {
                assert_eq!(connection(driver, fields).login_mode(), expected, "{driver} {fields:?}");
            }
        }
    }

    #[test]
    fn a_stored_kerberos_login_wins_over_the_fields() {
        let mut saved = connection("mssql", &[(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "token")]);
        saved.auth_mode = AuthMode::Kerberos;

        assert_eq!(saved.login_mode(), AuthMode::Kerberos);
    }

    #[test]
    fn the_fields_mean_nothing_to_another_engine() {
        let fields = [(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "token")];
        let mut saved = connection("postgres", &fields);

        assert_eq!(saved.login_mode(), AuthMode::Password);
        saved.set_login_mode(AuthMode::Kerberos);
        assert_eq!(method(&saved), (AuthMode::Kerberos, Some("entra"), Some("token")));
    }

    #[test]
    fn a_mode_set_here_is_the_one_a_mac_reads() {
        let mut saved = connection("mssql", &[]);

        saved.set_login_mode(AuthMode::EntraToken);
        assert_eq!(method(&saved), (AuthMode::Password, Some("entra"), Some("token")));
        assert_eq!(saved.login_mode(), AuthMode::EntraToken);
        assert_eq!(
            syncable_fields(&saved.details.additional_fields),
            saved.details.additional_fields
        );

        saved.set_login_mode(AuthMode::Kerberos);
        assert_eq!(method(&saved), (AuthMode::Kerberos, Some("windows"), Some("token")));
        assert_eq!(saved.login_mode(), AuthMode::Kerberos);

        saved.set_login_mode(AuthMode::Password);
        assert_eq!(method(&saved), (AuthMode::Password, Some("sql"), Some("token")));
        assert_eq!(saved.login_mode(), AuthMode::Password);
    }

    #[test]
    fn a_password_login_never_gains_the_macs_field() {
        let mut fresh = connection("mssql", &[]);
        fresh.set_login_mode(AuthMode::Password);
        let mut kerberos = connection("mssql", &[]);
        kerberos.auth_mode = AuthMode::Kerberos;
        kerberos.set_login_mode(AuthMode::Password);

        assert_eq!(method(&fresh), (AuthMode::Password, None, None));
        assert_eq!(method(&kerberos), (AuthMode::Password, None, None));
    }

    #[test]
    fn saving_a_browser_sign_in_unchanged_leaves_it_to_the_mac() {
        let mut saved = connection("mssql", &[(METHOD_FIELD, "entra")]);

        saved.set_login_mode(AuthMode::Password);

        assert_eq!(method(&saved), (AuthMode::Password, Some("entra"), None));
    }

    #[test]
    fn a_form_save_carries_the_mode_over_the_stored_details() {
        let stored = connection("mssql", &[(METHOD_FIELD, "entra"), ("mssqlSchema", "sales")]);
        let mut form = connection("mssql", &[]);

        let untouched = stored.with_form(form.clone(), None).unwrap();
        form.set_login_mode(AuthMode::EntraToken);
        let changed = stored.with_form(form, None).unwrap();

        assert_eq!(untouched.details, stored.details);
        assert_eq!(method(&changed), (AuthMode::Password, Some("entra"), Some("token")));
        assert_eq!(
            changed.details.additional_fields.get("mssqlSchema").map(String::as_str),
            Some("sales")
        );
    }

    #[test]
    fn a_file_keeps_a_token_sign_in_and_not_a_browser_one() {
        let token = connection("mssql", &[(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "token")]);
        let browser = connection("mssql", &[(METHOD_FIELD, "entra")]);
        let password = connection("mssql", &[]);

        assert_eq!(token.portable(false).login_mode(), AuthMode::EntraToken);
        assert!(browser.portable(false).details.additional_fields.is_empty());
        assert!(!token.connects_like(&password));
    }

    #[test]
    fn a_sign_in_chosen_on_a_mac_takes_the_kerberos_mode_with_it() {
        type Fields = &'static [(&'static str, &'static str)];
        let token: Fields = &[(METHOD_FIELD, "entra"), (ENTRA_SIGN_IN_FIELD, "token")];
        let windows: Fields = &[(METHOD_FIELD, "windows")];
        let cases: [(Fields, Fields, AuthMode); 7] = [
            (windows, &[(METHOD_FIELD, "sql")], AuthMode::Password),
            (windows, &[(METHOD_FIELD, "entra")], AuthMode::Password),
            (windows, token, AuthMode::EntraToken),
            (windows, windows, AuthMode::Kerberos),
            (&[], token, AuthMode::EntraToken),
            (&[(METHOD_FIELD, "entra")], token, AuthMode::EntraToken),
            // A Mac shows a record with no method as `sql`, so a save there that changes something else adds it.
            (&[], &[(METHOD_FIELD, "sql")], AuthMode::Kerberos),
        ];
        for driver in ["mssql", "SQL Server"] {
            for (was, now, expected) in cases {
                let mut before = connection(driver, was);
                before.auth_mode = AuthMode::Kerberos;
                let mut edited = connection(driver, now);
                edited.auth_mode = AuthMode::Kerberos;

                edited.follow_login_fields(&before);

                assert_eq!(edited.login_mode(), expected, "{driver} {was:?} {now:?}");
            }
        }
    }
}
