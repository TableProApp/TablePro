use std::num::NonZeroU64;

use tablepro_cloud_api::{answer_error, v2};

use super::Account;
use super::session::{Call, Session};
use super::sign_in::SIGN_IN_ELSEWHERE;
use crate::account_error::AccountError;
use crate::profile::{Device, Profile};

const FIELD_CHARACTERS: usize = 100;

const DEVICE_PAGE: NonZeroU64 = NonZeroU64::MIN.saturating_add(199);

// A server that keeps answering with a cursor cannot hold the session forever.
const DEVICE_PAGES: usize = 10;

impl Account {
    pub async fn profile(&self) -> Result<Profile, AccountError> {
        let mut session = self.session().await;
        let fetched = self.fetch_profile(&mut session).await;
        self.ended_by(&mut session, fetched).await
    }

    pub async fn devices(&self) -> Result<Vec<Device>, AccountError> {
        let mut session = self.session().await;
        let fetched = self.fetch_devices(&mut session).await;
        self.ended_by(&mut session, fetched).await
    }

    // Over the device limit, the refresh gives the freed slot to this device, and its error is the caller's.
    pub async fn remove_device(&self, device_id: &str) -> Result<(), AccountError> {
        {
            let mut session = self.session().await;
            let removed = self.delete_device(&mut session, device_id).await;
            self.ended_by(&mut session, removed).await?;
        }
        tracing::info!("removed a device from the account");
        let past_limit = self.inner.status.borrow().past_device_limit();
        let refreshed = self.refresh_entitlement().await;
        match (past_limit, refreshed) {
            (true, refreshed) => refreshed,
            (false, Err(error)) => {
                tracing::warn!(code = error.code(), %error, "the entitlement refresh after a device removal failed");
                Ok(())
            }
            (false, Ok(())) => Ok(()),
        }
    }

    pub(super) async fn fetch_profile(&self, session: &mut Session) -> Result<Profile, AccountError> {
        session.waited(Call::Profile)?;
        let bearer = self.bearer(session, false).await?;
        let answer = match self.api(bearer).get_me().await {
            Ok(answer) => Ok(answer.into_inner().into()),
            Err(error) => Err(answer_error(error).await.into()),
        };
        session.answered(Call::Profile, answer)
    }

    async fn fetch_devices(&self, session: &mut Session) -> Result<Vec<Device>, AccountError> {
        session.waited(Call::Devices)?;
        let api = self.api(self.bearer(session, false).await?);
        let mut devices = Vec::new();
        let mut cursor = None;
        for _ in 0..DEVICE_PAGES {
            self.reachable()?;
            let page = match api.list_devices(cursor.as_deref(), Some(DEVICE_PAGE)).await {
                Ok(answer) => answer.into_inner(),
                Err(error) => return session.answered(Call::Devices, Err(answer_error(error).await.into())),
            };
            devices.extend(page.data.into_iter().map(Device::from));
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        // Until the sign-in is bound to a row, any of this machine's may be its own.
        let machine = self.inner.settings.machine_id.as_str();
        for device in &mut devices {
            device.this_device = match session.device_id.as_deref() {
                Some(own) => device.id == own,
                None => device.machine_id == machine,
            };
        }
        Ok(devices)
    }

    async fn delete_device(&self, session: &mut Session, device_id: &str) -> Result<(), AccountError> {
        session.waited(Call::RemoveDevice)?;
        let bearer = self.bearer(session, false).await?;
        // No DPoP proof and no `If-Key-Device`: an account with no keys has no key device to name. An account with
        // end-to-end keys removes a row through the sync key flows, which sign one (core ADR 0051, Lifecycle and audit).
        let answer = match self.api(bearer).delete_device(device_id, None, None).await {
            Ok(_) => Ok(()),
            Err(error) => Err(answer_error(error).await.into()),
        };
        session.answered(Call::RemoveDevice, answer)
    }

    pub(super) async fn register(&self, session: &mut Session) -> Result<String, AccountError> {
        session.waited(Call::Register)?;
        let bearer = self.bearer(session, false).await?;
        let settings = &self.inner.settings;
        // An older server refuses a member it does not name, so only one that says it takes the install ID gets it.
        let install = self
            .takes_install_ids(session)
            .await?
            .then(|| settings.install_id.as_str().to_owned());
        let registration = v2::types::DeviceRegistration {
            app_version: field(&settings.device.app_version)?,
            install_id: install.as_deref().map(field).transpose()?,
            machine_id: field(settings.machine_id.as_str())?,
            name: field(&settings.device.name)?,
            os_version: field(&settings.device.os_version)?,
            platform: settings.client.platform,
        };
        let device = match self.api(bearer).register_device(&registration).await {
            Ok(answer) => Ok(answer.into_inner()),
            Err(error) => Err(answer_error(error).await.into()),
        };
        let device = match session.answered(Call::Register, device) {
            Err(AccountError::Refused { code, .. }) if code == SIGN_IN_ELSEWHERE => {
                return Err(self.sign_in_elsewhere(session).await);
            }
            answered => answered?,
        };
        session.device_id = Some(device.id.clone());
        session.registered_install = install;
        let held = self.held_entitlement();
        self.write_file(session, held).await;
        // Only a token refreshed after the registration names the device; a retry must not reuse the one before.
        session.access = None;
        self.bearer(session, true).await?;
        Ok(device.id)
    }

    // A row registered with no install ID, or another, registers again once the server takes one: it becomes this OS
    // user's, or the server refuses a sign-in it cannot move (core ADR 0097). A server out of reach leaves it for the
    // next refresh, and this one stops there: its token and API calls would wait out another answer window (0086).
    pub(super) async fn registers_again(&self, session: &mut Session) -> Result<bool, AccountError> {
        if session.registered_install.as_deref() == Some(self.inner.settings.install_id.as_str()) {
            return Ok(false);
        }
        match self.takes_install_ids(session).await {
            Ok(takes) => Ok(takes),
            Err(error @ AccountError::Unreachable(_)) => Err(error),
            Err(error) => {
                tracing::warn!(code = error.code(), %error, "whether the server takes an install ID is not known yet");
                Ok(false)
            }
        }
    }

    // From a company server's latest discovery, or the metadata of a server whose endpoints are compiled in, read once
    // a run.
    pub(super) async fn takes_install_ids(&self, session: &mut Session) -> Result<bool, AccountError> {
        let server = self.connection(session, false).await?;
        if let Some(discovered) = server.connection()?.discovered.as_ref() {
            return Ok(discovered.install_ids);
        }
        if let Some(known) = server.install_ids.get() {
            return Ok(*known);
        }
        session.waited(Call::Discovery)?;
        let read = crate::server::takes_install_ids(&self.inner.http, &server.target.origin).await;
        let takes = session.answered(Call::Discovery, read)?;
        self.reachable()?;
        Ok(*server.install_ids.get_or_init(|| takes))
    }
}

pub(super) fn field<T: TryFrom<String>>(text: &str) -> Result<T, AccountError> {
    let cleaned: String = text.chars().filter(|character| !character.is_control()).collect();
    let cleaned: String = cleaned.trim().chars().take(FIELD_CHARACTERS).collect();
    T::try_from(cleaned).map_err(|_| AccountError::Protocol(format!("{text:?} is not a device field the server takes")))
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn a_device_field_is_cleaned_and_cut_to_100_characters() {
        let long: v2::types::DeviceRegistrationName =
            field(&format!(" Ada's\u{7}laptop {}", "é".repeat(200))).expect("a name");
        let empty = field::<v2::types::DeviceRegistrationName>(" \n\t");

        assert!(long.starts_with("Ada'slaptop "));
        assert_eq!(long.chars().count(), 100);
        assert!(empty.is_err());
    }
}
