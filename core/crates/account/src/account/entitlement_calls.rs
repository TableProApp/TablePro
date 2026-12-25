use chrono::{DateTime, TimeDelta, Utc};
use tablepro_cloud_api::{answer_error, v2};

use super::Account;
use super::device_calls::field;
use super::server_state::Trust;
use super::session::{Call, Session};
use crate::account_error::AccountError;
use crate::account_file::{self, AccountFile};
use crate::account_status::AccountStatus;
use crate::entitlement::Entitlement;
use crate::license::LicenseError;
use crate::server::ServerError;

impl Account {
    // The file holds the token itself and passes the checks an online one does. tablepro.app's portal makes them, so
    // a company server takes none.
    pub async fn import_offline_file(&self, token: &str) -> Result<(), AccountError> {
        let token = token.trim();
        let mut session = self.inner.session.lock().await;
        if self.current().is_company() {
            return Err(ServerError::Unsupported("an offline file").into());
        }
        let entitlement = self.verify(&session, token, Utc::now())?;
        let signed_in = session.refresh.is_some();
        // Another account's file would show its plan, and identify its user, under this sign-in.
        if signed_in && self.account_id(&mut session).await? != entitlement.claims().sub {
            return Err(AccountError::OtherAccount);
        }
        let file = AccountFile {
            device_id: session.device_id.clone(),
            install_id: session.registered_install.clone(),
            account_id: Some(entitlement.claims().sub.clone()),
            entitlement: Some(token.to_owned()),
            offline_only: !signed_in,
            server: Some(self.current().api.clone()),
            ..AccountFile::default()
        };
        account_file::write(&self.inner.settings.account_file, &file).await?;
        tracing::info!(expires_at = %entitlement.expires_at(), signed_in, "imported an offline file");
        match signed_in {
            true => self.publish(&session, Some(entitlement), None),
            false => {
                self.inner
                    .status
                    .send_replace(AccountStatus::Offline(Box::new(entitlement)));
            }
        }
        Ok(())
    }

    // Call it after any change to the account too.
    pub async fn refresh_entitlement(&self) -> Result<(), AccountError> {
        let mut session = self.inner.session.lock().await;
        if session.refresh.is_none() {
            let signed_out = Err(AccountError::SignedOut);
            self.reschedule(&signed_out);
            return signed_out;
        }
        let fetched = self.fetch_entitlement(&mut session).await;
        self.settle(&mut session, fetched).await
    }

    // Back from the portal or another device, where a slot may have been freed.
    pub async fn refresh_past_device_limit(&self) -> Option<Result<(), AccountError>> {
        let past_limit = self.inner.status.borrow().past_device_limit();
        match past_limit {
            true => Some(self.refresh_entitlement().await),
            false => None,
        }
    }

    // A company server's license comes first: without it, nothing says which keys sign its entitlements.
    pub(super) async fn fetch_entitlement(&self, session: &mut Session) -> Result<(), AccountError> {
        session.waited(Call::Entitlement)?;
        if let Trust::Licensed(keys) = &self.current().trust {
            self.fetch_license(session, keys).await?;
            self.relicense(session).await;
        }
        let device_id = match session.device_id.clone() {
            Some(device_id) if !self.registers_again(session).await? => device_id,
            _ => self.register(session).await?,
        };
        let bearer = self.bearer(session, false).await?;
        let device = &self.inner.settings.device;
        let request = v2::types::EntitlementRequest {
            app_version: field(&device.app_version)?,
            os_version: field(&device.os_version)?,
        };
        let answer = match self.api(bearer).issue_entitlement(&device_id, &request).await {
            Ok(answer) => Ok(answer.into_inner()),
            Err(error) => Err(answer_error(error).await.into()),
        };
        let answer = session.answered(Call::Entitlement, answer)?;
        self.reachable()?;
        let entitlement = self.verify(session, &answer.token, Utc::now())?;
        session.account_id = Some(entitlement.claims().sub.clone());
        self.write_file(session, Some(entitlement.token().to_owned())).await;
        tracing::info!(features = entitlement.claims().features.len(), expires_at = %entitlement.expires_at(), "entitlement refreshed");
        self.publish(session, Some(entitlement), None);
        Ok(())
    }

    // The entitlement the status shows, which a write of the account file keeps.
    pub(super) fn held_entitlement(&self) -> Option<String> {
        self.inner.status.borrow().entitlement().map(|it| it.token().to_owned())
    }

    // Still checked, at the moment before it expired: what it names says who has paid, as a lapse while the app
    // runs keeps it too. Only its features stop.
    pub(super) fn lapsed(&self, session: &Session, token: &str, expired_at: DateTime<Utc>) -> Option<Entitlement> {
        self.verify(session, token, expired_at - TimeDelta::seconds(1)).ok()
    }

    // Against the server's keys: tablepro.app's or a stack's, or those a company server's license admitted.
    pub(super) fn verify(
        &self,
        session: &Session,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<Entitlement, AccountError> {
        let server = self.current();
        let machine = self.inner.settings.machine_id.as_str();
        match &server.trust {
            Trust::Fixed(keys) => Ok(Entitlement::verify(token, keys, &server.issuer, machine, now)?),
            Trust::Licensed(_) => {
                let licensed = session.licensed.as_ref().ok_or(LicenseError::NotInstalled)?;
                let entitlement = Entitlement::verify(token, &licensed.keys, &server.issuer, machine, now)?;
                Ok(entitlement.within(licensed.license.clone()))
            }
        }
    }
}
