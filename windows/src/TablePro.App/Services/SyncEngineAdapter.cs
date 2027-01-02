using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Library is the one a team publish reads the saved connections from.
internal sealed class SyncEngineAdapter(TableProSync sync, ConnectionLibrary library) : ISyncEngine
{
    public IKeyFlows Keys => new KeyFlowsAdapter(sync);

    public ITeamCalls Team => new TeamCallsAdapter(sync, library);

    public SyncStatus Status => sync.Status;

    public IReadOnlyList<SyncScopeStatus> Scopes => sync.Scopes;

    public string? ServiceAccount => sync.ServiceAccount;

    public IAsyncEnumerable<SyncChanges> ReadChangesAsync(CancellationToken cancellationToken) =>
        sync.ReadChangesAsync(cancellationToken);

    public Task SyncNowAsync(SyncPassReason why) => sync.SyncNowAsync(why);

    public void Wake(SyncPassReason why) => sync.Wake(why);

    public Task SetCategoriesAsync(SyncCategories categories) => sync.SetCategoriesAsync(categories);

    public Task RecordHostChangesAsync(string kind, IReadOnlyList<string> written) =>
        sync.RecordHostChangesAsync(kind, written, []);

    public void SetHistoryWindow(int? entries) => sync.SetHistoryWindow(entries);

    public Task ChooseProviderAsync(SyncProvider provider) => sync.ChooseProviderAsync(provider);

    public Task<SyncUploadPlan> PlanUploadAsync() => sync.PlanUploadAsync();

    public Task<bool?> GetOpenUploadAsync() => sync.GetOpenUploadAsync();

    public Task<KeyState> GetKeyStateAsync() => sync.GetKeyStateAsync();

    public Task<IReadOnlyList<RecordApproval>> GetApprovalsAsync() => sync.GetApprovalsAsync();

    public Task DecideRecordApprovalAsync(RecordApproval approval, bool approve) =>
        sync.DecideRecordApprovalAsync(approval, approve);

    public Task<NewIdentityPlan> PlanNewIdentityAsync() => sync.PlanNewIdentityAsync();

    public Task ChooseForNewIdentityAsync(NewIdentityChoice choice, string account) =>
        sync.ChooseForNewIdentityAsync(choice, account);

    public Task CloseAsync() => sync.CloseAsync();

    public void Dispose() => sync.Dispose();
}

internal sealed class KeyFlowsAdapter(TableProSync sync) : IKeyFlows
{
    public Task<KeyState> GetKeyStateAsync() => sync.GetKeyStateAsync();

    public Task<RecoveryKeyDraft> BeginGenesisAsync() => sync.BeginGenesisAsync();

    public Task<GenesisOutcome> FinishGenesisAsync(string draft, IReadOnlyList<string> typed) =>
        sync.FinishGenesisAsync(draft, typed);

    public void DiscardKeyDraft(string draft) => sync.DiscardKeyDraft(draft);

    public Task<KeysSignOutOutcome> SignOutKeysAsync() => sync.SignOutKeysAsync();

    public Task<RotationDraft> BeginReplaceRecoveryKeyAsync(string recoveryKey) =>
        sync.BeginReplaceRecoveryKeyAsync(recoveryKey);

    public Task<FinishOutcome> FinishReplaceRecoveryKeyAsync(
        string draft,
        IReadOnlyList<string> typed,
        IReadOnlyList<string> keep) =>
        sync.FinishReplaceRecoveryKeyAsync(draft, typed, keep);

    public Task<IReadOnlyList<KeyNotice>> GetKeyNoticesAsync() => sync.GetKeyNoticesAsync();

    public Task DismissKeyNoticeAsync(string notice) => sync.DismissKeyNoticeAsync(notice);

    public Task<string> RequestApprovalAsync() => sync.RequestApprovalAsync();

    public Task<IReadOnlyList<ApprovalRequest>> GetApprovalRequestsAsync() => sync.GetApprovalRequestsAsync();

    public Task<ApprovalSession> ChooseApprovalRequestAsync(string request) => sync.ChooseApprovalRequestAsync(request);

    public Task<ApprovalSession> GetApprovalSessionAsync(string request) => sync.GetApprovalSessionAsync(request);

    public Task<ApprovalSession> ConfirmApprovalSessionAsync(string request) => sync.ConfirmApprovalSessionAsync(request);

    public Task ApprovalWordsDifferAsync(string request) => sync.ApprovalWordsDifferAsync(request);

    public Task CancelApprovalSessionAsync(string request) => sync.CancelApprovalSessionAsync(request);

    public Task SyncKeysNowAsync() => sync.SyncKeysNowAsync();

    public Task<IReadOnlyList<KeyDevice>> GetAccountDevicesAsync() => sync.GetAccountDevicesAsync();

    public Task<KeyDevice?> GetRowKeyDeviceAsync(string device) => sync.GetRowKeyDeviceAsync(device);

    public Task<KeyDevice?> RemoveDeviceRowAsync(string device) => sync.RemoveDeviceRowAsync(device);

    public Task<RemovalReview> BeginDeviceRemovalAsync(string recoveryKey, IReadOnlyList<string> lost) =>
        sync.BeginDeviceRemovalAsync(recoveryKey, lost);

    public Task FinishDeviceRemovalAsync(string review, IReadOnlyList<string> keep, IReadOnlyList<ReviewedMember> remove) =>
        sync.FinishDeviceRemovalAsync(review, keep, remove);

    public Task RecoverWithRecoveryKeyAsync(string recoveryKey) => sync.RecoverWithRecoveryKeyAsync(recoveryKey);

    public Task<PendingReset?> GetPendingResetAsync() => sync.GetPendingResetAsync();

    public Task<RecoveryKeyDraft> BeginResetAsync(ResetKind kind) => sync.BeginResetAsync(kind);

    public Task<PendingReset> FinishResetProposalAsync(string draft, IReadOnlyList<string> typed) =>
        sync.FinishResetProposalAsync(draft, typed);

    public Task CancelResetAsync(string reset, string? recoveryKey) => sync.CancelResetAsync(reset, recoveryKey);

    public Task<ResetActivation> ActivateResetAsync(string reset) => sync.ActivateResetAsync(reset);

    public Task<IReadOnlyList<ResetTeam>> GetTeamsOnlyYouConfirmAsync() => sync.GetTeamsOnlyYouConfirmAsync();

    public Task ResumeResetAsync(string reset) => sync.ResumeResetAsync(reset);
}

internal sealed class TeamCallsAdapter(TableProSync sync, ConnectionLibrary library) : ITeamCalls
{
    public TeamLibraryOwner? Owner => sync.GetTeamLibraryOwner();

    public Task<IReadOnlyList<TeamLibraryTeam>> GetTeamLibraryAsync(TeamLibraryOwner owner) => sync.GetTeamLibraryAsync(owner);

    public Task<IReadOnlyList<TeamScopeStatus>> GetTeamScopeStatusAsync(TeamLibraryOwner owner) =>
        sync.GetTeamScopeStatusAsync(owner);

    public IReadOnlyList<string> Scopes => [.. sync.Scopes.Select(scope => scope.Scope)];

    public Task<TeamPublish> PublishTeamSavedQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamFolderEdit> folders,
        IReadOnlyList<TeamQueryEdit> queries) => sync.PublishTeamSavedQueriesAsync(owner, teamId, folders, queries);

    public Task<TeamPublish> PublishTeamConnectionsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<Guid> connections) => sync.PublishTeamConnectionsAsync(owner, teamId, library, connections);

    public Task<TeamPublish> PublishTeamConnectionEditAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamConnectionCopy copy,
        SavedConnection edited,
        IReadOnlyList<TeamSecretChange> changes) => sync.PublishTeamConnectionEditAsync(owner, teamId, copy, edited, changes);

    public Task<ConnectionSecrets> GetTeamConnectionSecretsAsync(
        TeamLibraryOwner owner,
        string teamId,
        string connectionId) => sync.GetTeamConnectionSecretsAsync(owner, teamId, connectionId);

    public Task<TeamPublish> RemoveTeamItemsAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<TeamItemRef> items) =>
        sync.RemoveTeamItemsAsync(owner, teamId, items);

    public Task<IReadOnlyList<UnsentTeamEdit>> GetUnsentTeamEditsAsync(TeamLibraryOwner owner) =>
        sync.GetUnsentTeamEditsAsync(owner);

    public Task DiscardTeamEditsAsync(TeamLibraryOwner owner, string? teamId) => sync.DiscardTeamEditsAsync(owner, teamId);

    public Task DeleteTeamLibraryDataAsync(TeamLibraryOwner owner) => sync.DeleteTeamLibraryDataAsync(owner);

    public bool CanEditTogether(string vault) => sync.CanEditTogether(vault);

    public Task<ILiveQuery> OpenLiveQueryAsync(string vault, string queryId, string saved, string text, Action changed) =>
        sync.OpenLiveQueryAsync(vault, queryId, saved, text, changed);

    public Task<IReadOnlyList<UnsentLiveText>> GetUnsentLiveTextsAsync() => sync.GetUnsentLiveTextsAsync();

    public Task DiscardLiveTextAsync(string vault, string queryId) => sync.DiscardLiveTextAsync(vault, queryId);

    public Task StartLiveQueryOverAsync(string vault, string queryId) => sync.StartLiveQueryOverAsync(vault, queryId);

    public Task<IReadOnlyList<TeamConflict>> GetConflictsAsync() => sync.GetConflictsAsync();

    public Task ResolveConflictAsync(TeamConflict conflict, ConflictChoice keep) => sync.ResolveConflictAsync(conflict, keep);

    public Task SyncNowAsync() => sync.SyncNowAsync(SyncPassReason.Person);

    public Task SyncKeysNowAsync() => sync.SyncKeysNowAsync();

    public Task<TeamKeys> GetTeamKeysAsync(string team) => sync.GetTeamKeysAsync(team);

    public Task CreateTeamKeysAsync(string team) => sync.CreateTeamKeysAsync(team);

    public Task ConfirmMemberAsync(string team, string account, ShownAs shownAs) =>
        sync.ConfirmMemberAsync(team, account, shownAs);

    public Task RotateTeamKeyAsync(string team, IReadOnlyList<string> remove) => sync.RotateTeamKeyAsync(team, remove);

    public Task RestartTeamKeyAsync(string team, IReadOnlyList<string> confirm) => sync.RestartTeamKeyAsync(team, confirm);

    public Task<HeldRestart?> GetHeldTeamRestartAsync(string team) => sync.GetHeldTeamRestartAsync(team);

    public Task<IReadOnlyList<CredentialToRotate>> GetCredentialsToRotateAsync(string team) =>
        sync.GetCredentialsToRotateAsync(team);

    public Task AcceptTeamRestartAsync(string team, string signerIdentityKey) =>
        sync.AcceptTeamRestartAsync(team, signerIdentityKey);

    public Task<KeyFingerprint> GetOwnFingerprintAsync() => sync.GetOwnFingerprintAsync();

    public Task<KeyFingerprint> GetAccountFingerprintAsync(string account, ShownAs? shownAs) =>
        sync.GetAccountFingerprintAsync(account, shownAs);

    public Task WordsComparedAsync(string account, string identityKey, ShownAs shownAs) =>
        sync.WordsComparedAsync(account, identityKey, shownAs);

    public Task AccountWordsDifferAsync(string account, string identityKey) =>
        sync.AccountWordsDifferAsync(account, identityKey);

    public Task<KeyChange?> GetKeyChangeAsync(string account, ShownAs? shownAs) => sync.GetKeyChangeAsync(account, shownAs);

    public Task AcceptKeyChangeAsync(string account, string offeredIdentityKey, bool compared, ShownAs shownAs) =>
        sync.AcceptKeyChangeAsync(account, offeredIdentityKey, compared, shownAs);

    public Task<IReadOnlyList<KeyNotice>> GetKeyNoticesAsync() => sync.GetKeyNoticesAsync();

    public Task DismissKeyNoticeAsync(string notice) => sync.DismissKeyNoticeAsync(notice);

    public Task<TeamVaultList> GetTeamVaultsAsync(string team) => sync.GetTeamVaultsAsync(team);

    public Task<string> MakeVaultAsync(string team, string name, VaultPerson? owner) =>
        sync.MakeVaultAsync(team, name, owner);

    public Task RenameVaultAsync(string vault, string name) => sync.RenameVaultAsync(vault, name);

    public Task PutVaultPersonAsync(string vault, VaultPerson person, TeamRole role) =>
        sync.PutVaultPersonAsync(vault, person, role);

    public Task<VaultRemovalRisk?> GetVaultRemovalRiskAsync(string vault, string account) =>
        sync.GetVaultRemovalRiskAsync(vault, account);

    public Task RemoveVaultPersonAsync(string vault, string account, bool knowing) =>
        sync.RemoveVaultPersonAsync(vault, account, knowing);

    public Task<bool> OnlyThisAccountHasVaultKeyAsync(string vault) => sync.OnlyThisAccountHasVaultKeyAsync(vault);

    public Task DeleteVaultAsync(string vault) => sync.DeleteVaultAsync(vault);

    public Task<VaultKey?> GetVaultKeyAsync(string vault) => sync.GetVaultKeyAsync(vault);

    public Task<VaultKey> RequestVaultKeyAsync(string vault, VaultPerson? owner) =>
        sync.RequestVaultKeyAsync(vault, owner);

    public Task<ItemHistoryAccess> GetItemHistoryAccessAsync(string vault) => sync.GetItemHistoryAccessAsync(vault);

    public Task<ItemHistory> GetItemVersionsAsync(string vault, TeamItemRef item) => sync.GetItemVersionsAsync(vault, item);

    public Task<TeamPublish> RestoreItemVersionAsync(
        string vault,
        TeamItemRef item,
        string digest,
        string? currentDigest) => sync.RestoreItemVersionAsync(vault, item, digest, currentDigest);

    public Task ClearItemHistoryAsync(string vault, TeamItemRef item) => sync.ClearItemHistoryAsync(vault, item);

    public Task ClearVaultHistoryAsync(string vault) => sync.ClearVaultHistoryAsync(vault);

    public Task<IReadOnlyList<DeletedVaultItem>> GetDeletedVaultItemsAsync(string vault) =>
        sync.GetDeletedVaultItemsAsync(vault);

    public Task<TeamEncryptionReadiness> GetTeamEncryptionReadinessAsync(TeamLibraryOwner owner, string teamId) =>
        sync.GetTeamEncryptionReadinessAsync(owner, teamId);

    public Task<TeamConversion> TurnOnTeamEncryptionAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<string> acknowledged) => sync.TurnOnTeamEncryptionAsync(owner, teamId, acknowledged);

    public Task<TeamConversion> ResumeTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        sync.ResumeTeamConversionAsync(owner, teamId);

    public Task PauseTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        sync.PauseTeamConversionAsync(owner, teamId);

    public Task<TeamConversion?> GetTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        sync.GetTeamConversionAsync(owner, teamId);

    public Task<TeamConversion> DecideTeamItemsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemDecision> decisions) => sync.DecideTeamItemsAsync(owner, teamId, decisions);

    public Task<IReadOnlyList<TeamNamedItem>> GetTeamItemsToSendAgainAsync(TeamLibraryOwner owner, string teamId) =>
        sync.GetTeamItemsToSendAgainAsync(owner, teamId);

    public Task<TeamPublish> SendTeamItemsAgainAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items) => sync.SendTeamItemsAgainAsync(owner, teamId, items);

    public Task<TeamRestartPreview> GetTeamRestartPreviewAsync(TeamLibraryOwner owner, string teamId) =>
        sync.GetTeamRestartPreviewAsync(owner, teamId);

    public Task<int> RemoveUnreadableTeamItemsAsync(TeamLibraryOwner owner, string teamId) =>
        sync.RemoveUnreadableTeamItemsAsync(owner, teamId);

    public Task<QueryMoveAnswer> MoveSavedQueriesAsync(
        TeamLibraryOwner owner,
        QueryPlace source,
        QueryPlace target,
        string? toFolder,
        IReadOnlyList<TeamItemRef> items) => sync.MoveSavedQueriesAsync(owner, source, target, toFolder, items);

    public Task<IReadOnlyList<QueryMoveStatus>> GetQueryMovesAsync(TeamLibraryOwner owner) => sync.GetQueryMovesAsync(owner);

    public Task<bool> AnswerQueryMoveAsync(
        TeamLibraryOwner owner,
        QueryMoveStatus move,
        QueryMoveState.Differs? seen,
        QueryMoveKeep keep) => sync.AnswerQueryMoveAsync(owner, move, seen, keep);

    public Task DismissQueryMoveAsync(TeamLibraryOwner owner, QueryMoveStatus move) => sync.DismissQueryMoveAsync(owner, move);

    public Task<TeamPublish> SaveTeamQueryAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamQueryEdit opened,
        TeamQueryEdit edited) => sync.SaveTeamQueryAsync(owner, teamId, opened, edited);

    public Task<IReadOnlyList<TeamItemRef>> CopyTeamItemsToMyQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items) => sync.CopyTeamItemsToMyQueriesAsync(owner, teamId, items);
}
