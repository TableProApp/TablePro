// A sign-in that the server put on a new device row of the same account finds the state file its last row left, bound
// to that row: after a removal, a reset by another device, or a row the server dropped while signed out (0081). The
// old row's keys go as Sign Out takes them, and the file moves to the new row with its sync tables, so nothing the
// person has not sent is lost and the device joins as a new one. Each step can run again after a crash.

use std::sync::Arc;

use super::{KeyService, KeyServiceParts, SystemClock};
use crate::api::device_store::HostDeviceStore;
use crate::api::error::{StateError, SyncError};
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
    let keys = KeyService::new(KeyServiceParts {
        origin,
        account,
        device_row: left_row,
        state: Arc::clone(&state),
        device_store: Arc::clone(device_store),
        // Never called: the erase sends nothing.
        transport: Arc::clone(transport),
        hooks: Arc::new(EngineHooks::new(Wake::new(), None)),
        clock: Arc::new(SystemClock),
    });
    keys.erase_replaced_row().await?;
    drop(keys);
    state.move_to_row(device_row.clone()).await?;
    drop(state);
    Ok(files.open(identity).await?)
}
