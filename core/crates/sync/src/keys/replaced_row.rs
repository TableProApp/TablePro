// A sign-in that the server put on a new device row of the same account finds the state file its last row left, bound
// to that row: after a removal, a reset by another device, or a row the server dropped while signed out (0081). The
// old row's keys go as Sign Out takes them, and the file moves to the new row with its sync tables, so nothing the
// person has not sent is lost and the device joins as a new one. Each step can run again after a crash.

use std::sync::Arc;

use tablepro_keys::encoding::{AccountId, Origin};

use super::{KeyService, KeyServiceParts, SystemClock};
use crate::api::device_store::HostDeviceStore;
use crate::api::error::{StateError, SyncError};
use crate::api::ids::DeviceRowId;
use crate::api::state::{StateFiles, StateIdentity, StateStore};
use crate::api::transport::ServiceTransport;
use crate::engine::{EngineHooks, Wake};

// The state file of a TablePro Sync sign-in. A file of another account or server at its place stays refused.
pub async fn open_service_state(
    files: &dyn StateFiles,
    identity: StateIdentity,
    device_store: &Arc<dyn HostDeviceStore>,
    transport: &Arc<dyn ServiceTransport>,
) -> Result<Arc<dyn StateStore>, SyncError> {
    match files.open(identity.clone()).await {
        Err(StateError::WrongIdentity) => {}
        opened => return Ok(opened?),
    }
    let (Some(left), StateIdentity::Service { device_row, .. }) = (files.other_row(&identity).await?, &identity) else {
        return Err(StateError::WrongIdentity.into());
    };
    let StateIdentity::Service {
        origin,
        account,
        device_row: left_row,
        ..
    } = left.clone()
    else {
        return Err(StateError::WrongIdentity.into());
    };
    let state = files.open(left).await?;
    left_keys(&state, origin, account, left_row, device_store, transport)
        .erase_replaced_row()
        .await?;
    state.move_to_row(device_row.clone()).await?;
    drop(state);
    Ok(files.open(identity).await?)
}

// The keys another account or server left on this device go once a sign-in of another one opens, as Sign Out takes
// them and with no revoke, since this sign-in proves nothing for that row (0056, Erasing; 0107): what Sign Out Anyway
// or a sign-out the server caused kept. `state` is that sign-in's file, which keeps its sync tables for the person's
// choice of what it held.
pub async fn erase_left_sign_in(
    state: &Arc<dyn StateStore>,
    left: &StateIdentity,
    device_store: &Arc<dyn HostDeviceStore>,
    transport: &Arc<dyn ServiceTransport>,
) -> Result<(), SyncError> {
    let StateIdentity::Service {
        origin,
        account,
        device_row,
        ..
    } = left
    else {
        return Ok(());
    };
    left_keys(
        state,
        origin.clone(),
        *account,
        device_row.clone(),
        device_store,
        transport,
    )
    .erase_replaced_row()
    .await
}

fn left_keys(
    state: &Arc<dyn StateStore>,
    origin: Origin,
    account: AccountId,
    device_row: DeviceRowId,
    device_store: &Arc<dyn HostDeviceStore>,
    transport: &Arc<dyn ServiceTransport>,
) -> KeyService {
    KeyService::new(KeyServiceParts {
        origin,
        account,
        device_row,
        state: Arc::clone(state),
        device_store: Arc::clone(device_store),
        // Never called: the erase sends nothing.
        transport: Arc::clone(transport),
        hooks: Arc::new(EngineHooks::new(Wake::new(), None)),
        clock: Arc::new(SystemClock),
    })
}
