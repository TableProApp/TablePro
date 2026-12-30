use chrono::Utc;
use secrecy::SecretString;

use super::session::Session;
use super::sign_in::new_session_id;
use super::{Account, server_calls};
use crate::account_error::AccountError;
use crate::account_file::{self, AccountFile};
use crate::account_status::{AccountStatus, EntitlementProblem};
use crate::entitlement::{Entitlement, EntitlementError};

impl Account {
    // Without account.json no one is signed in, so the keyring stays shut: opening it can prompt. The Mac's entitlement
    // from before the core is the one exception.
    // A company server is discovered when a refresh first needs it, so an unreachable one never holds back what the
    // account file verifies.
    pub async fn restore(&self) {
        let mut session = self.session().await;
        let path = &self.inner.settings.account_file;
        let file = match account_file::read(path).await {
            Ok(Some(file)) => file,
            Ok(None) => {
                if !self.adopt_legacy(&mut session).await {
                    self.signed_out(&mut session);
                }
                return;
            }
            Err(error) => {
                tracing::warn!(code = error.code(), %error, "the account file was not read");
                AccountFile::default()
            }
        };
        if let Some(other) = file.server.as_deref().filter(|api| *api != self.current().api) {
            self.leave_other_server(&mut session, other).await;
            return;
        }
        if file.offline_only {
            self.restore_offline(&mut session, file).await;
            return;
        }
        let refresh = match self.current().vault.load_refresh_token().await {
            Ok(Some(refresh)) => refresh,
            Ok(None) => {
                if let Err(error) = account_file::remove(path).await {
                    tracing::warn!(code = error.code(), %error, "the account file was not removed");
                }
                self.signed_out(&mut session);
                return;
            }
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    %error,
                    "the keyring gave no account sign-in, so this run starts signed out"
                );
                self.signed_out(&mut session);
                return;
            }
        };
        self.restore_signed_in(&mut session, file, refresh);
    }

    fn restore_signed_in(&self, session: &mut Session, file: AccountFile, refresh: SecretString) {
        let tagged = self.current().is_company() && server_calls::tag_matches(&file, &refresh, &self.current().api);
        let licensed = match tagged {
            true => self.licensed_from(&file),
            false => Ok(None),
        };
        *session = Session {
            saved: Some(refresh.clone()),
            refresh: Some(refresh),
            device_id: file.device_id,
            registered_install: file.install_id,
            account_id: file.account_id,
            licensed: licensed.as_ref().ok().cloned().flatten(),
            // Kept untagged: a tag left stale by a failed write must not strand the sign-in, and the issuer only
            // narrows where the refresh token may go.
            issuer: file.issuer,
            id: Some(new_session_id()),
            ..Session::default()
        };
        let (entitlement, problem) = match (&licensed, file.entitlement.as_deref()) {
            (Err(error), _) => (None, Some(EntitlementProblem::RefreshFailed(error.clone()))),
            (Ok(_), None) => (None, None),
            (Ok(_), Some(token)) => self.kept(session, token),
        };
        if let Some(entitlement) = &entitlement {
            session.account_id = Some(entitlement.claims().sub.clone());
        }
        self.publish(session, entitlement, problem);
    }

    // A kept entitlement that expired still says who has paid, as it was before it expired.
    pub(super) fn kept(&self, session: &Session, token: &str) -> (Option<Entitlement>, Option<EntitlementProblem>) {
        match self.verify(session, token, Utc::now()) {
            Ok(entitlement) => (Some(entitlement), None),
            Err(AccountError::Entitlement(EntitlementError::Expired(at))) => {
                (self.lapsed(session, token, at), Some(EntitlementProblem::Expired))
            }
            Err(error) => {
                tracing::warn!(code = error.code(), %error, "the kept entitlement does not verify");
                (None, None)
            }
        }
    }

    // No sign-in goes with it, so the keyring stays shut.
    async fn restore_offline(&self, session: &mut Session, file: AccountFile) {
        match file
            .entitlement
            .as_deref()
            .map(|token| self.verify(session, token, Utc::now()))
        {
            Some(Ok(entitlement)) => {
                *session = Session::default();
                self.inner
                    .status
                    .send_replace(AccountStatus::Offline(Box::new(entitlement)));
            }
            kept => {
                if let Some(Err(error)) = kept {
                    tracing::warn!(code = error.code(), %error, "the imported offline file no longer verifies");
                }
                if let Err(error) = account_file::remove(&self.inner.settings.account_file).await {
                    tracing::warn!(code = error.code(), %error, "the account file was not removed");
                }
                self.signed_out(session);
            }
        }
    }
}
