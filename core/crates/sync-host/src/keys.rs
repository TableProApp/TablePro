// The names the key flows' answers carry (core ADR 0056): a key device's from the account's device rows, a team's and
// its members' from `Names`, and a credential's connection from the host's connection store.

use std::collections::HashMap;
use std::sync::Arc;

use tablepro_account::Account;
use tablepro_keys::encoding::{KeyDeviceId, TeamId};
use tablepro_keys::envelope::{EnvelopeId, ParentKind};
use tablepro_session::runtime::Tasks;
use tablepro_storage::ConnectionStore;
use tablepro_sync::api::ScopeName;
use tablepro_sync::api::key_flows::{AccountDevice, AccountFlows, DeviceFlows};
use uuid::Uuid;

use crate::engines::ServiceEngine;
use crate::names::{DeviceRows, Names};
use crate::service::{Call, SyncHost};

impl ServiceEngine {
    // The account's device rows as this engine's reads listed them, the ones gone since included.
    pub async fn device_rows(&self, account: Option<&Account>) -> DeviceRows {
        self.seen_rows
            .with(DeviceRows::read(account, self.binding.as_ref()).await)
    }

    // The names of `teams` and their members, read while the account holds this engine's sign-in.
    pub async fn names(&self, account: Option<&Account>, teams: &[TeamId]) -> Names {
        let scopes = self.sync.team_scopes().await.unwrap_or_else(|error| {
            tracing::debug!(code = error.code(), "the teams' scopes gave no names");
            Vec::new()
        });
        Names::read(account, self.binding.as_ref(), teams, &scopes).await
    }

    // `names` for a key that can wait for someone who left: no list has them any more.
    pub async fn key_names(&self, account: Option<&Account>, scope: TeamId) -> Names {
        let mut names = self.names(account, &[scope]).await;
        match self.keys.compared_names().await {
            Ok(compared) => names.fall_back_to(compared),
            Err(error) => tracing::debug!(code = error.code(), "the comparisons gave no names"),
        }
        names
    }
}

// A row's key device as `account_devices` names it, or from the row alone before this device pulled its certificate.
// Naming is best-effort: once the row is gone, a failed read must not lose the key device the key change takes.
pub async fn named_key_device(
    engine: &ServiceEngine,
    account: Option<&Account>,
    row: tablepro_sync::api::DeviceRowId,
    held: Option<KeyDeviceId>,
) -> Option<AccountDevice> {
    let key_device = held?;
    let certified = match engine.keys.account_devices().await {
        Ok(devices) => devices.into_iter().find(|certified| certified.key_device == key_device),
        Err(error) => {
            tracing::warn!(code = error.code(), "a removed row's key device was not named");
            None
        }
    };
    let mut device = certified.unwrap_or(AccountDevice {
        key_device,
        device: None,
        requested_by: None,
        name: None,
        platform: None,
        added_at_us: None,
        this_device: false,
        compared: false,
    });
    device.device = Some(row);
    let rows = engine.device_rows(account).await;
    Some(rows.name(device))
}

// The name and driver id of the host's connections, by id; a store that cannot be read names none.
async fn connection_names(tasks: &Tasks, store: ConnectionStore) -> HashMap<Uuid, (String, String)> {
    let loaded = tasks.spawn_blocking_task(move || store.load_blocking()).await;
    match loaded {
        Ok(Ok(connections)) => connections
            .iter()
            .map(|connection| (connection.id, (connection.name.clone(), connection.driver_id.clone())))
            .collect(),
        Ok(Err(error)) => {
            tracing::debug!(%error, "the connection store gave no names");
            HashMap::new()
        }
        Err(error) => {
            tracing::debug!(%error, "the connection store gave no names");
            HashMap::new()
        }
    }
}

// One envelope a removed party could read (core ADR 0056, Old data). `connection` is the parent's id when the parent is
// a connection, and `connection_name` and `connection_driver` its name and driver id in the host's connection store,
// None once it is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialToRotate {
    pub envelope: EnvelopeId,
    pub connection: Option<String>,
    pub connection_name: Option<String>,
    pub connection_driver: Option<String>,
}

pub fn credential(envelope: &EnvelopeId, names: &HashMap<Uuid, (String, String)>) -> CredentialToRotate {
    let connection = (envelope.parent_kind == ParentKind::Connection).then(|| envelope.parent_id.clone());
    let stored = connection
        .as_deref()
        .and_then(|id| tablepro_keys::encoding::uuid_from_wire(id).ok())
        .and_then(|id| names.get(&id).cloned());
    let (connection_name, connection_driver) = stored.map_or((None, None), |(name, driver)| (Some(name), Some(driver)));
    CredentialToRotate {
        envelope: envelope.clone(),
        connection,
        connection_name,
        connection_driver,
    }
}

impl SyncHost {
    // The envelopes a removed party could read, for "Credentials to rotate", judged with the team's copies this device
    // holds (core ADR 0101).
    pub fn credentials_to_rotate(&self, scope: ScopeName) -> Call<Vec<CredentialToRotate>> {
        let (slot, store, tasks) = (Arc::clone(&self.service), self.connections.clone(), self.tasks.clone());
        Call::run(async move {
            let engine = slot.engine().await?;
            let envelopes = engine.sync.credentials_to_rotate(scope).await?;
            let names = match store {
                Some(store)
                    if envelopes
                        .iter()
                        .any(|envelope| envelope.parent_kind == ParentKind::Connection) =>
                {
                    connection_names(&tasks, store).await
                }
                _ => HashMap::new(),
            };
            Ok(envelopes.iter().map(|envelope| credential(envelope, &names)).collect())
        })
    }
}
