// The sync surface the apps call (core ADRs 0054, 0056 and 0103): `SyncService` over `tablepro_sync_host::SyncHost`,
// its listener, the callbacks the apps implement, and Team Library.

mod cloudkit;
mod deleted_secrets;
mod events;
mod fingerprint_code;
mod history;
mod host;
mod key_records;
mod keys;
mod legacy;
mod live;
mod moves;
mod open;
mod profile_handover;
mod query_moves;
mod secrets;
mod service;
mod service_records;
mod team_encryption;
mod team_library;
#[cfg(test)]
mod tests;
mod vaults;

pub use cloudkit::{
    CloudKitAccount, CloudKitChanges, CloudKitDeletion, CloudKitFailure, CloudKitFetched, CloudKitField,
    CloudKitOutcome, CloudKitRecord, CloudKitTransport, CloudKitValue,
};
pub use fingerprint_code::{QrModulesInfo, fingerprint_qr_modules};
pub use host::{
    DeviceItemClassTag, DeviceItemTag, HostDeviceStore, HostSettings, SettingsCategoryArg, device_item_class,
};
#[cfg(windows)]
pub(crate) use host::{account_item_filters, account_item_of_target, device_item_target, device_store_error};
pub use keys::{
    AccountDeviceInfo, ApprovalRequestInfo, ApprovalSessionInfo, CredentialToRotateInfo, FingerprintInfo,
    FinishOutcomeTag, GenesisOutcomeTag, HeldRestartInfo, KeyChangeInfo, KeyNoticeInfo, KeyNoticeKindTag, KeyStateInfo,
    KeyVersionStateTag, LockCauseTag, MemberKeyStatusTag, MemberKeysInfo, NextVersionWaitInfo, PendingResetInfo,
    RecoveryKeyDraftInfo, RemovalReviewInfo, ResetActivatedInfo, ResetKindTag, ResetStateTag, ReviewedDeviceInfo,
    ReviewedMemberInfo, RotationDraftInfo, SessionEndTag, SessionPhaseTag, SessionRoleTag, ShownAsInfo,
    SignOutOutcomeTag, StopCauseTag, StoppedDeviceInfo, TeamKeysInfo, TeamNameInfo, TeamRoleTag, TeamWaitingInfo,
};
pub use legacy::{
    HostLegacyMirror, LegacyMetadataArg, LegacyRecordArg, LegacyStandingArg, LegacyStandingTag, LegacyTombstoneArg,
};
pub use live::{
    LiveEditInfo, LivePersonInfo, LivePhaseInfo, LiveQueryListener, LiveRangeInfo, LiveSelectionInfo, LiveStateInfo,
    LiveStepInfo, LiveTakenInfo, LiveTextBlockInfo, LiveUndoStepTag, UnsentLiveTextInfo, VaultLiveQuery,
};
pub use query_moves::{
    QueryCopyInfo, QueryMoveInfo, QueryMoveKeepTag, QueryMoveSeenArg, QueryMoveStateTag, QueryMoveStatusInfo,
    QueryPlaceTag, RefusedQueryMoveInfo, TeamFolderEditArg, TeamQueryEditArg,
};
pub use secrets::{HostSyncedSecrets, SyncedSecretParentTag, SyncedSecretRef};
pub use service::{
    ConflictChoiceTag, FieldApprovalInfo, HeldReasonTag, HeldRecordInfo, MoveBackPlanInfo, MovePlanInfo,
    NewIdentityChoiceTag, NewIdentityPlanInfo, PassReasonTag, RecordApprovalInfo, ScopeStatusInfo, SyncCategoriesArg,
    SyncConfig, SyncFailureInfo, SyncListener, SyncPhaseTag, SyncPlatformTag, SyncRecordRef, SyncService,
    SyncStatusInfo, TeamConflictInfo,
};
pub use team_encryption::{
    TeamAccessTag, TeamConnectionShownInfo, TeamConversionInfo, TeamConversionPhaseTag, TeamEncryptionBlockerTag,
    TeamEncryptionReadinessInfo, TeamEncryptionTag, TeamItemDecisionArg, TeamMemberShownInfo, TeamNamedItemInfo,
    TeamPersonAtRiskInfo, TeamRestartPreviewInfo, TeamRiskDeviceInfo, TeamRiskReasonTag, TeamUndecidedItemInfo,
    TeamUndecidedReasonTag,
};
pub use team_library::{
    LocalUseInfo, TeamCopyServerInfo, TeamDeclinedArg, TeamFolderArg, TeamImportedEditArg, TeamLibraryImportArg,
    TeamLibraryItemInfo, TeamLibraryItemRef, TeamLibraryKindTag, TeamLibraryOwnerArg, TeamLibraryTeamInfo,
    TeamPublishInfo, TeamQueryArg, TeamScopeStatusInfo, UnsentTeamEditInfo, UnsentTeamEditTag,
};
