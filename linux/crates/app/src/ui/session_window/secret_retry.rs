//! A failed connect whose secret the server refused offers to take it
//! again, and the retry asks for it rather than reading the keyring's
//! copy, which is the one that was just refused.

use tablepro_core::credentials::SecretKind;
use tablepro_core::{AuthMode, ConfigError, DriverError, SshFailure, TransportError};
use tablepro_session::{ConnectError, ConnectSource, SessionKey};
use tablepro_storage::{CredentialDemand, SavedConnection, SavedSshAuth};

use super::SessionWindow;

impl SessionWindow {
    /// Enter Password, on the failed page or in a failure's Details:
    /// connect again, asking for `kind` whatever the keyring holds. One
    /// for a failure that has moved on does nothing.
    pub(super) fn on_retry_with_new_secret(&self, key: &SessionKey, kind: SecretKind) {
        let offered = self
            .with_failure(key, |source, failure| {
                matches!(source, ConnectSource::Saved(_)) && failure.reenter.is_some_and(|refused| refused.kind == kind)
            })
            .unwrap_or(false);
        if !offered {
            return;
        }
        if let Some(taken) = self.take_failure(key) {
            self.reconnect(taken, CredentialDemand::reenter(kind));
        }
    }
}

/// The secret of `saved` that `error` says the server refused, when the
/// user can type it in TablePro.
///
/// A key's passphrase counts only when the keyring holds it: without
/// one, ssh asks for it at each connect anyway. A keyring that could
/// not be read refused nothing, so it is not offered: the retry's
/// prompt would say the server turned the secret down.
fn refused_secret(error: &ConnectError, saved: &SavedConnection) -> Option<SecretKind> {
    match error {
        ConnectError::Driver(DriverError::Auth { .. }) => {
            (saved.login_mode() == AuthMode::Password).then_some(SecretKind::DatabasePassword)
        }
        ConnectError::Driver(
            DriverError::AccessTokenRefused { .. }
            | DriverError::Config(ConfigError::AccessTokenMissing | ConfigError::AccessTokenInvalid),
        ) => Some(SecretKind::DatabasePassword),
        ConnectError::Driver(DriverError::Transport(TransportError::Ssh(SshFailure::AuthenticationRejected {
            ..
        }))) => match saved.ssh.as_ref().map(|ssh| &ssh.auth)? {
            SavedSshAuth::Password => Some(SecretKind::SshPassword),
            SavedSshAuth::PrivateKey {
                has_passphrase: true, ..
            } => Some(SecretKind::SshPassphrase),
            SavedSshAuth::PrivateKey { .. }
            | SavedSshAuth::Agent
            | SavedSshAuth::KeyboardInteractive
            | SavedSshAuth::None => None,
        },
        _ => None,
    }
}

/// The secret a failed connect offers to take again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefusedSecret {
    pub kind: SecretKind,
    // The database password is an access token.
    pub is_token: bool,
}

impl RefusedSecret {
    pub(super) fn of(error: &ConnectError, saved: &SavedConnection) -> Option<Self> {
        refused_secret(error, saved).map(|kind| Self {
            kind,
            is_token: kind == SecretKind::DatabasePassword && saved.login_mode() == AuthMode::EntraToken,
        })
    }

    /// The label of the failed page's button for typing it again.
    pub(super) fn label(self) -> String {
        match self.kind {
            SecretKind::DatabasePassword if self.is_token => crate::i18n::gettext("_Enter Access Token…"),
            SecretKind::DatabasePassword => crate::i18n::gettext("_Enter Password…"),
            SecretKind::SshPassword => crate::i18n::gettext("_Enter SSH Password…"),
            SecretKind::SshPassphrase => crate::i18n::gettext("_Enter Passphrase…"),
        }
    }
}

/// The kind an action target names, as `SecretKind::attribute` spells
/// it.
pub(super) fn secret_kind_named(name: &str) -> Option<SecretKind> {
    SecretKind::ALL.into_iter().find(|kind| kind.attribute() == name)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tablepro_core::TlsConfig;
    use tablepro_storage::{KeyringError, SavedSshConfig};
    use uuid::Uuid;

    use super::*;

    fn saved(auth_mode: AuthMode, ssh: Option<SavedSshAuth>) -> SavedConnection {
        SavedConnection {
            id: Uuid::new_v4(),
            name: "Prod".to_owned(),
            driver_id: "postgres".to_owned(),
            host: "db.example.com".to_owned(),
            port: 5432,
            database: "shop".to_owned(),
            username: "app".to_owned(),
            tls: TlsConfig::verify_full(),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode,
            ssh: ssh.map(|auth| SavedSshConfig {
                host: "bastion.example.com".to_owned(),
                port: None,
                username: Some("deploy".to_owned()),
                jump_hosts: Vec::new(),
                auth,
                enabled: true,
                kept_key_path: None,
                agent_socket: None,
                totp: Default::default(),
                remote_file: Default::default(),
                unknown: Default::default(),
            }),
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    fn ssh_rejected() -> ConnectError {
        ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
            SshFailure::AuthenticationRejected {
                user: "deploy".to_owned(),
                host: "bastion.example.com".to_owned(),
                methods: vec!["password".to_owned()],
            },
        )))
    }

    #[test]
    fn a_refused_database_login_offers_the_database_password() {
        let refused = ConnectError::Driver(DriverError::auth(None));

        assert_eq!(
            refused_secret(&refused, &saved(AuthMode::Password, None)),
            Some(SecretKind::DatabasePassword)
        );
        assert_eq!(
            refused_secret(&refused, &saved(AuthMode::Kerberos, None)),
            None,
            "a Kerberos login has no password to type"
        );
    }

    #[test]
    fn a_token_the_server_or_the_app_turned_down_is_offered_to_be_typed_again() {
        let mut token = saved(AuthMode::Password, None);
        token.driver_id = "mssql".to_owned();
        token.set_login_mode(AuthMode::EntraToken);
        let offered = |error: DriverError| RefusedSecret::of(&ConnectError::Driver(error), &token);

        for error in [
            DriverError::AccessTokenRefused { diagnostics: None },
            ConfigError::AccessTokenMissing.into(),
            ConfigError::AccessTokenInvalid.into(),
        ] {
            let refused = offered(error).expect("the token can be typed");
            assert_eq!(refused.kind, SecretKind::DatabasePassword);
            assert_eq!(refused.label(), "_Enter Access Token…");
        }
        assert_eq!(offered(ConfigError::AccessTokenNeedsTls.into()), None);
    }

    #[test]
    fn a_refused_ssh_login_offers_the_secret_the_keyring_holds_for_it() {
        let password = saved(AuthMode::Password, Some(SavedSshAuth::Password));
        let stored_passphrase = saved(
            AuthMode::Password,
            Some(SavedSshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/u/.ssh/id_ed25519")),
                has_passphrase: true,
            }),
        );
        let asked_by_ssh = saved(
            AuthMode::Password,
            Some(SavedSshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/u/.ssh/id_ed25519")),
                has_passphrase: false,
            }),
        );
        let agent = saved(AuthMode::Password, Some(SavedSshAuth::Agent));

        assert_eq!(
            refused_secret(&ssh_rejected(), &password),
            Some(SecretKind::SshPassword)
        );
        assert_eq!(
            refused_secret(&ssh_rejected(), &stored_passphrase),
            Some(SecretKind::SshPassphrase)
        );
        assert_eq!(refused_secret(&ssh_rejected(), &asked_by_ssh), None);
        assert_eq!(refused_secret(&ssh_rejected(), &agent), None);
    }

    #[test]
    fn too_many_failed_attempts_offers_no_secret() {
        let too_many = ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
            SshFailure::TooManyAuthenticationFailures {
                host: "bastion.example.com".to_owned(),
            },
        )));
        let auths = [
            SavedSshAuth::Password,
            SavedSshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/u/.ssh/id_ed25519")),
                has_passphrase: true,
            },
            SavedSshAuth::Agent,
        ];

        for auth in auths {
            let saved = saved(AuthMode::Password, Some(auth));
            assert_eq!(refused_secret(&too_many, &saved), None, "{:?}", saved.ssh);
        }
    }

    #[test]
    fn an_unreadable_keyring_offers_nothing_to_type_again() {
        let unreadable = ConnectError::Keyring(KeyringError::Secret {
            kind: SecretKind::SshPassword,
            error: tablepro_core::credentials::SecretError::Backend {
                detail: "broken".to_owned(),
                service_message: None,
            },
        });

        assert_eq!(
            refused_secret(&unreadable, &saved(AuthMode::Password, Some(SavedSshAuth::Password))),
            None,
            "a keyring read error was offered as a refused password"
        );
    }

    #[test]
    fn failures_a_secret_cannot_fix_offer_nothing() {
        let lost = ConnectError::Driver(DriverError::ConnectionLost {
            during: tablepro_core::LossPhase::Connect,
        });

        assert_eq!(refused_secret(&lost, &saved(AuthMode::Password, None)), None);
        let pg_hba = ConnectError::Driver(DriverError::LoginRefused(Box::new(
            tablepro_core::ServerDiagnostics::new(None, "no pg_hba.conf entry for host"),
        )));
        assert_eq!(
            refused_secret(&pg_hba, &saved(AuthMode::Password, None)),
            None,
            "a login the server's rules refused offered a new password"
        );
        assert_eq!(
            refused_secret(&ConnectError::Cancelled, &saved(AuthMode::Password, None)),
            None
        );
    }

    #[test]
    fn every_kind_round_trips_through_its_action_target() {
        for kind in SecretKind::ALL {
            assert_eq!(secret_kind_named(kind.attribute()), Some(kind));
        }
        assert_eq!(secret_kind_named("password"), None);
    }
}

#[cfg(test)]
mod window_tests {
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use secrecy::{ExposeSecret, SecretString};
    use tablepro_core::Credentials;
    use tablepro_core::credentials::{SecretError, SecretVault};
    use tablepro_session::RequestTarget;
    use tablepro_session::fakes::{EstablishCall, FakeCredentialSource};
    use tablepro_test_support::Call;

    use super::*;
    use crate::test_support::{descendants, finish_on_main, wait_until};
    use crate::ui::session_window::SessionWindowInput;
    use crate::ui::session_window::connect_failed_page::ConnectFailedPage;
    use crate::ui::session_window::tests::{Script, TestWindow, WAIT, refused};

    fn open_prompt(window: &SessionWindow) -> Option<adw::AlertDialog> {
        window
            .dialogs()
            .iter::<glib::Object>()
            .filter_map(|item| item.ok()?.downcast::<adw::AlertDialog>().ok())
            .next()
    }

    /// Type `secret` into the credential prompt the window shows and
    /// press its Connect, as the user would. Returns what the prompt
    /// said.
    fn answer_prompt(window: &SessionWindow, secret: &str, remember: bool) -> String {
        let mut shown = None;
        wait_until(WAIT, || {
            shown = open_prompt(window);
            shown.is_some()
        })
        .expect("a credential prompt");
        let alert = shown.expect("the prompt");
        let body = alert.body().to_string();
        let rows = alert.extra_child().expect("the prompt's rows");
        for row in descendants(&rows) {
            if let Some(entry) = row.downcast_ref::<adw::PasswordEntryRow>() {
                entry.set_text(secret);
            } else if let Some(switch) = row.downcast_ref::<adw::SwitchRow>() {
                switch.set_active(remember);
            }
        }
        assert!(
            crate::workspace::answer(window, "accept"),
            "the prompt has no Connect button"
        );
        body
    }

    fn password_of(call: &EstablishCall) -> Option<String> {
        match &call.request.target {
            RequestTarget::Network {
                credentials: Credentials::Password { password, .. },
                ..
            } => Some(password.expose_secret().to_owned()),
            _ => None,
        }
    }

    fn failed_page(window: &SessionWindow) -> ConnectFailedPage {
        window
            .content()
            .and_then(|child| child.downcast::<ConnectFailedPage>().ok())
            .expect("the failed page")
    }

    fn toasts(window: &SessionWindow) -> Vec<String> {
        window
            .imp()
            .toasts
            .borrow()
            .iter()
            .filter_map(|toast| toast.title().map(|title| title.to_string()))
            .collect()
    }

    fn password_loads(test: &TestWindow) -> usize {
        test.vault
            .calls()
            .iter()
            .filter(|call| **call == Call::Load(test.saved.id, SecretKind::DatabasePassword))
            .count()
    }

    #[gtk4::test]
    fn a_connect_the_user_starts_may_ask_for_what_is_missing() {
        let credentials = FakeCredentialSource::new();
        let test = TestWindow::with_script(
            "Attended",
            Script {
                credentials: Some(credentials.clone()),
                ..Script::default()
            },
        );

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("workspace");

        assert_eq!(credentials.refreshes(), [true]);
        assert!(test.connector.calls().iter().all(|call| call.attended));
    }

    #[gtk4::test]
    fn enter_password_asks_again_and_skips_the_refused_secret() {
        let test = TestWindow::with_script(
            "EnterPassword",
            Script {
                establish: vec![refused()],
                network: true,
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        finish_on_main(WAIT, async move {
            vault
                .store(id, SecretKind::DatabasePassword, &SecretString::from("old"), "label")
                .await
        })
        .expect("the store to end")
        .expect("the old password stored");
        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("connect-failed");
        let button = failed_page(&test.window)
            .reenter_button()
            .expect("an Enter Password button");
        assert_eq!(button.label().as_deref(), Some("_Enter Password…"));
        assert!(
            test.window
                .lookup_action("retry-with-new-secret")
                .is_some_and(|action| action.is_enabled())
        );
        let loads = password_loads(&test);

        button.emit_clicked();
        let asked = answer_prompt(&test.window, "new", true);
        test.wait_for_page("workspace");

        assert!(asked.contains("refused"), "{asked}");
        assert_eq!(password_loads(&test), loads, "the refused password was read again");
        let calls = test.connector.calls();
        assert_eq!(password_of(&calls[0]).as_deref(), Some("old"));
        assert_eq!(password_of(&calls[1]).as_deref(), Some("new"));
        assert_eq!(
            test.vault.stored_secret(id, SecretKind::DatabasePassword).as_deref(),
            Some("new"),
            "the password that worked was not remembered"
        );
    }

    #[gtk4::test]
    fn a_reconnect_uses_the_password_typed_without_remember() {
        let test = TestWindow::with_script(
            "ReenterReconnect",
            Script {
                establish: vec![refused()],
                network: true,
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        finish_on_main(WAIT, async move {
            vault
                .store(id, SecretKind::DatabasePassword, &SecretString::from("old"), "label")
                .await
        })
        .expect("the store to end")
        .expect("the old password stored");
        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("connect-failed");
        failed_page(&test.window)
            .reenter_button()
            .expect("an Enter Password button")
            .emit_clicked();
        answer_prompt(&test.window, "new", false);
        test.wait_for_page("workspace");

        WidgetExt::activate_action(&test.window, "win.reconnect", None).expect("win.reconnect");
        wait_until(WAIT, || test.connector.calls().len() == 3).expect("the reconnect");

        let calls = test.connector.calls();
        assert_eq!(
            password_of(&calls[2]).as_deref(),
            Some("new"),
            "the reconnect logged in with the refused password"
        );
        assert!(open_prompt(&test.window).is_none(), "the reconnect asked again");
        assert_eq!(
            test.vault.stored_secret(id, SecretKind::DatabasePassword).as_deref(),
            Some("old"),
            "a password typed without Remember was kept"
        );
    }

    #[gtk4::test]
    fn a_failure_no_password_fixes_offers_no_enter_password() {
        let lost = tablepro_session::fakes::FakeEstablish::Fail(ConnectError::Driver(DriverError::ConnectionLost {
            during: tablepro_core::LossPhase::Connect,
        }));
        let test = TestWindow::with_script(
            "NoEnterPassword",
            Script {
                establish: vec![lost],
                network: true,
                ..Script::default()
            },
        );
        let (vault, id) = (test.vault.clone(), test.saved.id);
        finish_on_main(WAIT, async move {
            vault
                .store(id, SecretKind::DatabasePassword, &SecretString::from("old"), "label")
                .await
        })
        .expect("the store to end")
        .expect("the password stored");

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("connect-failed");

        assert!(failed_page(&test.window).reenter_button().is_none());
        assert!(
            test.window
                .lookup_action("retry-with-new-secret")
                .is_some_and(|action| !action.is_enabled())
        );
    }

    #[gtk4::test]
    fn adoption_stores_remembered_secret_and_toasts_failure() {
        let test = TestWindow::with_script(
            "RememberRefused",
            Script {
                network: true,
                ..Script::default()
            },
        );
        test.vault.fail_store(SecretKind::DatabasePassword, SecretError::Locked);

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        let asked = answer_prompt(&test.window, "typed", true);
        test.wait_for_page("workspace");

        assert!(asked.contains("No password is saved"), "{asked}");
        assert_eq!(password_of(&test.connector.calls()[0]).as_deref(), Some("typed"));
        assert!(
            test.vault
                .calls()
                .contains(&Call::Store(test.saved.id, SecretKind::DatabasePassword)),
            "the typed password was not offered to the keyring"
        );
        wait_until(WAIT, || {
            toasts(&test.window)
                .iter()
                .any(|toast| toast == "The keyring is locked, so the password was not saved")
        })
        .expect("the refused save to be reported");
    }
}
