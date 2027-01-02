using System.Runtime.CompilerServices;
using System.Threading.Channels;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

internal static class SyncErrors
{
    public static CoreError Of(string code) => new(code, [code], code, null, null);
}

// The core's sync service as a script: each call is noted, and each answer is set beforehand.
internal sealed class FakeSyncEngine : ISyncEngine
{
    private readonly Channel<SyncChanges> _changes = Channel.CreateUnbounded<SyncChanges>();
    private readonly Lock _gate = new();
    private readonly List<string> _calls = [];

    public SyncStatus Status { get; set; } = SyncStatus.Off;

    public IReadOnlyList<SyncScopeStatus> Scopes { get; set; } = [];

    public string? ServiceAccount { get; set; }

    // What GetKeyStateAsync answers; Keys is the key flows ISyncEngine hands out.
    public KeyState KeysState { get; set; } = new KeyState.Approved(1, "D");

    public SyncUploadPlan Plan { get; set; } = new(12, 2, 1, 3);

    public bool? OpenUpload { get; set; }

    // Another account waits for a choice while this is set; the core answers sync.not_allowed otherwise.
    public NewIdentityPlan? Choice { get; set; }

    public CoreError? ChooseFails { get; set; }

    public CoreError? PassFails { get; set; }

    public bool IsDisposed { get; private set; }

    public bool IsClosed { get; private set; }

    // While set, a close returns once the test completes it.
    public Task? Closing { get; set; }

    public int? HistoryWindow { get; private set; }

    public FakeKeyFlows KeyFlows { get; } = new();

    public IKeyFlows Keys => KeyFlows;

    public FakeTeamCalls TeamCalls { get; } = new();

    public ITeamCalls Team => TeamCalls;

    public IReadOnlyList<string> Calls
    {
        get
        {
            lock (_gate)
            {
                return [.. _calls];
            }
        }
    }

    public void Raise(SyncChanges changes) => _changes.Writer.TryWrite(changes);

    public async IAsyncEnumerable<SyncChanges> ReadChangesAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        await foreach (var changes in _changes.Reader.ReadAllAsync(cancellationToken))
        {
            yield return changes;
        }
    }

    public Task SyncNowAsync(SyncPassReason why)
    {
        Note($"pass {why}");
        return PassFails is { } error ? Task.FromException(new TableProException(error)) : Task.CompletedTask;
    }

    public void Wake(SyncPassReason why) => Note($"wake {why}");

    public Task SetCategoriesAsync(SyncCategories categories)
    {
        Note($"categories {string.Join(',', categories.OffKinds)} passwords {categories.Passwords}");
        return Task.CompletedTask;
    }

    public Task RecordHostChangesAsync(string kind, IReadOnlyList<string> written)
    {
        Note($"host changes {kind} {string.Join(',', written)}");
        return Task.CompletedTask;
    }

    public void SetHistoryWindow(int? entries) => HistoryWindow = entries;

    public Task ChooseProviderAsync(SyncProvider provider)
    {
        Note($"choose {provider}");
        return ChooseFails is { } error ? Task.FromException(new TableProException(error)) : Task.CompletedTask;
    }

    public Task<SyncUploadPlan> PlanUploadAsync() => Task.FromResult(Plan);

    public Task<bool?> GetOpenUploadAsync() => Task.FromResult(OpenUpload);

    public Task<KeyState> GetKeyStateAsync()
    {
        ObjectDisposedException.ThrowIf(IsDisposed, this);
        return Task.FromResult(KeysState);
    }

    public IReadOnlyList<RecordApproval> Approvals { get; set; } = [];

    public Task<IReadOnlyList<RecordApproval>> GetApprovalsAsync() => Task.FromResult(Approvals);

    public Task DecideRecordApprovalAsync(RecordApproval approval, bool approve)
    {
        Note($"decide {approval.Record.RecordId} {approve}");
        return Task.CompletedTask;
    }

    public Task<NewIdentityPlan> PlanNewIdentityAsync() => Choice is { } plan
        ? Task.FromResult(plan)
        : Task.FromException<NewIdentityPlan>(new TableProException(SyncErrors.Of("sync.not_allowed")));

    public Task ChooseForNewIdentityAsync(NewIdentityChoice choice, string account)
    {
        Note($"new identity {choice} {account}");
        if (Choice?.Account != account)
        {
            return Task.FromException(new TableProException(SyncErrors.Of("sync.changed")));
        }

        Choice = null;
        ServiceAccount = account;
        return Task.CompletedTask;
    }

    public async Task CloseAsync()
    {
        if (Closing is { } closing)
        {
            await closing;
        }

        IsClosed = true;
    }

    public void Dispose()
    {
        IsDisposed = true;
        _changes.Writer.TryComplete();
    }

    private void Note(string call)
    {
        ObjectDisposedException.ThrowIf(IsDisposed, this);
        lock (_gate)
        {
            _calls.Add(call);
        }
    }
}

internal sealed class FakeSyncApp : ISyncHostApp
{
    private readonly Lock _gate = new();
    private readonly List<FakeSyncEngine> _opened = [];
    private readonly List<SyncConfiguration> _configurations = [];
    private readonly List<string> _notes = [];

    public SyncSettings Sync { get; set; } = new();

    public int? HistoryWindow { get; set; } = 5_000;

    public string? SignIn { get; set; } = "account-1";

    public PersonalSyncChoices SyncChoices { get; set; } = PersonalSyncChoices.Unrestricted;

    public CoreError? OpenFails { get; set; }

    // What an open waits for before it reaches the core, as the Team Library cleanup a sign-in started.
    public Task BeforeOpen { get; set; } = Task.CompletedTask;

    // While set, an open reaches the core and answers once the test completes it.
    public Task? Opening { get; set; }

    // Each open's engine, set up before it is handed over.
    public Action<FakeSyncEngine> Prepare { get; set; } = _ => { };

    public IReadOnlyList<FakeSyncEngine> Opened
    {
        get
        {
            lock (_gate)
            {
                return [.. _opened];
            }
        }
    }

    public IReadOnlyList<SyncConfiguration> Configurations
    {
        get
        {
            lock (_gate)
            {
                return [.. _configurations];
            }
        }
    }

    public IReadOnlyList<string> Notes
    {
        get
        {
            lock (_gate)
            {
                return [.. _notes];
            }
        }
    }

    public void UpdateSync(Func<SyncSettings, SyncSettings> change) => Sync = change(Sync);

    public Task BeforeOpenAsync() => BeforeOpen;

    public Task<ISyncEngine> OpenAsync(SyncConfiguration configuration)
    {
        lock (_gate)
        {
            _configurations.Add(configuration);
        }

        if (OpenFails is { } error)
        {
            return Task.FromException<ISyncEngine>(new TableProException(error));
        }

        var engine = new FakeSyncEngine();
        Prepare(engine);
        lock (_gate)
        {
            _opened.Add(engine);
        }

        return Opening is { } opening ? AnswerAsync(opening, engine) : Task.FromResult<ISyncEngine>(engine);
    }

    private static async Task<ISyncEngine> AnswerAsync(Task opening, FakeSyncEngine engine)
    {
        await opening;
        return engine;
    }

    public void Note(string what, CoreError failure)
    {
        lock (_gate)
        {
            _notes.Add($"{what}: {failure.Code}");
        }
    }
}

// The key calls as a script: each call is noted, its answer set beforehand, and Fails makes the named call throw.
internal sealed class FakeKeyFlows : IKeyFlows
{
    private readonly Lock _gate = new();
    private readonly List<string> _calls = [];

    public KeyState State { get; set; } = new KeyState.Approved(1, "D-THIS");

    public RecoveryKeyDraft Draft { get; set; } = new("DRAFT", Key, [2, 9]);

    public GenesisOutcome Genesis { get; set; } = GenesisOutcome.Created;

    public FinishOutcome Replace { get; set; } = FinishOutcome.Applied;

    // Holds the replace's answer until it completes.
    public TaskCompletionSource? ReplaceHold { get; set; }

    public IReadOnlyList<ReviewedDevice> Reviewed { get; set; } = [];

    public IReadOnlyList<ReviewedMember> Members { get; set; } = [];

    public IReadOnlyList<KeyDevice> Devices { get; set; } = [];

    // A row the server says holds a key device this computer has not pulled, by row id.
    public Dictionary<string, KeyDevice> RowKeys { get; } = new(StringComparer.Ordinal);

    public IReadOnlyList<ApprovalRequest> Requests { get; set; } = [];

    public IReadOnlyList<KeyNotice> Notices { get; set; } = [];

    public PendingReset? Reset { get; set; }

    // What a finished reset answers: the teams that have not taken the new certificate yet.
    public IReadOnlyList<TeamWaiting> TeamsWaiting { get; set; } = [];

    public IReadOnlyList<ResetTeam> TeamsOnlyYouConfirm { get; set; } = [];

    // Each session read answers the next of these, then the last again.
    public Queue<ApprovalSession> Sessions { get; } = new();

    // The call that throws, by name, with the error it throws, as often as Times says.
    public Dictionary<string, CoreError> Fails { get; } = new(StringComparer.Ordinal);

    public int StepUpsAsked { get; set; }

    public const string Key = "AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG-HHHH-JJJJ-KKKK-MMMM-NNNN-PPPP-QQQQ";

    public IReadOnlyList<string> Calls
    {
        get
        {
            lock (_gate)
            {
                return [.. _calls];
            }
        }
    }

    public Task<KeyState> GetKeyStateAsync() => Answer("key state", State);

    public Task<RecoveryKeyDraft> BeginGenesisAsync() => Answer("begin genesis", Draft);

    public Task<GenesisOutcome> FinishGenesisAsync(string draft, IReadOnlyList<string> typed) =>
        Answer($"finish genesis {draft} {string.Join(',', typed)}", Genesis);

    public void DiscardKeyDraft(string draft) => Note($"discard {draft}");

    // Runs once the erase is taken, as a service the erase started would.
    public Action? AfterSignOutKeys { get; set; }

    public Task<KeysSignOutOutcome> SignOutKeysAsync()
    {
        var answer = Answer("sign out keys", KeysSignOutOutcome.Revoked);
        AfterSignOutKeys?.Invoke();
        return answer;
    }

    public Task<RotationDraft> BeginReplaceRecoveryKeyAsync(string recoveryKey) =>
        Answer($"begin replace {recoveryKey}", new RotationDraft(Draft, Reviewed));

    public async Task<FinishOutcome> FinishReplaceRecoveryKeyAsync(
        string draft,
        IReadOnlyList<string> typed,
        IReadOnlyList<string> keep)
    {
        var outcome = await Answer(
            $"finish replace {draft} {string.Join(',', typed)} keep {string.Join(',', keep)}",
            Replace).ConfigureAwait(true);
        if (ReplaceHold is { } hold)
        {
            await hold.Task.ConfigureAwait(true);
        }

        return outcome;
    }

    public Task<IReadOnlyList<KeyNotice>> GetKeyNoticesAsync() => Answer("notices", Notices);

    public Task DismissKeyNoticeAsync(string notice) => Answer($"dismiss {notice}", true);

    public Task<string> RequestApprovalAsync() => Answer("request approval", "REQ-NEW");

    public Task<IReadOnlyList<ApprovalRequest>> GetApprovalRequestsAsync() => Answer("requests", Requests);

    public Task<ApprovalSession> ChooseApprovalRequestAsync(string request) =>
        Answer($"choose {request}", NextSession());

    public Task<ApprovalSession> GetApprovalSessionAsync(string request) =>
        Answer($"session {request}", NextSession());

    public Task<ApprovalSession> ConfirmApprovalSessionAsync(string request) =>
        Answer($"confirm {request}", NextSession());

    public Task ApprovalWordsDifferAsync(string request) => Answer($"differ {request}", true);

    public Task CancelApprovalSessionAsync(string request) => Answer($"cancel {request}", true);

    // What a key pass pulled, as another device's approval or the plan's keys.
    public Action? OnSyncKeys { get; set; }

    public async Task SyncKeysNowAsync()
    {
        await Answer("sync keys", true).ConfigureAwait(false);
        OnSyncKeys?.Invoke();
    }

    public Task<IReadOnlyList<KeyDevice>> GetAccountDevicesAsync() => Answer("devices", Devices);

    // The server's rows: a row holds the key device Devices lists on it, unless RowKeys says otherwise.
    public Task<KeyDevice?> GetRowKeyDeviceAsync(string device) => Answer(
        $"row key {device}",
        RowKeys.TryGetValue(device, out var held) ? held : Devices.FirstOrDefault(listed => listed.Device == device));

    public Task<KeyDevice?> RemoveDeviceRowAsync(string device) => Answer(
        $"remove row {device}",
        RowKeys.TryGetValue(device, out var held) ? held : Devices.FirstOrDefault(listed => listed.Device == device));

    public Task<RemovalReview> BeginDeviceRemovalAsync(string recoveryKey, IReadOnlyList<string> lost) =>
        Answer($"begin removal {recoveryKey} {string.Join(',', lost)}", new RemovalReview("REVIEW", Reviewed, Members));

    public Task FinishDeviceRemovalAsync(string review, IReadOnlyList<string> keep, IReadOnlyList<ReviewedMember> remove) =>
        Answer(
            $"finish removal {review} keep {string.Join(',', keep)} remove {string.Join(',', remove.Select(member => member.Account))}",
            true);

    public Task RecoverWithRecoveryKeyAsync(string recoveryKey) => Answer($"recover {recoveryKey}", true);

    public Task<PendingReset?> GetPendingResetAsync() => Answer("pending reset", Reset);

    public Task<RecoveryKeyDraft> BeginResetAsync(ResetKind kind) => Answer($"begin reset {kind}", Draft);

    public Task<PendingReset> FinishResetProposalAsync(string draft, IReadOnlyList<string> typed) =>
        Answer($"finish reset {draft} {string.Join(',', typed)}", Reset ?? Pending("RESET", mine: true));

    public Task CancelResetAsync(string reset, string? recoveryKey) =>
        Answer($"cancel reset {reset} {recoveryKey ?? "this device"}", true);

    public Task<ResetActivation> ActivateResetAsync(string reset) =>
        Answer($"activate {reset}", new ResetActivation(TeamsWaiting));

    public Task<IReadOnlyList<ResetTeam>> GetTeamsOnlyYouConfirmAsync() => Answer("teams only you confirm", TeamsOnlyYouConfirm);

    public Task ResumeResetAsync(string reset) => Answer($"resume {reset}", true);

    public static PendingReset Pending(string reset, bool mine, DateTimeOffset? heldUntil = null) => new(
        reset,
        ResetKind.KeepScopeKeys,
        ResetState.Pending,
        mine,
        mine ? null : "Mac mini",
        DateTimeOffset.UnixEpoch,
        heldUntil ?? DateTimeOffset.UnixEpoch.AddDays(7));

    private ApprovalSession NextSession()
    {
        lock (_gate)
        {
            return Sessions.Count > 1 ? Sessions.Dequeue() : Sessions.Peek();
        }
    }

    private Task<T> Answer<T>(string call, T value)
    {
        Note(call);
        var name = call.Split(' ')[0] + (call.Contains(' ', StringComparison.Ordinal) ? " " + call.Split(' ')[1] : string.Empty);
        lock (_gate)
        {
            if (Fails.Remove(name, out var error) || Fails.Remove(call.Split(' ')[0], out error))
            {
                return Task.FromException<T>(new TableProException(error));
            }
        }

        return Task.FromResult(value);
    }

    private void Note(string call)
    {
        lock (_gate)
        {
            _calls.Add(call);
        }
    }
}

// The team calls as a script, as FakeKeyFlows is: each call noted, its answer set beforehand, Fails throwing once.
internal sealed partial class FakeTeamCalls : ITeamCalls
{
    private readonly Lock _gate = new();
    private readonly List<string> _calls = [];

    public IReadOnlyList<TeamLibraryTeam> Teams { get; set; } = [];

    public IReadOnlyList<TeamScopeStatus> Statuses { get; set; } = [];

    public IReadOnlyList<string> Scopes { get; set; } = [];

    public List<UnsentTeamEdit> Unsent { get; } = [];

    public List<TeamConflict> Conflicts { get; } = [];

    public TeamPublish Publish { get; set; } = new(2, 0, 0, null);

    // What the team keeps for each connection by its id, as the core opens it for where the copy points.
    public Dictionary<string, ConnectionSecrets> Secrets { get; } = new(StringComparer.OrdinalIgnoreCase);

    // The teams a read after the secrets' read answers with, as a pull that landed between them.
    public IReadOnlyList<TeamLibraryTeam>? TeamsAfterSecrets { get; set; }

    public IReadOnlyList<CredentialToRotate> ToRotate { get; set; } = [];

    public TeamKeys? Keys { get; set; }

    // What a keys pass leaves the team at, when it reads something new.
    public TeamKeys? KeysAfterPass { get; set; }

    // Holds a keys pass until it completes.
    public TaskCompletionSource? KeysPassGate { get; set; }

    public IReadOnlyList<KeyNotice> Notices { get; set; } = [];

    // An upload clears the unsent edits only while this holds.
    public bool UploadSends { get; set; } = true;

    // What an upload leaves, where a test sets it.
    public List<UnsentTeamEdit>? UnsentAfterSyncNow { get; set; }

    public Dictionary<string, CoreError> Fails { get; } = new(StringComparer.Ordinal);

    // The engine's owner; a Team Library call naming another is refused as the core refuses it.
    public TeamLibraryOwner? Owner { get; set; } = new("https://api.tablepro.app", "acct-1");

    // The owner a pass gives an engine whose start had failed, as the core starts it again first.
    public TeamLibraryOwner? OwnerAfterSyncNow { get; set; }

    public IReadOnlyList<string> Calls
    {
        get
        {
            lock (_gate)
            {
                return [.. _calls];
            }
        }
    }

    // Holds a read of the library until it is set.
    public TaskCompletionSource? ReadGate { get; set; }

    public async Task<IReadOnlyList<TeamLibraryTeam>> GetTeamLibraryAsync(TeamLibraryOwner owner)
    {
        var teams = Answer("teams", Teams, owner);
        if (ReadGate is { } gate)
        {
            await gate.Task.ConfigureAwait(true);
        }

        return await teams.ConfigureAwait(true);
    }

    public Task<IReadOnlyList<TeamScopeStatus>> GetTeamScopeStatusAsync(TeamLibraryOwner owner) =>
        Answer("statuses", Statuses, owner);

    public Task<TeamPublish> PublishTeamSavedQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamFolderEdit> folders,
        IReadOnlyList<TeamQueryEdit> queries) =>
        Answer($"publish {teamId} {folders.Count} folders {queries.Count} queries", Publish, owner);

    public Task<TeamPublish> PublishTeamConnectionsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<Guid> connections) =>
        Answer($"publish {teamId} {connections.Count} connections", Publish, owner);

    public Task<TeamPublish> PublishTeamConnectionEditAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamConnectionCopy copy,
        SavedConnection edited,
        IReadOnlyList<TeamSecretChange> changes) =>
        Answer(
            $"edit {teamId} {edited.Name} {string.Join(',', changes.Select(change => change.Kind + "=" + (change.Value ?? "cleared")))}",
            Publish,
            owner);

    public Task<ConnectionSecrets> GetTeamConnectionSecretsAsync(TeamLibraryOwner owner, string teamId, string connectionId)
    {
        var answer = Answer($"secrets {teamId} {connectionId}", Secrets.GetValueOrDefault(connectionId) ?? ConnectionSecrets.None, owner);
        if (TeamsAfterSecrets is { } after)
        {
            Teams = after;
        }

        return answer;
    }

    public Task<IReadOnlyList<CredentialToRotate>> GetCredentialsToRotateAsync(string team) =>
        Answer($"credentials {team}", ToRotate);

    public Task<TeamPublish> RemoveTeamItemsAsync(TeamLibraryOwner owner, string teamId, IReadOnlyList<TeamItemRef> items) =>
        Answer($"remove {teamId} {string.Join(',', items.Select(item => item.Id))}", Publish, owner);

    public Task<IReadOnlyList<UnsentTeamEdit>> GetUnsentTeamEditsAsync(TeamLibraryOwner owner) =>
        Answer<IReadOnlyList<UnsentTeamEdit>>("unsent", [.. Unsent], owner);

    public Task DiscardTeamEditsAsync(TeamLibraryOwner owner, string? teamId)
    {
        var answer = Answer($"discard {teamId ?? "all"}", true, owner);
        if (answer.IsCompletedSuccessfully)
        {
            Unsent.Clear();
        }

        return answer;
    }

    public Task DeleteTeamLibraryDataAsync(TeamLibraryOwner owner) => Answer("delete data", true, owner);

    public Task<IReadOnlyList<TeamConflict>> GetConflictsAsync() =>
        Answer<IReadOnlyList<TeamConflict>>("conflicts", [.. Conflicts]);

    public Task ResolveConflictAsync(TeamConflict conflict, ConflictChoice keep)
    {
        var answer = Answer($"resolve {conflict.Record.RecordId} {keep}", true);
        if (answer.IsCompletedSuccessfully)
        {
            Conflicts.RemoveAll(each => each.Record == conflict.Record);
        }

        return answer;
    }

    public Task SyncNowAsync()
    {
        var answer = Answer("sync now", true);
        Owner ??= OwnerAfterSyncNow;
        if (answer.IsCompletedSuccessfully && UploadSends)
        {
            Unsent.RemoveAll(edit => !TeamLibraryModel.IsLost(edit));
        }

        if (answer.IsCompletedSuccessfully && UnsentAfterSyncNow is { } after)
        {
            Unsent.Clear();
            Unsent.AddRange(after);
        }

        return answer;
    }

    public async Task SyncKeysNowAsync()
    {
        await Answer("keys now", true).ConfigureAwait(true);
        if (KeysPassGate is { } gate)
        {
            await gate.Task.ConfigureAwait(true);
        }

        if (KeysAfterPass is { } read)
        {
            Keys = read;
        }
    }

    public Task<TeamKeys> GetTeamKeysAsync(string team) =>
        Answer($"team keys {team}", Keys ?? throw new InvalidOperationException("no keys scripted"));

    public Task CreateTeamKeysAsync(string team) => Answer($"create {team}", true);

    public Task ConfirmMemberAsync(string team, string account, ShownAs shownAs) =>
        Answer($"confirm {team} {account} as {shownAs?.Name}", true);

    public Task RotateTeamKeyAsync(string team, IReadOnlyList<string> remove) =>
        Answer($"rotate {team} {string.Join(',', remove)}", true);

    public Task RestartTeamKeyAsync(string team, IReadOnlyList<string> confirm) =>
        Answer($"restart {team} {string.Join(',', confirm)}", true);

    public Task<HeldRestart?> GetHeldTeamRestartAsync(string team) => Answer<HeldRestart?>($"held {team}", null);

    public Task AcceptTeamRestartAsync(string team, string signerIdentityKey) =>
        Answer($"accept restart {team} {signerIdentityKey}", true);

    public Task<KeyFingerprint> GetOwnFingerprintAsync() =>
        Answer("own words", new KeyFingerprint("own-ik", ["a", "b", "c", "d", "e"], "qr"));

    public Task<KeyFingerprint> GetAccountFingerprintAsync(string account, ShownAs? shownAs) =>
        Answer($"words {account}", new KeyFingerprint("their-ik", ["f", "g", "h", "i", "j"], "qr"));

    public Task WordsComparedAsync(string account, string identityKey, ShownAs shownAs) =>
        Answer($"words match {account} {identityKey} as {shownAs?.Name}", true);

    public Task AccountWordsDifferAsync(string account, string identityKey) =>
        Answer($"words differ {account} {identityKey}", true);

    public Task<KeyChange?> GetKeyChangeAsync(string account, ShownAs? shownAs) => Answer($"key change {account}", KeyChange);

    public KeyChange? KeyChange { get; set; }

    public Task AcceptKeyChangeAsync(string account, string offeredIdentityKey, bool compared, ShownAs shownAs) =>
        Answer($"accept change {account} {offeredIdentityKey} {compared} as {shownAs?.Name}", true);

    public Task<IReadOnlyList<KeyNotice>> GetKeyNoticesAsync() => Answer("notices", Notices);

    public Task DismissKeyNoticeAsync(string notice) => Answer($"dismiss {notice}", true);

    public List<QueryMoveStatus> Moves { get; } = [];

    public QueryMoveAnswer Moved { get; set; } = new(1, 0, [], [], null);

    // Holds a move until it completes.
    public TaskCompletionSource? MoveGate { get; set; }

    public bool AnswerKeepsBoth { get; set; }

    public async Task<QueryMoveAnswer> MoveSavedQueriesAsync(
        TeamLibraryOwner owner,
        QueryPlace source,
        QueryPlace target,
        string? toFolder,
        IReadOnlyList<TeamItemRef> items)
    {
        var moved = await Answer(
            $"move {string.Join(',', items.Select(item => item.Id))} {Name(source)} to {Name(target)}/{toFolder}",
            Moved,
            owner).ConfigureAwait(true);
        if (MoveGate is { } gate)
        {
            await gate.Task.ConfigureAwait(true);
        }

        return moved;
    }

    public Task<IReadOnlyList<QueryMoveStatus>> GetQueryMovesAsync(TeamLibraryOwner owner) =>
        Answer<IReadOnlyList<QueryMoveStatus>>("moves", [.. Moves], owner);

    public Task<bool> AnswerQueryMoveAsync(
        TeamLibraryOwner owner,
        QueryMoveStatus move,
        QueryMoveState.Differs? seen,
        QueryMoveKeep keep) =>
        Answer($"answer {move.Item.Id} {seen?.Source.Digest ?? "unseen"} {keep}", AnswerKeepsBoth, owner);

    public Task DismissQueryMoveAsync(TeamLibraryOwner owner, QueryMoveStatus move) =>
        Answer($"dismiss move {move.Item.Id}", Moves.Remove(move), owner);

    // The edits as they went up, since a call notes only their id.
    public List<(TeamQueryEdit Opened, TeamQueryEdit Edited)> Saved { get; } = [];

    // What a save leaves the library at.
    public Action<TeamQueryEdit>? SaveDoes { get; set; }

    // The queries that moved away, which the core refuses a save of.
    public HashSet<string> Gone { get; } = new(StringComparer.OrdinalIgnoreCase);

    public Task<TeamPublish> SaveTeamQueryAsync(
        TeamLibraryOwner owner,
        string teamId,
        TeamQueryEdit opened,
        TeamQueryEdit edited)
    {
        if (Gone.Contains(edited.Id))
        {
            return Task.FromException<TeamPublish>(new TableProException(SyncErrors.Of(TeamLibraryModel.ItemGone)));
        }

        var answer = Answer($"save {teamId} {edited.Id}", Publish, owner);
        if (answer.IsCompletedSuccessfully)
        {
            Saved.Add((opened, edited));
            SaveDoes?.Invoke(edited);
        }

        return answer;
    }

    // The copies' own references, the asked ones when null.
    public IReadOnlyList<TeamItemRef>? Copies { get; set; }

    public Task<IReadOnlyList<TeamItemRef>> CopyTeamItemsToMyQueriesAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items) =>
        Answer($"copy {teamId} {string.Join(',', items.Select(item => item.Id))}", Copies ?? items, owner);

    private static string Name(QueryPlace place) => place.TeamId ?? "mine";

    public TeamEncryptionReadiness Readiness { get; set; } = new(TeamEncryptionState.Off, 0, [], [], false);

    // What the next check answers once a start was refused, as the server found another reason.
    public TeamEncryptionReadiness? ReadinessAfterStart { get; set; }

    public TeamConversion? Conversion { get; set; }

    // What a start, a resume or an answer leaves the conversion at.
    public TeamConversion NextConversion { get; set; } = new(TeamConversionPhase.Done, 0, 0, []);

    public IReadOnlyList<TeamNamedItem> ToSendAgain { get; set; } = [];

    public TeamRestartPreview Preview { get; set; } = new(0, 0, 0);

    public Task<TeamEncryptionReadiness> GetTeamEncryptionReadinessAsync(TeamLibraryOwner owner, string teamId) =>
        Answer($"readiness {teamId}", Readiness, owner);

    public Task<TeamConversion> TurnOnTeamEncryptionAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<string> acknowledged)
    {
        var answer = Converts($"turn-on {teamId} {string.Join(',', acknowledged)}", owner);
        if (!answer.IsCompletedSuccessfully && ReadinessAfterStart is { } found)
        {
            Readiness = found;
        }

        return answer;
    }

    public Task<TeamConversion> ResumeTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        Converts($"resume {teamId}", owner);

    public Task PauseTeamConversionAsync(TeamLibraryOwner owner, string teamId)
    {
        var answer = Answer($"pause {teamId}", true, owner);
        if (answer.IsCompletedSuccessfully && Conversion is { } running)
        {
            Conversion = running with { Phase = TeamConversionPhase.Paused };
        }

        return answer;
    }

    public Task<TeamConversion?> GetTeamConversionAsync(TeamLibraryOwner owner, string teamId) =>
        Answer($"conversion {teamId}", Conversion, owner);

    public Task<TeamConversion> DecideTeamItemsAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemDecision> decisions) =>
        Converts(
            $"decide {teamId} {string.Join(',', decisions.Select(each => $"{each.KindName}/{each.Id}/{each.Digest}/{each.Keep}"))}",
            owner);

    public Task<IReadOnlyList<TeamNamedItem>> GetTeamItemsToSendAgainAsync(TeamLibraryOwner owner, string teamId) =>
        Answer($"to-send-again {teamId}", ToSendAgain, owner);

    public Task<TeamPublish> SendTeamItemsAgainAsync(
        TeamLibraryOwner owner,
        string teamId,
        IReadOnlyList<TeamItemRef> items) =>
        Answer($"send-again {teamId} {string.Join(',', items.Select(item => item.Id))}", Publish, owner);

    public Task<TeamRestartPreview> GetTeamRestartPreviewAsync(TeamLibraryOwner owner, string teamId) =>
        Answer($"restart-preview {teamId}", Preview, owner);

    public Task<int> RemoveUnreadableTeamItemsAsync(TeamLibraryOwner owner, string teamId) =>
        Answer($"remove-unreadable {teamId}", Teams.Sum(team => team.UnreadableItems), owner);

    private Task<TeamConversion> Converts(string call, TeamLibraryOwner owner)
    {
        var answer = Answer(call, NextConversion, owner);
        if (answer.IsCompletedSuccessfully)
        {
            Conversion = NextConversion;
        }

        return answer;
    }

    private Task<T> Answer<T>(string call, T value, TeamLibraryOwner owner)
    {
        if (owner != Owner)
        {
            lock (_gate)
            {
                _calls.Add(call + " refused");
            }

            return Task.FromException<T>(new TableProException(SyncErrors.Of("sync.team_library.other_owner")));
        }

        return Answer(call, value);
    }

    private Task<T> Answer<T>(string call, T value)
    {
        lock (_gate)
        {
            _calls.Add(call);
            var name = call.Split(' ')[0];
            if (Fails.Remove(name, out var error))
            {
                return Task.FromException<T>(new TableProException(error));
            }
        }

        return Task.FromResult(value);
    }
}
