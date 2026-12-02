// Moving personal data between providers (0054, Moving between providers): to TablePro Sync from iCloud, back to iCloud,
// the first upload of a device that had none, and deleting the iCloud zone a move left behind. The app keeps the
// provider (0054, The provider key) and switches its engines once a call here returns.

mod arrival;
mod back;

use std::sync::Arc;

pub(crate) use arrival::Arrival;
pub(crate) use back::reopen_for_icloud;

use crate::api::cloudkit::{CloudKitFailure, CloudKitTransport};
use crate::api::control::{MoveBackPlan, MovePlan};
use crate::api::error::SyncError;
use crate::api::state::{MovePhase, MoveRow, Provider, Row, RowKey, StateFiles, StateIdentity};
use crate::cloudkit::modify::{CloudKitSync, IcloudCopy, copy_rows};
use crate::service::ServiceSync;
use tablepro_account::{PolicyGate, PolicyRead};

pub struct MoveParts {
    pub service: Arc<ServiceSync>,
    // The iCloud engine while iCloud is the personal provider.
    pub icloud: Option<Arc<CloudKitSync>>,
    // CloudKit while iCloud is not the provider, for the move back and the zone.
    pub cloudkit: Option<Arc<dyn CloudKitTransport>>,
    pub files: Arc<dyn StateFiles>,
    // The iCloud account whose state file this device used last (`SyncConfig::icloud_account`).
    pub icloud_account: Option<String>,
    // Whether the managed values allow the provider now (0055); checked right before each commit a move makes, so a
    // revocation between two steps commits nothing more.
    pub allowed: Allowed,
    // The account's, which a policy change takes (`MoveFence`).
    pub gate: Arc<PolicyGate>,
}

pub type Allowed = Arc<dyn Fn(Provider) -> bool + Send + Sync>;

// The policy's word on the move's target. A commit holds a read of the account's gate from its check until it lands,
// and a policy change waits for it, so the change lands before the commit (which is refused) or after it (and the
// next step is) (orchestrator ruling on 0055). A provider choice that ended the moves since this one began refuses it
// too (0086).
pub(crate) struct MoveFence<'a> {
    allowed: &'a Allowed,
    gate: &'a Arc<PolicyGate>,
    provider: Provider,
    service: &'a ServiceSync,
    began: u64,
}

impl MoveFence<'_> {
    fn fence(&self) -> Result<(), SyncError> {
        if self.service.moves_ended() != self.began {
            return Err(SyncError::Cancelled);
        }
        if (self.allowed)(self.provider) {
            Ok(())
        } else {
            Err(SyncError::NotAllowed {
                what: "a move to a provider the managed policy no longer allows",
            })
        }
    }

    // A step that commits nothing, which a change under way holds back.
    pub(crate) async fn check(&self) -> Result<(), SyncError> {
        let _read = self.gate.read().await;
        self.fence()
    }

    // Held until the commit after it lands.
    pub(crate) async fn hold(&self) -> Result<PolicyRead, SyncError> {
        let read = self.gate.read().await;
        self.fence()?;
        Ok(read)
    }
}

// What of the iCloud file's move to TablePro Sync a provider choice ends (0086).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    // The person chose another provider than the move's.
    Every,
    // Off told to the service iCloud runs on, which the Mac sends whenever iCloud stops, also as TablePro Sync's
    // service replaces it: a move that went through put personal data on TablePro Sync, and the file keeps its mark
    // until the person leaves it.
    Unfinished,
}

impl Ending {
    pub(crate) fn ends(self, phase: MovePhase) -> bool {
        self == Self::Every || phase == MovePhase::Open
    }
}

// How a move a restart cut short goes on, by the provider the app keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    FromIcloud,
    // iCloud traffic is forbidden: no last pass.
    FromIcloudWithoutIt,
    FirstUpload,
}

pub struct Mover {
    parts: MoveParts,
    // The moves ended before this one began.
    began: u64,
}

fn icloud_file(account: &str) -> StateIdentity {
    StateIdentity::ICloud {
        user_record_name: account.to_owned(),
    }
}

impl Mover {
    pub fn new(parts: MoveParts) -> Self {
        let began = parts.service.moves_ended();
        Self { parts, began }
    }

    fn policy(&self, provider: Provider) -> MoveFence<'_> {
        MoveFence {
            allowed: &self.parts.allowed,
            gate: &self.parts.gate,
            provider,
            service: &self.parts.service,
            began: self.began,
        }
    }

    // What the move sheet shows: what goes up, what stays on the device, and the secrets sealed into envelopes.
    pub async fn plan_move_to_service(&self) -> Result<MovePlan, SyncError> {
        self.parts.service.personal_plan().await
    }

    // A last iCloud pass, then iCloud stops for good on this device, and the service's snapshot meets each local record
    // against the copy both providers last shared: the move marker's, else this device's CloudKit base. A record the
    // zone no longer lists since another device moved it is deleted on the service unless its content changed there.
    // A move that stops short (`sync.move_incomplete` or any other error once iCloud stopped) leaves iCloud stopped,
    // since the stores may already hold what the service brought; calling it again goes on from there.
    // One that went through already is done, so calling it again moves nothing twice.
    pub async fn move_to_service(&self) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        self.move_from_icloud().await
    }

    async fn move_from_icloud(&self) -> Result<(), SyncError> {
        let icloud = self.parts.icloud.as_ref().ok_or(SyncError::NotAllowed {
            what: "move to TablePro Sync while iCloud is not the provider",
        })?;
        if icloud
            .open_move()
            .await?
            .is_some_and(|row| row.phase == MovePhase::Done)
        {
            return Ok(());
        }
        let policy = self.policy(Provider::Service);
        policy.check().await?;
        icloud.stop_for_move(&policy).await?;
        let copy = icloud.copy_for_move().await?;
        self.parts
            .service
            .run_arrival(Arrival::from_icloud(copy), &policy)
            .await?;
        icloud.finish_move(&policy).await
    }

    // The forward move with no iCloud call, while iCloud traffic is forbidden (0055: TablePro Sync forced,
    // `ICloudSyncAllowed` off) or once the last pass cannot run and the person goes ahead: iCloud stops at once with no
    // last pass and no zone fetch, and each record meets the service against this device's CloudKit base, so its unsent
    // iCloud edits merge rather than losing to the server. Deletions come from those bases and from the deletions the
    // zone sent this device's earlier passes (0086).
    // The engine may never have started, as when the values forbade iCloud at launch: the state file it used last
    // holds the bases then.
    pub async fn move_to_service_without_icloud(&self) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        self.move_from_icloud_without_it().await
    }

    async fn move_from_icloud_without_it(&self) -> Result<(), SyncError> {
        if let Some(icloud) = &self.parts.icloud {
            if icloud
                .open_move()
                .await?
                .is_some_and(|row| row.phase == MovePhase::Done)
            {
                return Ok(());
            }
            let policy = self.policy(Provider::Service);
            policy.check().await?;
            let copy = icloud.copy_without_icloud(&policy).await?;
            self.parts
                .service
                .run_arrival(Arrival::from_icloud(copy), &policy)
                .await?;
            return icloud.finish_move(&policy).await;
        }
        let account = self.parts.icloud_account.as_ref().ok_or(SyncError::NotAllowed {
            what: "move from an iCloud state file this device never used",
        })?;
        let state = self.parts.files.open(icloud_file(account)).await?;
        let held = match state.begin().await?.get(&RowKey::Move).await? {
            Some(Row::Move(row)) => Some(row.phase),
            _ => None,
        };
        if held == Some(MovePhase::Done) {
            return Ok(());
        }
        let moving = |phase| {
            Row::Move(MoveRow {
                from: Some(Provider::ICloud),
                target: Provider::Service,
                phase,
            })
        };
        let policy = self.policy(Provider::Service);
        if held.is_none() {
            let mut txn = state.begin().await?;
            txn.put(moving(MovePhase::Open)).await?;
            txn.commit_holding(Box::new(policy.hold().await?)).await?;
        }
        let copy = IcloudCopy {
            account: Some(account.clone()),
            ..copy_rows(state.as_ref(), false).await?
        };
        self.parts
            .service
            .run_arrival(Arrival::from_icloud(copy), &policy)
            .await?;
        let mut txn = state.begin().await?;
        txn.put(moving(MovePhase::Done)).await?;
        txn.commit_holding(Box::new(policy.hold().await?)).await?;
        Ok(())
    }

    // A device on no provider turning TablePro Sync on (0055, choices): no base to merge against, so the server's copy
    // wins and what it lacks goes up as a create. A device that was on TablePro Sync before, whose file kept its
    // personal bases while it was off, goes on from them instead: what only one side changed merges, and a field both
    // changed waits for the person (0104). An iCloud state file left from before goes, since its bases no longer say
    // anything of the device's records.
    pub async fn first_upload(&self) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        self.upload_first().await
    }

    async fn upload_first(&self) -> Result<(), SyncError> {
        if self.parts.icloud.is_some() {
            return Err(SyncError::NotAllowed {
                what: "first upload while iCloud is the provider",
            });
        }
        let policy = self.policy(Provider::Service);
        // The old file goes only under the values that let the upload start.
        let held = policy.hold().await?;
        if let Some(account) = &self.parts.icloud_account {
            self.parts
                .files
                .delete_holding(icloud_file(account), Box::new(held))
                .await?;
        } else {
            drop(held);
        }
        let arrival = if self.parts.service.keeps_personal_bases().await? {
            Arrival::Resume
        } else {
            Arrival::FirstUpload
        };
        self.parts.service.run_arrival(arrival, &policy).await.map(|_| ())
    }

    // How many iCloud records the move back deletes, which the person confirms first.
    pub async fn plan_move_to_icloud(&self) -> Result<MoveBackPlan, SyncError> {
        let back = self.move_back().await?;
        Ok(MoveBackPlan {
            icloud_deletions: u64::try_from(back.len()).unwrap_or(u64::MAX),
        })
    }

    // Refused unless `confirmed_deletions` is the count the plan gives now. Personal data then rests on the service, and
    // the app turns iCloud on as it does today.
    // Personal service sync rests from the moment the count is checked, so no pass changes the stores between what the
    // move keeps and what iCloud then reads; the `moves` row keeps it resting after a restart until the move ends.
    pub async fn move_to_icloud(&self, confirmed_deletions: u64) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        let mut back = self.move_back().await?;
        if u64::try_from(back.len()).unwrap_or(u64::MAX) != confirmed_deletions {
            return Err(SyncError::NotAllowed {
                what: "move back with another count of iCloud deletions than the person confirmed",
            });
        }
        let policy = self.policy(Provider::ICloud);
        policy.check().await?;
        self.parts.service.leave_for_icloud(&policy).await?;
        self.parts
            .service
            .set_mode(crate::service::ServiceMode::TeamsOnly)
            .await;
        back.held_now(&self.parts.service).await?;
        back.delete(&policy).await?;
        back.keep_the_rest(&policy).await?;
        drop(back);
        self.parts.service.left_for_icloud(&policy).await
    }

    // A move to TablePro Sync a restart cut short goes on, read and run as one move, so a provider chosen meanwhile,
    // which ends the moves under the same lock, leaves nothing to resume.
    pub async fn resume(&self, how: Resume) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        let open = self
            .parts
            .service
            .move_row()
            .await?
            .filter(|row| row.target == Provider::Service && row.phase == MovePhase::Open);
        let held = match how {
            Resume::FirstUpload => open.is_some_and(|row| row.from.is_none()),
            Resume::FromIcloud | Resume::FromIcloudWithoutIt => {
                open.is_some_and(|row| row.from == Some(Provider::ICloud)) || self.icloud_mark_open().await?
            }
        };
        if !held {
            return Ok(());
        }
        match how {
            Resume::FromIcloud => self.move_from_icloud().await,
            Resume::FromIcloudWithoutIt => self.move_from_icloud_without_it().await,
            Resume::FirstUpload => self.upload_first().await,
        }
    }

    // The iCloud file marks a move to TablePro Sync that has not ended, read through the engine when it runs and from
    // the file it used last when not, as on the forced move with iCloud forbidden.
    async fn icloud_mark_open(&self) -> Result<bool, SyncError> {
        let row = match (&self.parts.icloud, &self.parts.icloud_account) {
            (Some(icloud), _) => icloud.open_move().await?,
            (None, Some(account)) => {
                let state = self.parts.files.open(icloud_file(account)).await?;
                match state.begin().await?.get(&RowKey::Move).await? {
                    Some(Row::Move(row)) if row.target == Provider::Service => Some(row),
                    _ => None,
                }
            }
            (None, None) => None,
        };
        Ok(row.is_some_and(|row| row.phase == MovePhase::Open))
    }

    // A provider the person chose over a move this device made ends it (0086): personal sync rests on the service, which
    // stops an arrival in flight, the service file's row goes, and so does the iCloud file's mark of a move to TablePro
    // Sync that `ending` takes, so a later choice of iCloud syncs that file again as a move back leaves it, with nothing
    // deleted on iCloud.
    pub async fn end_moves(&self, ending: Ending) -> Result<(), SyncError> {
        self.parts.service.end_moves().await;
        let _moving = self.parts.service.moving().await;
        self.parts.service.drop_move().await?;
        let held = back::held_in_zone(&self.parts.service).await?;
        if let Some(icloud) = &self.parts.icloud {
            return icloud.end_move(&held, ending).await;
        }
        let Some(account) = &self.parts.icloud_account else {
            return Ok(());
        };
        let state = self.parts.files.open(icloud_file(account)).await?;
        let mut txn = state.begin().await?;
        if let Some(Row::Move(MoveRow {
            target: Provider::Service,
            phase,
            ..
        })) = txn.get(&RowKey::Move).await?
            && ending.ends(phase)
        {
            reopen_for_icloud(txn.as_mut(), &held).await?;
            txn.commit().await?;
        }
        Ok(())
    }

    // The person stays on TablePro Sync over a move back this device started that stopped short: personal data syncs
    // here again. What it deleted on iCloud stays deleted there, as the person confirmed, and the iCloud file is left as
    // the move left it.
    pub async fn stay_on_service(&self) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        if self.parts.icloud.is_some() {
            return Err(SyncError::NotAllowed {
                what: "stay on TablePro Sync while iCloud is the provider",
            });
        }
        let policy = self.policy(Provider::Service);
        self.parts.service.stay_over_move_back(&policy).await
    }

    // The zone a move left stays until the person deletes it, with this device's iCloud state file.
    pub async fn delete_icloud_zone(&self) -> Result<(), SyncError> {
        let _moving = self.parts.service.moving().await;
        if self.parts.icloud.is_some() {
            return Err(SyncError::NotAllowed {
                what: "delete the iCloud zone while iCloud is the provider",
            });
        }
        let account = self.parts.icloud_account.as_ref().ok_or(SyncError::NotAllowed {
            what: "delete an iCloud zone this device never used",
        })?;
        let transport = self.transport()?;
        let policy = self.policy(Provider::ICloud);
        policy.check().await?;
        match transport.delete_zone(account.clone()).await {
            Ok(()) | Err(CloudKitFailure::ZoneNotFound | CloudKitFailure::ZoneDeletedByUser) => {}
            Err(failure) => return Err(failure.into()),
        }
        let held = policy.hold().await?;
        self.parts
            .files
            .delete_holding(icloud_file(account), Box::new(held))
            .await?;
        Ok(())
    }

    fn transport(&self) -> Result<&Arc<dyn CloudKitTransport>, SyncError> {
        self.parts.cloudkit.as_ref().ok_or(SyncError::NotAllowed {
            what: "iCloud without a CloudKit transport",
        })
    }
}
