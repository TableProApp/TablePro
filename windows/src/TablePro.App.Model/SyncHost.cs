using TablePro.Interop;

namespace TablePro.App.Model;

// The core's approval calls (core ADR 0044, Fields a pull applies only with approval), which SyncApprovals reads.
public interface ISyncApprovals
{
    SyncStatus Status { get; }

    Task<IReadOnlyList<RecordApproval>> GetApprovalsAsync();

    Task DecideRecordApprovalAsync(RecordApproval approval, bool approve);
}

// The core's sync service as SyncHost drives it, so the rules are tested without the core.
public interface ISyncEngine : ISyncApprovals, IDisposable
{
    IReadOnlyList<SyncScopeStatus> Scopes { get; }

    string? ServiceAccount { get; }

    IAsyncEnumerable<SyncChanges> ReadChangesAsync(CancellationToken cancellationToken);

    Task SyncNowAsync(SyncPassReason why);

    void Wake(SyncPassReason why);

    Task SetCategoriesAsync(SyncCategories categories);

    // Records of `kind` a store the app keeps itself wrote, so the next pass reads them.
    Task RecordHostChangesAsync(string kind, IReadOnlyList<string> written);

    void SetHistoryWindow(int? entries);

    Task ChooseProviderAsync(SyncProvider provider);

    Task<SyncUploadPlan> PlanUploadAsync();

    Task<bool?> GetOpenUploadAsync();

    Task<KeyState> GetKeyStateAsync();

    Task<NewIdentityPlan> PlanNewIdentityAsync();

    Task ChooseForNewIdentityAsync(NewIdentityChoice choice, string account);

    // The same service's end-to-end key calls.
    IKeyFlows Keys { get; }

    // The same service's Team Library and team key calls.
    ITeamCalls Team { get; }

    // No pass runs after it, and it returns once the one in flight ended and its commits landed.
    Task CloseAsync();
}

// The parts of the app the host reads and writes: the sync settings in settings.json, the history the PC keeps, and
// the sign-in the account holds now.
public interface ISyncHostApp
{
    SyncSettings Sync { get; }

    void UpdateSync(Func<SyncSettings, SyncSettings> change);

    // Null keeps every entry.
    int? HistoryWindow { get; }

    // The signed-in account's id, null while signed out.
    string? SignIn { get; }

    // Done once nothing that must come before a service opens is left, as the Team Library cleanup a sign-in started.
    Task BeforeOpenAsync();

    // What the organization's policy leaves this PC, as the core works it out (core ADR 0055, PersonalSyncProvider).
    PersonalSyncChoices SyncChoices { get; }

    // Opens the service over the sign-in the account holds now; throws TableProException.
    Task<ISyncEngine> OpenAsync(SyncConfiguration configuration);

    // A failure the person did not ask about, for the log: its code only, since the detail can name what they hold.
    void Note(string what, CoreError failure);
}

public enum SyncRefusal
{
    // Another change to how this PC syncs is still running.
    Busy,

    // The account signed in or out after the person confirmed, so the open service may be another account's.
    SignInChanged,

    // The server keeps no personal data (core ADR 0051, Policies).
    ServerRefusesPersonalSync,

    // Another account's data waits for Move my data or Start empty, which comes first.
    AccountChoicePending,

    // The organization's policy leaves this PC no TablePro Sync.
    ManagedPolicy,
}

public abstract record UploadOutcome
{
    private UploadOutcome()
    {
    }

    public sealed record Uploaded : UploadOutcome
    {
        public static Uploaded Instance { get; } = new();
    }

    // Nothing personal goes up before this PC holds the account's keys (core ADR 0056).
    public sealed record NeedsKeys(KeyState State) : UploadOutcome;

    public sealed record Refused(SyncRefusal Reason) : UploadOutcome;

    public sealed record Failed(CoreError Error) : UploadOutcome;
}

// The app's one sync service (docs/decisions/0029-tablepro-sync.md): opened at launch on a PC that
// syncs and on first use otherwise, opened again after each sign-in change and provider change, since the core binds
// it to both. Everything runs on the UI thread, and Changed is raised there.
public sealed class SyncHost : IDisposable
{
    private readonly ISyncHostApp _app;
    private ISyncEngine? _engine;
    private Task<ISyncEngine?>? _opening;
    private CancellationTokenSource? _watch;
    private int _generation;
    private bool _started;
    private bool _moving;
    private bool _uploadResuming;
    private bool _disposed;
    private Task _categories = Task.CompletedTask;
    // Services a lease keeps past a sign-in change, and those closed meanwhile, disposed once their last lease ends.
    private readonly Dictionary<ISyncEngine, int> _leases = new(ReferenceEqualityComparer.Instance);
    private readonly HashSet<ISyncEngine> _retired = new(ReferenceEqualityComparer.Instance);
    // Opens still running, one a sign-in change overtook included, and closes of services let go, for the quit.
    private readonly List<Task> _opens = [];
    private readonly List<Task> _closing = [];

    public SyncHost(ISyncHostApp app)
    {
        ArgumentNullException.ThrowIfNull(app);
        _app = app;
    }

    // The status, the scopes, the key state, an open that failed or a move that started or ended.
    public event EventHandler? Changed;

    // The key state, a session, a reset or the key notices changed, or the service opened again over another sign-in.
    public event EventHandler? KeysChanged;

    // The changes waiting for approval changed, or the service that holds them opened or closed.
    public event EventHandler? ApprovalsChanged;

    // Null until the service opens, and after it closed for a sign-in change.
    public SyncStatus? Status => _engine?.Status;

    public bool IsOpen => _engine is not null;

    // The open service's approvals whatever the provider, since the team scopes run while personal sync is off.
    public ISyncApprovals? Approvals => _engine;

    public IReadOnlyList<SyncScopeStatus> Scopes => _engine?.Scopes ?? [];

    // Null until read from the open service.
    public KeyState? Keys { get; private set; }

    // Why the last open failed, until one succeeds.
    public CoreError? OpenFailure { get; private set; }

    // Another account or server waits for Move my data or Start empty, with the account the answer names; read on each
    // status change, since the team scopes wait for it whatever the personal provider is.
    public NewIdentityPlan? AccountChoice { get; private set; }

    public bool IsMoving => _moving;

    // Once the account has read what this PC holds, since TablePro Sync stays bound to the sign-in it opens under. A PC
    // that wants the service opens it now, and its scheduler polls from then on.
    public void Start()
    {
        if (_started || _disposed)
        {
            return;
        }

        _started = true;
        if (Wanted)
        {
            _ = GetEngineAsync();
        }
    }

    // A signed-in PC runs the service whatever its provider, as the macOS app does: off TablePro Sync it runs the team
    // scopes alone, so team changes and approvals arrive with no page open. Signed out, only TablePro Sync opens it.
    private bool Wanted => _app.SignIn is not null || _app.Sync.Provider == SyncProvider.TableProSync;

    // Null when it could not open, which OpenFailure says.
    public Task<ISyncEngine?> GetEngineAsync()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        if (_engine is not null)
        {
            return Task.FromResult<ISyncEngine?>(_engine);
        }

        if (_opening is { } opening)
        {
            return opening;
        }

        // An open that finished at once has already set the engine, or a later open, in place.
        var started = OpenAsync(_generation);
        if (!started.IsCompleted)
        {
            _opening = started;
            _opens.RemoveAll(open => open.IsCompleted);
            _opens.Add(started);
        }

        return started;
    }

    // A sign-in, a sign-out or another account: the service closes, and one that was open or wanted opens again.
    public void SignInChanged()
    {
        if (!_started || _disposed)
        {
            return;
        }

        var reopen = _engine is not null || _opening is not null || Wanted;
        Close();
        if (reopen)
        {
            _ = GetEngineAsync();
        }

        Changed?.Invoke(this, EventArgs.Empty);
        KeysChanged?.Invoke(this, EventArgs.Empty);
    }

    // The first upload from Off, confirmed in the upload dialog under confirmedSignIn: nothing goes up once another
    // sign-in holds the account, or before this PC holds the account's keys. The stored provider changes once the core
    // returns, and the service opens again with it.
    public async Task<UploadOutcome> UploadAsync(string? confirmedSignIn)
    {
        if (_moving)
        {
            return new UploadOutcome.Refused(SyncRefusal.Busy);
        }

        if (_app.SignIn != confirmedSignIn)
        {
            return new UploadOutcome.Refused(SyncRefusal.SignInChanged);
        }

        if (!_app.SyncChoices.Providers.Contains(SyncProvider.TableProSync))
        {
            return new UploadOutcome.Refused(SyncRefusal.ManagedPolicy);
        }

        StartMove();
        try
        {
            if (await GetEngineAsync().ConfigureAwait(true) is not { } engine)
            {
                return OpenFailure is { } failure
                    ? new UploadOutcome.Failed(failure)
                    : new UploadOutcome.Refused(SyncRefusal.SignInChanged);
            }

            if (RefusesPersonalSync(engine.Scopes))
            {
                return new UploadOutcome.Refused(SyncRefusal.ServerRefusesPersonalSync);
            }

            await ReadAccountChoiceAsync(engine, _generation).ConfigureAwait(true);
            if (AccountChoice is not null)
            {
                return new UploadOutcome.Refused(SyncRefusal.AccountChoicePending);
            }

            var keys = await engine.GetKeyStateAsync().ConfigureAwait(true);
            if (_app.SignIn != confirmedSignIn || !ReferenceEquals(engine, _engine))
            {
                return new UploadOutcome.Refused(SyncRefusal.SignInChanged);
            }

            Keys = keys;
            if (keys is not KeyState.Approved)
            {
                return new UploadOutcome.NeedsKeys(keys);
            }

            if (!_app.SyncChoices.Providers.Contains(SyncProvider.TableProSync))
            {
                return new UploadOutcome.Refused(SyncRefusal.ManagedPolicy);
            }

            await engine.ChooseProviderAsync(SyncProvider.TableProSync).ConfigureAwait(true);
            _app.UpdateSync(sync => sync with { Provider = SyncProvider.TableProSync });
            await FirstPassAsync(await ReopenAsync().ConfigureAwait(true)).ConfigureAwait(true);
            return UploadOutcome.Uploaded.Instance;
        }
        catch (TableProException exception)
        {
            return new UploadOutcome.Failed(exception.Error);
        }
        catch (ObjectDisposedException)
        {
            return new UploadOutcome.Refused(SyncRefusal.SignInChanged);
        }
        finally
        {
            EndMove();
        }
    }

    // The core already stopped a provider the policy took away; a forced one still waits for the upload review.
    public Task FollowPolicyAsync() =>
        _app.Sync.Provider == SyncProvider.TableProSync
            && !_app.SyncChoices.Providers.Contains(SyncProvider.TableProSync)
            ? TurnOffAsync()
            : Task.CompletedTask;

    // Off is the person's word, kept at once: the core stops personal sync and the team scopes go on.
    public async Task TurnOffAsync()
    {
        if (_moving || _app.Sync.Provider == SyncProvider.Off)
        {
            return;
        }

        _app.UpdateSync(sync => sync with { Provider = SyncProvider.Off });
        // An open still in flight read TablePro Sync, so it is dropped as it lands and the service opens again Off.
        var reopen = _engine is not null || _opening is not null;
        StartMove();
        try
        {
            if (_engine is { } engine)
            {
                try
                {
                    await engine.ChooseProviderAsync(SyncProvider.Off).ConfigureAwait(true);
                }
                catch (TableProException exception)
                {
                    _app.Note("turn off", exception.Error);
                }
                catch (ObjectDisposedException)
                {
                    // A sign-in change closed it; the next open is Off already.
                }
            }

            if (reopen)
            {
                await ReopenAsync().ConfigureAwait(true);
            }
        }
        finally
        {
            EndMove();
        }
    }

    // Null when the pass ran; else what kept it, for the page to say under the status.
    public async Task<CoreError?> SyncNowAsync()
    {
        if (await GetEngineAsync().ConfigureAwait(true) is not { } engine)
        {
            return OpenFailure ?? Overtaken;
        }

        try
        {
            await engine.SyncNowAsync(SyncPassReason.Person).ConfigureAwait(true);
            return null;
        }
        catch (TableProException exception)
        {
            _app.Note("sync now", exception.Error);
            return exception.Error;
        }
        catch (ObjectDisposedException)
        {
            return Overtaken;
        }
        finally
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // The app came to the front or the network came back; the core's scheduler runs the pass after any retry delay.
    public void Wake(SyncPassReason why)
    {
        try
        {
            _engine?.Wake(why);
        }
        catch (ObjectDisposedException)
        {
            // Closed meanwhile; the service that replaced it runs its own first pass.
        }
    }

    // The answer names the plan's account, so one given for an account signed out meanwhile is refused with
    // sync.changed, and the choice is read again. Throws TableProException.
    public async Task ChooseForNewIdentityAsync(NewIdentityChoice choice, NewIdentityPlan plan)
    {
        ArgumentNullException.ThrowIfNull(plan);
        try
        {
            var engine = await OnEngineAsync(async engine =>
            {
                await engine.ChooseForNewIdentityAsync(choice, plan.Account).ConfigureAwait(true);
                return engine;
            }).ConfigureAwait(true);
            KeepServiceAccount(engine);
            await ReadAccountChoiceAsync(engine, _generation).ConfigureAwait(true);
            Changed?.Invoke(this, EventArgs.Empty);
            await FirstPassAsync(engine).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            if (_engine is { } current)
            {
                await ReadAccountChoiceAsync(current, _generation).ConfigureAwait(true);
                Changed?.Invoke(this, EventArgs.Empty);
            }

            throw;
        }
    }

    // What the first upload sends. Throws TableProException.
    public Task<SyncUploadPlan> PlanUploadAsync() => OnEngineAsync(engine => engine.PlanUploadAsync());

    // The open service's key calls, opening it first; they stay bound to the sign-in it opened under. Throws
    // TableProException when it could not open.
    public async Task<IKeyFlows> GetKeyFlowsAsync()
    {
        var engine = await GetEngineAsync().ConfigureAwait(true)
            ?? throw new TableProException(OpenFailure ?? Overtaken);
        return engine.Keys;
    }

    // The open service's Team Library and team key calls, opening it first. Throws TableProException when it could not
    // open.
    public async Task<ITeamCalls> GetTeamCallsAsync()
    {
        var engine = await GetEngineAsync().ConfigureAwait(true)
            ?? throw new TableProException(OpenFailure ?? Overtaken);
        return engine.Team;
    }

    // Keeps the open service alive past a sign-in change until disposed, as Sign Out's last step deletes the account's
    // Team Library data through the service of the sign-in that ended. Null when it could not open.
    public async Task<SyncLease?> LeaseAsync()
    {
        if (await GetEngineAsync().ConfigureAwait(true) is not { } engine)
        {
            return null;
        }

        _leases[engine] = _leases.GetValueOrDefault(engine) + 1;
        return new SyncLease(this, engine);
    }

    internal void Release(ISyncEngine engine)
    {
        if (!_leases.TryGetValue(engine, out var count))
        {
            return;
        }

        if (count > 1)
        {
            _leases[engine] = count - 1;
            return;
        }

        _leases.Remove(engine);
        if (_retired.Remove(engine))
        {
            LetGo(engine);
        }
    }

    // After the settings changed; the switches apply before the first upload too. In order, each with the settings as
    // they are when it runs, so the last change is the one the core keeps.
    public Task ApplyCategoriesAsync()
    {
        _categories = ApplyCategoriesAfterAsync(_categories);
        return _categories;
    }

    private async Task ApplyCategoriesAfterAsync(Task before)
    {
        await before.ConfigureAwait(true);
        if (_engine is not { } engine)
        {
            return;
        }

        try
        {
            await engine.SetCategoriesAsync(_app.Sync.Categories()).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _app.Note("categories", exception.Error);
        }
        catch (ObjectDisposedException)
        {
            // The service that replaced it opened with the settings as they are now.
        }
    }

    public void ApplyHistoryWindow() => _engine?.SetHistoryWindow(_app.HistoryWindow);

    // After a local write landed. With no service open nothing is told: the open's first pass reads every category.
    public async Task RecordSettingsChangesAsync(IReadOnlyList<string> categories)
    {
        ArgumentNullException.ThrowIfNull(categories);
        if (categories.Count == 0 || _engine is not { } engine)
        {
            return;
        }

        try
        {
            await engine.RecordHostChangesAsync(SettingsCatalog.Kind, categories).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _app.Note("settings changes", exception.Error);
        }
        catch (ObjectDisposedException)
        {
            // A sign-in change closed it; the next open reads every category.
        }
    }

    // A server whose personal_sync switch is off takes no personal data while this PC is signed in to it; the stored
    // provider stays, so the PC picks up again once the switch is back on (core ADR 0051, Policies; 0055).
    public static bool RefusesPersonalSync(IReadOnlyList<SyncScopeStatus> scopes)
    {
        ArgumentNullException.ThrowIfNull(scopes);
        return scopes.FirstOrDefault(scope => scope.Scope == "personal")?.PersonalSync == false;
    }

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _generation++;
        _opening = null;
        _watch?.Cancel();
        _watch?.Dispose();
        _watch = null;
        if (_engine is { } engine)
        {
            LetGo(engine);
        }

        _engine = null;
        foreach (var retired in _retired)
        {
            LetGo(retired);
        }

        _retired.Clear();
        _leases.Clear();
    }

    // The quit: a commit the exit cut would leave the state file behind its anchor, a restore at next launch (E2E F2).
    public async Task CloseAsync()
    {
        Dispose();
        // An open still running lands after the dispose, which lets its service go.
        await Task.WhenAll(_opens).ConfigureAwait(true);
        await Task.WhenAll(_closing).ConfigureAwait(true);
    }

    // An open that a sign-in change overtook has no failure of its own.
    private static CoreError Overtaken { get; } =
        new("sync.changed", ["sync.changed"], "the sign-in changed while sync opened", null, null);

    // A call on a service a sign-in change closed meanwhile reads as the change it was.
    private async Task<T> OnEngineAsync<T>(Func<ISyncEngine, Task<T>> call)
    {
        var engine = await GetEngineAsync().ConfigureAwait(true)
            ?? throw new TableProException(OpenFailure ?? Overtaken);
        try
        {
            return await call(engine).ConfigureAwait(true);
        }
        catch (ObjectDisposedException)
        {
            throw new TableProException(Overtaken);
        }
    }

    private async Task<ISyncEngine?> OpenAsync(int generation)
    {
        await _app.BeforeOpenAsync().ConfigureAwait(true);
        // A sign-in change while it waited has an open of its own; this one never reaches the core.
        if (generation != _generation || _disposed)
        {
            return null;
        }

        var sync = _app.Sync;
        var configuration = new SyncConfiguration(sync.Provider, sync.Categories())
        {
            ServiceAccount = sync.ServiceAccount,
        };
        ISyncEngine engine;
        try
        {
            engine = await _app.OpenAsync(configuration).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _app.Note("open", exception.Error);
            if (generation == _generation && !_disposed)
            {
                _opening = null;
                OpenFailure = exception.Error;
                Changed?.Invoke(this, EventArgs.Empty);
            }

            return null;
        }

        if (generation != _generation || _disposed)
        {
            Retire(engine);
            return null;
        }

        _opening = null;
        _engine = engine;
        OpenFailure = null;
        engine.SetHistoryWindow(_app.HistoryWindow);
        // A switch changed while the open ran, which it did not read.
        if (Switches(sync) != Switches(_app.Sync))
        {
            _ = ApplyCategoriesAsync();
        }

        KeepServiceAccount(engine);
        _watch = new CancellationTokenSource();
        _ = WatchAsync(engine, generation, _watch.Token);
        Changed?.Invoke(this, EventArgs.Empty);
        ApprovalsChanged?.Invoke(this, EventArgs.Empty);
        _ = SettleAsync(engine, generation, sync.Provider);
        return engine;
    }

    private static SyncSettings Switches(SyncSettings sync) =>
        sync with { Provider = SyncProvider.Off, ServiceAccount = null };

    // Apart from the open, since an upload found finished opens the service again.
    private async Task SettleAsync(ISyncEngine engine, int generation, SyncProvider provider)
    {
        await ReadKeysAsync(engine, generation).ConfigureAwait(true);
        await ReadAccountChoiceAsync(engine, generation).ConfigureAwait(true);
        if (provider == SyncProvider.Off)
        {
            await AdoptFinishedUploadAsync(engine, generation).ConfigureAwait(true);
        }

        if (generation == _generation)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    private async Task<ISyncEngine?> ReopenAsync()
    {
        Close();
        Changed?.Invoke(this, EventArgs.Empty);
        return await GetEngineAsync().ConfigureAwait(true);
    }

    private void Retire(ISyncEngine engine)
    {
        if (_leases.ContainsKey(engine))
        {
            _retired.Add(engine);
        }
        else
        {
            LetGo(engine);
        }
    }

    private void LetGo(ISyncEngine engine)
    {
        _closing.RemoveAll(closing => closing.IsCompleted);
        _closing.Add(CloseAndDisposeAsync(engine));
    }

    private static async Task CloseAndDisposeAsync(ISyncEngine engine)
    {
        try
        {
            await engine.CloseAsync().ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // A close the core refused still lets the service go.
        }
        finally
        {
            engine.Dispose();
        }
    }

    private void Close()
    {
        _generation++;
        _opening = null;
        _uploadResuming = false;
        _watch?.Cancel();
        _watch?.Dispose();
        _watch = null;
        var closed = _engine;
        if (closed is not null)
        {
            Retire(closed);
        }

        _engine = null;
        Keys = null;
        AccountChoice = null;
        OpenFailure = null;
        if (closed is not null)
        {
            ApprovalsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private async Task WatchAsync(ISyncEngine engine, int generation, CancellationToken cancellationToken)
    {
        try
        {
            await foreach (var changes in engine.ReadChangesAsync(cancellationToken).ConfigureAwait(true))
            {
                if (generation != _generation)
                {
                    return;
                }

                if (changes.HasFlag(SyncChanges.Status))
                {
                    KeepServiceAccount(engine);
                    await ReadAccountChoiceAsync(engine, generation).ConfigureAwait(true);
                }

                if (changes.HasFlag(SyncChanges.Approvals) && generation == _generation)
                {
                    ApprovalsChanged?.Invoke(this, EventArgs.Empty);
                }

                if (changes.HasFlag(SyncChanges.Keys))
                {
                    await ReadKeysAsync(engine, generation).ConfigureAwait(true);
                    if (generation == _generation)
                    {
                        KeysChanged?.Invoke(this, EventArgs.Empty);
                    }
                }

                if (_uploadResuming && changes.HasFlag(SyncChanges.Status))
                {
                    await AdoptFinishedUploadAsync(engine, generation).ConfigureAwait(true);
                }

                if (generation == _generation)
                {
                    Changed?.Invoke(this, EventArgs.Empty);
                }
            }
        }
        catch (OperationCanceledException)
        {
            // Closed for a sign-in or provider change, or the app is closing.
        }
        catch (ObjectDisposedException)
        {
            // Closed while a read was in flight.
        }
    }

    private async Task ReadKeysAsync(ISyncEngine engine, int generation)
    {
        try
        {
            var keys = await engine.GetKeyStateAsync().ConfigureAwait(true);
            if (generation == _generation)
            {
                Keys = keys;
            }
        }
        catch (TableProException exception)
        {
            _app.Note("key state", exception.Error);
        }
        catch (ObjectDisposedException)
        {
            // Closed meanwhile; the next open reads its own.
        }
    }

    // The core answers sync.not_allowed while no choice waits, which is the common case.
    private async Task ReadAccountChoiceAsync(ISyncEngine engine, int generation)
    {
        NewIdentityPlan? plan;
        try
        {
            plan = await engine.PlanNewIdentityAsync().ConfigureAwait(true);
        }
        catch (TableProException)
        {
            plan = null;
        }
        catch (ObjectDisposedException)
        {
            return;
        }

        if (generation == _generation)
        {
            AccountChoice = plan;
        }
    }

    // An upload a restart cut short: the core goes on with it as the service opens, and once everything arrived the
    // app keeps TablePro Sync, as it would have when the upload returned (core ADR 0054, Moving between providers).
    private async Task AdoptFinishedUploadAsync(ISyncEngine engine, int generation)
    {
        bool? done;
        try
        {
            done = await engine.GetOpenUploadAsync().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _app.Note("open upload", exception.Error);
            return;
        }
        catch (ObjectDisposedException)
        {
            return;
        }

        if (generation != _generation || _moving || _app.Sync.Provider != SyncProvider.Off)
        {
            return;
        }

        // A policy that took TablePro Sync away since keeps this PC off it; the core sends nothing personal then.
        if (!_app.SyncChoices.Providers.Contains(SyncProvider.TableProSync))
        {
            _uploadResuming = false;
            return;
        }

        _uploadResuming = done == false;
        if (done == true)
        {
            _app.UpdateSync(sync => sync with { Provider = SyncProvider.TableProSync });
            _ = ReopenAsync();
        }
    }

    private async Task FirstPassAsync(ISyncEngine? engine)
    {
        if (engine is null)
        {
            return;
        }

        try
        {
            await engine.SyncNowAsync(SyncPassReason.Person).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _app.Note("first pass", exception.Error);
        }
        catch (ObjectDisposedException)
        {
            // Closed meanwhile; the service that replaced it runs its own passes.
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    // The sign-in the state file follows changes once the person chose for another account.
    private void KeepServiceAccount(ISyncEngine engine)
    {
        if (!ReferenceEquals(engine, _engine))
        {
            return;
        }

        var account = engine.ServiceAccount;
        if (account != _app.Sync.ServiceAccount)
        {
            _app.UpdateSync(sync => sync with { ServiceAccount = account });
        }
    }

    private void StartMove()
    {
        _moving = true;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // A policy that changed during the move found it busy, so it is followed once the move ends.
    private void EndMove()
    {
        _moving = false;
        Changed?.Invoke(this, EventArgs.Empty);
        _ = FollowPolicyAsync();
    }
}

// A service kept open for one task, even after a sign-in change closed it for everything else.
public sealed class SyncLease : IDisposable
{
    private readonly SyncHost _host;
    private ISyncEngine? _engine;

    internal SyncLease(SyncHost host, ISyncEngine engine)
    {
        _host = host;
        _engine = engine;
    }

    public ITeamCalls Team => (_engine ?? throw new ObjectDisposedException(nameof(SyncLease))).Team;

    public IKeyFlows Keys => (_engine ?? throw new ObjectDisposedException(nameof(SyncLease))).Keys;

    // Why the service's engine did not start, or the last pass's error: a service opens with an engine that failed.
    public string? Problem => (_engine ?? throw new ObjectDisposedException(nameof(SyncLease))).Status.Problem;

    public void Dispose()
    {
        if (_engine is { } engine)
        {
            _engine = null;
            _host.Release(engine);
        }
    }
}
