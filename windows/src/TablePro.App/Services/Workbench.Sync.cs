using System.Net.NetworkInformation;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// TablePro Sync (docs/decisions/0029-tablepro-sync.md): one service for every window, over the account's sign-in.
internal sealed partial class Workbench
{
    private SyncHost? _sync;
    private TeamLibraryModel? _teamLibrary;
    private TeamLibraryOwners? _teamLibraryOwners;
    private TeamVaultsModel? _teamVaults;
    private SyncApprovals? _approvals;
    private (AccountState State, string? Id)? _syncSignIn;
    private SynchronizationContext? _syncContext;

    // Raised on the UI thread after the sync status, the key state or a move changed.
    public event EventHandler? SyncChanged;

    // Raised on the UI thread when the key state, a session, a reset or the key notices changed, or the sign-in did.
    public event EventHandler? SyncKeysChanged;

    public SyncHost Sync => _sync ??= OpenSyncHost();

    // Made on the UI thread with the service's host (docs/decisions/0043-settings-sync.md).
    private SyncSettingsHost? _settingsHost;

    // Raised on the UI thread after the team library's teams, edits or conflicts changed.
    public event EventHandler? TeamLibraryChanged;

    // Raised on the UI thread after a sync pass changed the connection library.
    public event EventHandler? LibraryPulled;

    // Raised on the UI thread after a sync pass, which may have brought runs of another computer.
    public event EventHandler? HistoryPulled;

    // The team library of the sign-in in front (docs/decisions/0031-team-library-and-team-keys.md).
    public TeamLibraryModel TeamLibrary => _teamLibrary ??= OpenTeamLibrary();

    // Each team's vaults as the server lists them (docs/decisions/0066-a-page-for-each-vault.md).
    public TeamVaultsModel TeamVaults => _teamVaults ??= new TeamVaultsModel(
        () => Sync.GetTeamCallsAsync(),
        memberships: ReadMembershipsAsync);

    private async Task<IReadOnlyList<VaultTeam>> ReadMembershipsAsync()
    {
        if (await GetAccountAsync().ConfigureAwait(true) is not { } account)
        {
            return [];
        }

        var profile = await account.GetProfileAsync().ConfigureAwait(true);
        return [.. profile.Teams.Select(membership => new VaultTeam(membership.Team.Id, membership.Team.Name))];
    }

    // The team of a scope that is a later vault and has a page; null for a team's first, whose key is the team's.
    public VaultTeam? VaultOf(string scope) =>
        TeamLibrary.Team(scope)?.VaultOf is { } team && TeamVaults.List(team) is not null
            ? TeamVaults.Teams.FirstOrDefault(each => each.Id == team)
            : null;

    // The one account whose Team Library data this computer keeps; a sign-in by another deletes the rest.
    public TeamLibraryOwners TeamLibraryOwners =>
        _teamLibraryOwners ??= new TeamLibraryOwners(Core.DeleteOtherTeamLibraryDataAsync);

    // The changes waiting for approval (docs/decisions/0046-reviewing-changes-that-wait-for-approval.md), read from the
    // service already open, since the team scopes run whatever the provider.
    public SyncApprovals Approvals => _approvals ??= OpenApprovals();

    // Which every team view asks first. Once the plan ended the teams stay to read, each of them paused.
    public bool TeamLibraryAvailable => TeamLibraryAccess != TeamLibraryAccess.Hidden;

    private TeamLibraryAccess TeamLibraryAccess => TeamLibraryGate.Of(
        AccountStatus,
        _readAccount?.Access(PlanFeatures.TeamLibrary),
        _readAccount?.AnswerStandsUntil,
        DateTimeOffset.UtcNow);

    // Reads the teams again while they show, and only the conflicts while they do not, since personal ones need just a
    // sign-in (core ADR 0104); another sign-in clears them first. A view opens the service to read; a sync event
    // reads only from one already open, since a failed open raises another event.
    public void RefreshTeamLibrary(bool open = true)
    {
        var library = TeamLibrary;
        library.FollowSignIn();
        if (!open && !Sync.IsOpen)
        {
            return;
        }

        if (TeamLibraryAvailable)
        {
            _ = library.RefreshAsync();
            if (open)
            {
                _ = TeamVaults.ReadMembershipsAsync();
            }
        }
        else if (SignInSession is not null)
        {
            _ = library.RefreshConflictsAsync();
        }
    }

    private TeamLibraryModel OpenTeamLibrary()
    {
        var library = new TeamLibraryModel(
            () => Sync.GetTeamCallsAsync(),
            () => SignInSession,
            StepUp,
            () => TeamLibraryAccess != TeamLibraryAccess.Full);
        library.Changed += (_, _) =>
        {
            if (library.Owner is not null)
            {
                TeamLibraryOwners.Read(library.Unsent);
            }

            ForgetGoneTeamRows(library);
            TeamVaults.Follow(TeamLibraryAvailable ? library.Teams : null);
            TeamLibraryChanged?.Invoke(this, EventArgs.Empty);
        };
        SyncChanged += (_, _) => RefreshTeamLibrary(open: false);
        SyncKeysChanged += (_, _) => RefreshTeamLibrary(open: false);
        AccountChanged += (_, _) => RefreshTeamLibrary(open: false);
        return library;
    }

    // An approval writes the stores the Connections page reads, so it reads them again.
    private SyncApprovals OpenApprovals()
    {
        var approvals = new SyncApprovals(
            () => Sync.Approvals,
            NotifyLibraryChanged,
            (what, failure) => CrashLog.Note("sync " + what, failure.Code));
        Sync.ApprovalsChanged += (_, _) => _ = approvals.RefreshAsync();
        return approvals;
    }

    // The sign-in the account holds now, which the service and a confirmed upload are bound to; null while signed out.
    public string? SignInSession => AccountStatus.State == AccountState.SignedIn ? AccountStatus.SessionId : null;

    // The core's answer for TablePro Sync, null while the account is not open; Gate words it.
    public FeatureAccess? SyncAccess => _readAccount?.Access(PlanFeatures.ServiceSync);

    // RFC 9470's step-up for the key calls: the browser opens for the challenge, as a sign-in's does.
    public StepUpRetry StepUp => new(async challenge =>
    {
        var account = await GetAccountAsync().ConfigureAwait(true)
            ?? throw new TableProException(new CoreError("account.signed_out", ["account.signed_out"], "no account", null, null));
        try
        {
            await account.StepUpAsync(challenge).ConfigureAwait(true);
        }
        finally
        {
            ShowAccount(account.Status);
        }
    });

    // On the UI thread, whose context the network's word comes back to.
    private SyncHost OpenSyncHost()
    {
        _settingsHost = new SyncSettingsHost(
            new SettingsAccess(this, Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread()),
            new SettingsKeptFile(Path.Combine(Folder, "sync-settings-kept.json")),
            AppStorage.Version);
        var host = new SyncHost(new SyncApp(this));
        var follower = new SyncPassFollower(
            () => host.Status?.LastPass,
            Library.GetDigestAsync,
            () =>
            {
                LibraryPulled?.Invoke(this, EventArgs.Empty);
                _ = ReadScopeAsync();
                _ = ForgetLeftTablesAsync();
            },
            () => HistoryPulled?.Invoke(this, EventArgs.Empty));
        host.Changed += (_, _) =>
        {
            follower.Follow();
            SyncChanged?.Invoke(this, EventArgs.Empty);
        };
        host.KeysChanged += (_, _) => SyncKeysChanged?.Invoke(this, EventArgs.Empty);
        _syncContext = SynchronizationContext.Current;
        NetworkChange.NetworkAvailabilityChanged += OnNetworkAvailabilityChanged;
        return host;
    }

    // A network that comes back ends a retry delay the network failure set, never one the server named.
    private void OnNetworkAvailabilityChanged(object? sender, NetworkAvailabilityEventArgs e)
    {
        if (e.IsAvailable)
        {
            _syncContext?.Post(_ => _sync?.Wake(SyncPassReason.NetworkBack), null);
        }
    }

    private void CloseSync()
    {
        NetworkChange.NetworkAvailabilityChanged -= OnNetworkAvailabilityChanged;
        _sync?.Dispose();
    }

    // At the quit: TablePro Sync's passes end and their commits land before the process does.
    public Task CloseSyncAsync()
    {
        NetworkChange.NetworkAvailabilityChanged -= OnNetworkAvailabilityChanged;
        return _sync?.CloseAsync() ?? Task.CompletedTask;
    }

    public async Task FinishAccountRefreshAsync()
    {
        if (_account is not { IsCompletedSuccessfully: true, Result: { } account })
        {
            return;
        }

        try
        {
            await account.FinishRefreshAsync().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            CrashLog.Write(exception);
        }
    }

    // The first word from the account starts sync, and each sign-in, sign-out or switch after opens it again.
    private void FollowSignIn(AccountStatus status)
    {
        (AccountState, string?) signIn = (status.State, status.State == AccountState.SignedIn ? status.SessionId : null);
        _ = FollowTeamLibraryOwnerAsync(status);
        if (_syncSignIn is null)
        {
            _syncSignIn = signIn;
            // A provider the values took away while the app was closed is turned off before anything opens on it.
            _ = Sync.FollowPolicyAsync();
            Sync.Start();
            RefreshTeamLibrary(open: false);
            return;
        }

        if (_syncSignIn != signIn)
        {
            _syncSignIn = signIn;
            Sync.SignInChanged();
            RefreshTeamLibrary(open: false);
        }
    }

    // A sign-in by another account than the one whose Team Library data is here deletes that data first, as an
    // involuntary sign-out left it (the macOS app's TeamLibrary.adopt).
    private async Task FollowTeamLibraryOwnerAsync(AccountStatus status)
    {
        if (TeamLibraryOwnerOf(status) is { } owner)
        {
            TableMemories.FollowTeamOwner(owner);
        }

        if (await TeamLibraryOwners.FollowAsync(TeamLibraryOwnerOf(status)).ConfigureAwait(true) is { } failure)
        {
            CrashLog.Note("team library delete others", failure.Code);
        }
    }

    // The signed-in account's owner as TeamLibraryOwners compares it, built from the account state as the macOS app's is.
    public TeamLibraryOwner? SignedInTeamLibraryOwner => TeamLibraryOwnerOf(AccountStatus);

    // The server's API origin and the account; the core reads both forms of the id, but owners built here are compared
    // only with each other, never with the engine's upper-case UUID.
    private TeamLibraryOwner? TeamLibraryOwnerOf(AccountStatus status) =>
        status is { State: AccountState.SignedIn, AccountId: { } account } && _readAccount is { } read
            ? new TeamLibraryOwner(read.Server.ApiOrigin.GetLeftPart(UriPartial.Authority), account)
            : null;

    // A switch or the history's count changed: the open service takes the new values.
    private void ApplySyncSettings(AppSettings before, AppSettings after)
    {
        if (_sync is null)
        {
            return;
        }

        if (Switches(before.Sync) != Switches(after.Sync))
        {
            _ = _sync.ApplyCategoriesAsync();
        }

        if (before.HistoryMaxEntries != after.HistoryMaxEntries)
        {
            _sync.ApplyHistoryWindow();
        }
    }

    private static SyncSettings Switches(SyncSettings sync) =>
        sync with { Provider = SyncProvider.Off, ServiceAccount = null };

    private sealed class SyncApp(Workbench workbench) : ISyncHostApp
    {
        public SyncSettings Sync => workbench.Settings.Sync;

        // The setting's own count, so the history this PC keeps and the history it syncs agree.
        public int? HistoryWindow => workbench.Settings.HistoryMaxEntries is > 0 and var entries ? entries : null;

        public string? SignIn => workbench.SignInSession;

        public PersonalSyncChoices SyncChoices => workbench.SyncChoices;

        public void UpdateSync(Func<SyncSettings, SyncSettings> change) =>
            workbench.UpdateSettings(settings => settings with { Sync = change(settings.Sync) });

        // The Team Library cleanup a sign-in started never deletes from under the service an open starts.
        public Task BeforeOpenAsync() => workbench.TeamLibraryOwners.SettledAsync();

        public async Task<ISyncEngine> OpenAsync(SyncConfiguration configuration)
        {
            var account = await workbench.GetAccountAsync().ConfigureAwait(true);
            var sync = await workbench.Core.OpenSyncAsync(configuration, account, workbench._settingsHost)
                .ConfigureAwait(true);
            return new SyncEngineAdapter(sync, workbench.Core.Library);
        }

        public void Note(string what, CoreError failure) => CrashLog.Note("sync " + what, failure.Code);
    }

    // The settings live on the UI thread; the core asks from one of its own.
    private sealed class SettingsAccess(Workbench workbench, Microsoft.UI.Dispatching.DispatcherQueue queue)
        : ISettingsAccess
    {
        public AppSettings Settings => workbench.Settings;

        public Task<T> OnAppThreadAsync<T>(Func<T> work)
        {
            var done = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
            var queued = queue.TryEnqueue(() =>
            {
                try
                {
                    done.SetResult(work());
                }
                catch (Exception exception)
                {
                    done.SetException(exception);
                }
            });
            if (!queued)
            {
                done.SetException(new InvalidOperationException("the app is closing"));
            }

            return done.Task;
        }

        public void ApplySynced(AppSettings settings) => workbench.ApplySyncedSettings(settings);
    }
}
