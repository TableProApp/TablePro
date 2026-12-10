// Changing the personal provider (core ADR 0054, Moving between providers; 0055): the core side of each change, after
// which the app keeps the new provider and opens sync again with it.

use std::sync::Arc;

use tablepro_sync_host::moves::OpenMove;

use super::service::{MoveBackPlanInfo, MovePlanInfo, SyncService};
use crate::account::SyncProviderTag;
use crate::error::CoreError;
use crate::runtime::on_runtime;

// A move between providers this device started and the app has not finished: its target, and whether everything
// arrived, so the app keeps the target as its provider and opens sync again with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct OpenMoveInfo {
    pub target: SyncProviderTag,
    pub done: bool,
}

impl From<OpenMove> for OpenMoveInfo {
    fn from(open: OpenMove) -> Self {
        Self {
            target: open.target.into(),
            done: open.done,
        }
    }
}

#[uniffi::export]
impl SyncService {
    // The core side of moving personal data to `provider`, among what the managed policy allows: the forward move from
    // iCloud, the first upload from Off (or the return to the bases kept since Off, 0104), personal sync stopping, or
    // TablePro Sync kept over a move back that stopped short. The move back to iCloud needs the count the person
    // confirmed, so it goes through `move_to_icloud`. The app then keeps the provider and opens sync again with it.
    pub async fn choose_provider(&self, provider: SyncProviderTag) -> Result<(), CoreError> {
        self.run(self.host.choose_provider(provider.into())).await
    }

    // A move this device started that the app has not finished: the app keeps `target` as its provider once `done`.
    // Answered once sync settled the moves it opened with, since a move sync ends is not one to take up. On the
    // runtime, since the state files and the engine start need it whatever thread the app calls from. TablePro Sync's
    // engine starts first, as a call that needs it does, so a move its file holds is never read as none while the
    // engine waits to start; a move needs a sign-in, so a device with none holds none.
    pub async fn open_move(self: Arc<Self>) -> Result<Option<OpenMoveInfo>, CoreError> {
        let host = Arc::clone(&self.host);
        on_runtime(&self.tasks, async move {
            Ok(host.open_move().await?.map(OpenMoveInfo::from))
        })
        .await
    }

    pub async fn plan_move_to_service(&self) -> Result<MovePlanInfo, CoreError> {
        Ok(self.run(self.host.plan_move_to_service()).await?.into())
    }

    // From iCloud: a last iCloud pass, iCloud stops, and each record meets the service's copy (0054). While the values
    // forbid iCloud traffic, no iCloud call runs and the copies meet the service against this device's CloudKit bases.
    pub async fn move_to_service(&self) -> Result<(), CoreError> {
        self.run(self.host.move_to_service()).await
    }

    // From iCloud once its last pass cannot run and the person goes ahead with what this device holds: no iCloud call
    // runs, and the copies meet the service against this device's CloudKit bases, so what other devices changed on
    // iCloud since this device's last pass stays there.
    pub async fn move_to_service_without_icloud(&self) -> Result<(), CoreError> {
        self.run(self.host.move_to_service_without_icloud()).await
    }

    // From Off: what this device holds goes up under the normal merge, the server's copy winning a conflict.
    pub async fn first_upload(&self) -> Result<(), CoreError> {
        self.run(self.host.first_upload()).await
    }

    pub async fn plan_move_to_icloud(&self) -> Result<MoveBackPlanInfo, CoreError> {
        Ok(self.run(self.host.plan_move_to_icloud()).await?.into())
    }

    // Refused unless the count is the plan's, which the person confirmed.
    pub async fn move_to_icloud(&self, confirmed_deletions: u64) -> Result<(), CoreError> {
        self.run(self.host.move_to_icloud(confirmed_deletions)).await
    }

    // The zone a move left, with this device's iCloud state file, once the person asks.
    pub async fn delete_icloud_zone(&self) -> Result<(), CoreError> {
        self.run(self.host.delete_icloud_zone()).await
    }
}
