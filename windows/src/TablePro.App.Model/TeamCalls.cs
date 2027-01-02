using TablePro.Interop;

namespace TablePro.App.Model;

// The core's Team Library and team key calls as the team models make them, so each model is tested without the core.
public interface ITeamCalls : ITeamEncryptionCalls, IQueryMoveCalls, IVaultCalls, IItemHistoryCalls, ILiveCalls
{
    // The owner the engine's sign-in binds Team Library to, null while there is no engine. A Team Library call takes the
    // owner the caller read under the sign-in it means, and another account's engine refuses it.
    TeamLibraryOwner? Owner { get; }

    Task<IReadOnlyList<TeamLibraryTeam>> GetTeamLibraryAsync(TeamLibraryOwner owner);

    Task<IReadOnlyList<TeamScopeStatus>> GetTeamScopeStatusAsync(TeamLibraryOwner owner);

    // The scopes the server's last answer named, by team id for a team's; empty until it answered.
    IReadOnlyList<string> Scopes { get; }

    Task<TeamPublish> PublishTeamSavedQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamFolderEdit> folders,
        IReadOnlyList<TeamQueryEdit> queries);

    // The saved connections named, as this computer's library holds them.
    Task<TeamPublish> PublishTeamConnectionsAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<Guid> connections);

    Task<TeamPublish> PublishTeamConnectionEditAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamConnectionCopy copy,
        SavedConnection edited,
        IReadOnlyList<TeamSecretChange> changes);

    Task<ConnectionSecrets> GetTeamConnectionSecretsAsync(TeamLibraryOwner owner, string teamId, string connectionId);

    Task<TeamPublish> RemoveTeamItemsAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<TeamItemRef> items);

    Task<IReadOnlyList<UnsentTeamEdit>> GetUnsentTeamEditsAsync(TeamLibraryOwner owner);

    Task DiscardTeamEditsAsync(TeamLibraryOwner owner, string? teamId);

    Task DeleteTeamLibraryDataAsync(TeamLibraryOwner owner);

    Task<IReadOnlyList<TeamConflict>> GetConflictsAsync();

    Task ResolveConflictAsync(TeamConflict conflict, ConflictChoice keep);

    // One pass now, as Upload before a sign-out asks.
    Task SyncNowAsync();

    // One pass of the engine that holds the account's keys, as a key page asks for when it opens.
    Task SyncKeysNowAsync();

    Task<TeamKeys> GetTeamKeysAsync(string team);

    Task CreateTeamKeysAsync(string team);

    Task ConfirmMemberAsync(string team, string account, ShownAs shownAs);

    Task RotateTeamKeyAsync(string team, IReadOnlyList<string> remove);

    Task RestartTeamKeyAsync(string team, IReadOnlyList<string> confirm);

    Task<HeldRestart?> GetHeldTeamRestartAsync(string team);

    Task<IReadOnlyList<CredentialToRotate>> GetCredentialsToRotateAsync(string team);

    Task AcceptTeamRestartAsync(string team, string signerIdentityKey);

    Task<KeyFingerprint> GetOwnFingerprintAsync();

    Task<KeyFingerprint> GetAccountFingerprintAsync(string account, ShownAs? shownAs);

    Task WordsComparedAsync(string account, string identityKey, ShownAs shownAs);

    Task AccountWordsDifferAsync(string account, string identityKey);

    Task<KeyChange?> GetKeyChangeAsync(string account, ShownAs? shownAs);

    Task AcceptKeyChangeAsync(string account, string offeredIdentityKey, bool compared, ShownAs shownAs);

    Task<IReadOnlyList<KeyNotice>> GetKeyNoticesAsync();

    Task DismissKeyNoticeAsync(string notice);
}

// The core's team encryption calls (core ADR 0152), which take the owner as the Team Library calls do.
public interface ITeamEncryptionCalls
{
    Task<TeamEncryptionReadiness> GetTeamEncryptionReadinessAsync(TeamLibraryOwner owner, string teamId);

    Task<TeamConversion> TurnOnTeamEncryptionAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<string> acknowledged);

    Task<TeamConversion> ResumeTeamConversionAsync(TeamLibraryOwner owner, string teamId);

    Task PauseTeamConversionAsync(TeamLibraryOwner owner, string teamId);

    Task<TeamConversion?> GetTeamConversionAsync(TeamLibraryOwner owner, string teamId);

    Task<TeamConversion> DecideTeamItemsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemDecision> decisions);

    Task<IReadOnlyList<TeamNamedItem>> GetTeamItemsToSendAgainAsync(TeamLibraryOwner owner, string teamId);

    Task<TeamPublish> SendTeamItemsAgainAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<TeamItemRef> items);

    Task<TeamRestartPreview> GetTeamRestartPreviewAsync(TeamLibraryOwner owner, string teamId);

    Task<int> RemoveUnreadableTeamItemsAsync(TeamLibraryOwner owner, string teamId);
}

// The core's calls that move a saved query, or save and copy a team's own (core ADR 0157), with the owner as above.
public interface IQueryMoveCalls
{
    Task<QueryMoveAnswer> MoveSavedQueriesAsync(
        TeamLibraryOwner owner,
        QueryPlace source,
        QueryPlace target,
        string? toFolder,
        IReadOnlyList<TeamItemRef> items);

    Task<IReadOnlyList<QueryMoveStatus>> GetQueryMovesAsync(TeamLibraryOwner owner);

    Task<bool> AnswerQueryMoveAsync(
        TeamLibraryOwner owner,
        QueryMoveStatus move,
        QueryMoveState.Differs? seen,
        QueryMoveKeep keep);

    Task DismissQueryMoveAsync(TeamLibraryOwner owner, QueryMoveStatus move);

    Task<TeamPublish> SaveTeamQueryAsync(TeamLibraryOwner owner, string teamId, TeamQueryEdit opened, TeamQueryEdit edited);

    Task<IReadOnlyList<TeamItemRef>> CopyTeamItemsToMyQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items);
}
