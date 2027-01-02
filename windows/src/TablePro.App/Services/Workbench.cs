using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

internal sealed partial class Workbench : IDisposable
{
    private readonly SettingsStore _settings;
    private readonly CancellationTokenSource _lifetime = new();
    private bool _settingsUnsaved;
    private Task<QueryHistory?>? _history;
    private Task<SavedQueries?>? _savedQueries;
    private Task<TableProAccount?>? _account;
    // Set once the account has read its file and the keyring: until then its status is the core's first SignedOut.
    private TableProAccount? _readAccount;
    // The account once opened, whose server the page names and the portal follows.
    private TableProAccount? _opened;
    private Uri _portal = AccountSetup.ProductionPortal;
    private bool _developmentStack;
    private CancellationTokenSource? _signingIn;
    private readonly ScopeWatch _scope = new();

    public Workbench(TableProCore core, string folder)
    {
        Core = core;
        Folder = folder;
        _settings = new SettingsStore(Path.Combine(folder, "settings.json"));
        Sessions = new SessionStore(Path.Combine(folder, "session.json"));
        TableFilters = new TableFilterMemory(Path.Combine(folder, "table-filters.json"));
        FilterPresets = new FilterPresetMemory(FilterPresetFile.Open(Path.Combine(folder, "filter-presets.json")));
        ColumnLayouts = new ColumnLayoutMemory(Path.Combine(folder, "table-columns.json"));
        HighlightRules = new HighlightRuleMemory(HighlightRuleFile.Open(Path.Combine(folder, "highlight-rules.json")));
        ReferenceLabels = new ReferenceLabelMemory(Path.Combine(folder, "reference-labels.json"));
        TableMemories = new TableMemories(
            [TableFilters, FilterPresets, ColumnLayouts, HighlightRules, ReferenceLabels],
            Path.Combine(folder, "team-tables.json"));
        var loaded = _settings.Load();
        Settings = loaded.WithDefaultModel(Core.Assistant.DefaultModel);
        if (Settings != loaded)
        {
            SaveSettings();
        }

        DisplaySettings.Update(Settings);
    }

    public event EventHandler? SettingsChanged;

    // Only after a pull wrote them, so a page reads them again without disturbing the control being edited.
    public event EventHandler<SettingsSyncedEventArgs>? SettingsSynced;

    // Raised after this app changed the saved connections, so every list rebuilds from a new snapshot.
    public event EventHandler? LibraryChanged;

    // Raised after the project list changed, so every switcher lists it again. Never the signal for scope.
    public event EventHandler? ProjectChanged;

    // The one signal for scope: the active project or the connections in it changed, by a switch, a move, a delete
    // or an import. Every list narrowed to the project reads again on it.
    public event EventHandler? ScopeChanged;

    // Raised when the scope could not be read, after the setting is back on the project the lists show.
    public event EventHandler<ScopeReadFailedEventArgs>? ScopeReadFailed;

    // Raised after Settings cleared the query history, so an open history pane reads it again.
    public event EventHandler? HistoryCleared;

    // Raised after an import added saved queries, so an open saved queries pane reads them again.
    public event EventHandler? SavedQueriesChanged;

    // Raised on the UI thread after the account's status or a sign-in's progress changed.
    public event EventHandler? AccountChanged;

    public TableProCore Core { get; }

    public string Folder { get; }

    public ConnectionLibrary Library => Core.Library;

    public IReadOnlyList<DatabaseEngine> Engines => Core.Engines;

    public SessionStore Sessions { get; }

    // The last filter of each table, read when the table opens again.
    public TableFilterMemory TableFilters { get; }

    // Each table's filter presets and default filter.
    public FilterPresetMemory FilterPresets { get; }

    // Each table's column order, hidden columns and frozen count, read when the table opens again.
    public ColumnLayoutMemory ColumnLayouts { get; }

    // Each table's highlight rules, read when the table opens again.
    public HighlightRuleMemory HighlightRules { get; }

    // The columns shown beside each key when a foreign key's value is picked from this table.
    public ReferenceLabelMemory ReferenceLabels { get; }

    // The five above as one, for a connection that goes or is saved under another key.
    public TableMemories TableMemories { get; }

    public AppSettings Settings { get; private set; }

    // The project the Connections page shows, kept in settings.json; null is all connections.
    public Guid? ActiveProject => Settings.ActiveProjectId;

    // The project and the connections in scope as the last read found them.
    public ScopedSet Scope => _scope.Current;

    // As the last scope read listed them.
    public IReadOnlyList<ConnectionProject> Projects { get; private set; } = [];

    // Null for all connections, and until the first snapshot is read.
    public ConnectionProject? ActiveProjectRecord =>
        ActiveProject is { } id ? Projects.FirstOrDefault(project => project.Id == id) : null;

    // The one update check, which every window's Help menu, the primary's bar and Settings show.
    public Updater Updates { get; } = new();

    // Shared by every workspace and kept in the session file.
    public double ObjectPaneWidth { get; set; } = ObjectPane.DefaultWidth;

    // File, Open recent in every window; kept in the session file.
    public RecentFiles RecentFiles { get; private set; } = new();

    public event EventHandler? RecentFilesChanged;

    public void LoadRecentFiles(IEnumerable<string> paths)
    {
        RecentFiles = new RecentFiles(paths);
        RecentFilesChanged?.Invoke(this, EventArgs.Empty);
    }

    public void UseFile(string path)
    {
        RecentFiles.Add(path);
        RecentFilesChanged?.Invoke(this, EventArgs.Empty);
    }

    public void ForgetFile(string path)
    {
        if (RecentFiles.Remove(path))
        {
            RecentFilesChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    public void ClearRecentFiles()
    {
        RecentFiles.Clear();
        RecentFilesChanged?.Invoke(this, EventArgs.Empty);
    }

    public AccountStatus AccountStatus { get; private set; } = AccountStatus.SignedOut;

    // The error that kept the account from starting, as a machine with no ID does.
    public CoreError? AccountFailure { get; private set; }

    public bool IsSigningIn => _signingIn is not null;

    public AccountPanel AccountPanel =>
        AccountFailure is null ? AccountPanel.For(AccountStatus, IsSigningIn) : AccountPanel.Unavailable;

    // The account service of the server signed in to: account.tablepro.app, a company server's, or a development
    // build's local one. A company server's is known once its discovery ran; its API origin stands in until then.
    public Uri Portal => _opened?.Server is { } server ? server.AccountOrigin ?? server.ApiOrigin : _portal;

    // A company server's license once this app verified it; null on tablepro.app.
    public ServerLicense? ServerLicense => _opened?.License;

    public AccountServerPanel AccountServerPanel =>
        _opened is { } account
            ? AccountServerPanel.For(account.Server, AccountPanel.Stage, _developmentStack, account.License)
            : AccountServerPanel.None;

    // The core's answer; null until the account has read what this computer holds, and when it could not start.
    public bool? HasPaid => _readAccount is null ? null : AccountStatus.HasPaid;

    // The one gate every paid feature asks: the core's answer for its code (core ADR 0016), and what to show instead,
    // null when the feature is available, naming the plan the server's catalog has it in (core ADR 0113).
    // AccountChanged says when to ask again.
    public LicenseNotice? Gate(string feature) =>
        LicenseGate.For(feature, _readAccount?.Access(feature), AccountStatus, _readAccount?.PlanFor(feature));

    // Where Buy a license opens now; AccountChanged says when it may open elsewhere.
    public SupportPurchase Purchase(SupportReferrer referrer) =>
        _readAccount?.Purchase(referrer) ?? Support.SignedOutPurchase(referrer);

    public DatabaseEngine? Engine(string id) => Engines.FirstOrDefault(engine => engine.Id == id);

    public string EngineName(string id) => Engine(id)?.DisplayName ?? id;

    public string EngineName(string id, string? recordedType) =>
        EngineCatalog.DisplayName(id, recordedType) ?? EngineName(id);

    public bool IsFileEngine(string id) => Engine(id) is { DefaultPort: null };

    public void UpdateSettings(Func<AppSettings, AppSettings> change)
    {
        ArgumentNullException.ThrowIfNull(change);
        var before = Settings;
        if (Commit(change(Settings)))
        {
            EndKeptSettings(before, Settings);
            // After the write landed, so the next pass reads the categories it changed (core ADR 0060).
            _ = _sync?.RecordSettingsChangesAsync(SettingsCatalog.Changed(before, Settings));
        }
    }

    // On disk before anything sees it, so a write that fails leaves the settings as they were; nothing is told back.
    public void ApplySyncedSettings(AppSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);
        var next = settings.WithDefaultModel(Core.Assistant.DefaultModel).Normalized();
        if (next == Settings)
        {
            // The engine commits its base once this returns, so settings a failed save left in memory go to disk now.
            if (_settingsUnsaved)
            {
                _settings.Save(Settings);
                _settingsUnsaved = false;
            }

            return;
        }

        var before = Settings;
        _settings.Save(next);
        Commit(next, saved: true);
        SettingsSynced?.Invoke(this, new SettingsSyncedEventArgs(SettingsCatalog.Changed(before, Settings)));
    }

    // A kept file that will not write keeps the change in memory, and the next pass writes it.
    private void EndKeptSettings(AppSettings before, AppSettings after)
    {
        try
        {
            _settingsHost?.Edited(before, after);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or System.Text.Json.JsonException)
        {
            CrashLog.Note("sync settings kept", exception.GetType().Name);
        }
    }

    private bool Commit(AppSettings changed, bool saved = false)
    {
        var next = changed.WithDefaultModel(Core.Assistant.DefaultModel).Normalized();
        if (next == Settings)
        {
            return false;
        }

        var pruneAgain = next.HistoryRetentionDays != Settings.HistoryRetentionDays
            || next.HistoryMaxEntries != Settings.HistoryMaxEntries;
        var serverMoved = next.McpServerEnabled != Settings.McpServerEnabled
            || next.McpServerPort != Settings.McpServerPort;
        var before = Settings;
        Settings = next;
        if (saved)
        {
            _settingsUnsaved = false;
        }
        else
        {
            SaveSettings();
        }

        DisplaySettings.Update(next);
        SettingsChanged?.Invoke(this, EventArgs.Empty);
        if (serverMoved)
        {
            ApplyMcpSettings();
        }

        if (pruneAgain && _history is { IsCompletedSuccessfully: true, Result: { } history })
        {
            _ = PruneHistoryAsync(history);
        }

        ApplySyncSettings(before, next);
        return true;
    }

    public void SaveUnsavedSettings()
    {
        if (_settingsUnsaved)
        {
            SaveSettings();
        }
    }

    // A file another program holds, as a virus scan can, keeps the change for this run until a later save lands.
    private void SaveSettings()
    {
        try
        {
            _settings.Save(Settings);
            _settingsUnsaved = false;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            _settingsUnsaved = true;
        }
    }

    public void NotifyLibraryChanged()
    {
        LibraryChanged?.Invoke(this, EventArgs.Empty);
        _ = ReadScopeAsync();
    }

    // App-wide: open connections stay open, and links, restored sessions and MCP calls by id are not narrowed.
    public void SetActiveProject(Guid? projectId)
    {
        if (projectId == ActiveProject)
        {
            return;
        }

        UpdateSettings(settings => settings with { ActiveProjectId = projectId });
        TellMcpTheProject();
        _ = ReadScopeAsync();
    }

    // On the UI thread, after anything that can change what is in scope. The core narrows, so the scope is its
    // snapshot's; a read a later one overtook is dropped.
    public async Task ReadScopeAsync()
    {
        var read = _scope.Start();
        var asked = ActiveProject;
        LibrarySnapshot snapshot;
        try
        {
            snapshot = await Library.GetSnapshotAsync(asked).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            CrashLog.Write(exception);
            ShowFailedScopeRead(_scope.Fail(read, asked), exception.Error);
            return;
        }

        if (!_scope.IsLatest(read))
        {
            return;
        }

        // A project deleted while active: the setting follows, and the snapshot is all connections already.
        if (ActiveProject is not null && snapshot.Scope is null)
        {
            UpdateSettings(settings => settings with { ActiveProjectId = null });
            TellMcpTheProject();
        }

        ShowProjects(snapshot.Projects);
        if (_scope.Show(read, snapshot))
        {
            ScopeChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    // A switch whose lists never loaded is undone, so the switchers and the MCP server name the project shown.
    private void ShowFailedScopeRead(FailedScopeRead failure, CoreError error)
    {
        if (failure == FailedScopeRead.Overtaken)
        {
            return;
        }

        var reverted = failure == FailedScopeRead.Reverted;
        if (reverted)
        {
            UpdateSettings(settings => settings with { ActiveProjectId = _scope.Current.Project });
            TellMcpTheProject();
        }

        ScopeReadFailed?.Invoke(this, new ScopeReadFailedEventArgs(error, reverted));
    }

    private void ShowProjects(IReadOnlyList<ConnectionProject> projects)
    {
        if (Projects.SequenceEqual(projects))
        {
            return;
        }

        Projects = projects;
        ProjectChanged?.Invoke(this, EventArgs.Empty);
    }

    public void NotifySavedQueriesChanged() => SavedQueriesChanged?.Invoke(this, EventArgs.Empty);

    // Once, at launch, on the UI thread: the account restores the last sign-in and keeps the entitlement fresh.
    public void StartAccount(AccountConfiguration configuration, IAccountBrowser browser, Uri portal)
    {
        ArgumentNullException.ThrowIfNull(configuration);
        _portal = portal;
        _developmentStack = configuration.AccountUrl is not null;
        _account ??= OpenAccountAsync(configuration, browser);
    }

    // Null before StartAccount and when the account could not start.
    public Task<TableProAccount?> GetAccountAsync() => _account ?? Task.FromResult<TableProAccount?>(null);

    // One at a time. False when cancelled or another is waiting; a failure throws TableProException.
    public async Task<bool> SignInAsync()
    {
        if (_signingIn is not null || await GetAccountAsync().ConfigureAwait(true) is not { } account
            || _signingIn is not null)
        {
            return false;
        }

        using var signingIn = new CancellationTokenSource();
        _signingIn = signingIn;
        AccountChanged?.Invoke(this, EventArgs.Empty);
        var signedIn = false;
        try
        {
            await account.SignInAsync(signingIn.Token).ConfigureAwait(true);
            signedIn = true;
            return true;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
        finally
        {
            _signingIn = null;
            ShowAccount(account.Status);
            if (signedIn)
            {
                UsageData?.SignedIn();
            }
        }
    }

    public void CancelSignIn() => _signingIn?.Cancel();

    // Signed out only: the core checks the address, runs its discovery and keeps the choice beside the account file.
    // A failure throws TableProException with its account.* code.
    public async Task ChooseServerAsync(Uri? apiOrigin)
    {
        if (await GetAccountAsync().ConfigureAwait(true) is not { } account)
        {
            return;
        }

        try
        {
            await account.ChooseServerAsync(apiOrigin).ConfigureAwait(true);
        }
        finally
        {
            ShowAccount(account.Status);
        }
    }

    // After a call that changes the account, so a list or a dialog reads the status it left.
    public void ShowAccount(AccountStatus status)
    {
        AccountStatus = status;
        FollowAccountInUsageData(status);
        AccountChanged?.Invoke(this, EventArgs.Empty);
    }

    private async Task<TableProAccount?> OpenAccountAsync(AccountConfiguration configuration, IAccountBrowser browser)
    {
        TableProAccount account;
        try
        {
            account = await Core.OpenAccountAsync(configuration, browser).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            AccountFailure = exception.Error;
            AccountChanged?.Invoke(this, EventArgs.Empty);
            // TablePro Sync then says why it cannot run.
            FollowSignIn(AccountStatus.SignedOut);
            return null;
        }

        _opened = account;
        // Values that changed while it opened were read after its configuration was made.
        if (configuration.Policy != Policy)
        {
            account.ApplyPolicy(Policy);
        }

        ShowAccount(account.Status);
        _ = WatchAccountAsync(account);
        return account;
    }

    private async Task WatchAccountAsync(TableProAccount account)
    {
        try
        {
            // The core restores the last sign-in after it opens, and the first change is that restore.
            await foreach (var status in account.ReadStatusChangesAsync(_lifetime.Token).ConfigureAwait(true))
            {
                _readAccount = account;
                ShowAccount(status);
                FollowSignIn(status);
            }
        }
        catch (OperationCanceledException)
        {
            // The app is closing.
        }
    }

    // Opened once and shared by every window. Null when the store cannot open: queries still run, unrecorded.
    public Task<QueryHistory?> GetHistoryAsync() => _history ??= OpenHistoryAsync();

    private async Task<QueryHistory?> OpenHistoryAsync()
    {
        QueryHistory history;
        try
        {
            history = await Core.OpenHistoryAsync().ConfigureAwait(true);
        }
        catch (TableProException)
        {
            return null;
        }

        await PruneHistoryAsync(history).ConfigureAwait(true);
        return history;
    }

    // To the age and count Settings keeps, when the store opens and when either changes; pinned runs stay.
    private async Task PruneHistoryAsync(QueryHistory history)
    {
        try
        {
            await history.PruneAsync(Settings.HistoryRetentionDays, Settings.HistoryMaxEntries).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // The runs stay until the next prune; recording and search do not depend on it.
        }
        catch (ObjectDisposedException)
        {
            // The app closed the store as it quit.
        }
    }

    // Whether the library or a team holds the connection, so it comes back under the same id.
    public async Task<bool> IsSavedAsync(Guid connectionId)
    {
        var snapshot = await Library.GetSnapshotAsync().ConfigureAwait(true);
        return snapshot.Connections.Any(connection => connection.Id == connectionId)
            || TeamLibrary.Connections.Any(row => row.Connection.Id == connectionId);
    }

    // Every connection's runs, pinned ones too, and the saved plans that are not pinned, as Settings' Clear history
    // asks. False when the store could not open.
    public async Task<bool> ClearHistoryAsync()
    {
        if (await GetHistoryAsync().ConfigureAwait(true) is not { } history)
        {
            return false;
        }

        await history.ClearAsync().ConfigureAwait(true);
        HistoryCleared?.Invoke(this, EventArgs.Empty);
        return true;
    }

    // A store apart from the history, so null only when the saved queries' own store cannot open.
    public Task<SavedQueries?> GetSavedQueriesAsync() => _savedQueries ??= OpenSavedQueriesAsync();

    private async Task<SavedQueries?> OpenSavedQueriesAsync()
    {
        try
        {
            using var database = await Core.OpenSavedQueryDatabaseAsync().ConfigureAwait(true);
            return database.OpenSavedQueries();
        }
        catch (TableProException)
        {
            return null;
        }
    }

    // A deleted connection's saved queries, folders, favourites, saved plans and what its tables keep go with it, and its
    // runs when the user asked, as on Linux. A store that did not open is counted in the cleanup, so the page says what stayed.
    public async Task PurgeDeletedAsync(Guid connectionId, bool deleteHistory, DeletedConnectionCleanup cleanup)
    {
        ArgumentNullException.ThrowIfNull(cleanup);
        var savedQueries = await GetSavedQueriesAsync().ConfigureAwait(true);
        var history = await GetHistoryAsync().ConfigureAwait(true);
        await cleanup.PurgeAsync(
            connectionId,
            deleteHistory,
            savedQueries is null ? null : id => savedQueries.DeleteForConnectionAsync(id),
            history is null ? null : id => history.DeleteForConnectionAsync(id),
            history is null ? null : id => history.DeletePlansForConnectionAsync(id),
            TableMemories.ForgetConnection).ConfigureAwait(true);
        if (deleteHistory && history is not null)
        {
            HistoryCleared?.Invoke(this, EventArgs.Empty);
        }
    }

    // On the UI thread, but for the files: at the launch this is the first read of each.
    public async Task ForgetLeftTablesAsync()
    {
        try
        {
            await Task.Run(TableMemories.ForgetSignedOutTeams).ConfigureAwait(true);
            var library = await Library.GetDeletionsAsync().ConfigureAwait(true);
            var forgotten = await Task.Run(() => TableMemories.ForgetDeleted(library)).ConfigureAwait(true);
            if (library.DeletedElsewhere.Count == 0)
            {
                return;
            }

            var history = await GetHistoryAsync().ConfigureAwait(true);
            await DeletedConnectionCleanup.PurgeElsewhereAsync(
                library.DeletedElsewhere,
                history is null ? null : id => history.DeletePlansForConnectionAsync(id),
                forgotten,
                Library.ForgetDeletedElsewhereAsync).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            CrashLog.Note("what deleted connections left", exception.Error.Code);
        }
        catch (ObjectDisposedException)
        {
            // The app is closing.
        }
    }

    // The Chinook sample is copied out of the app once, so edits to it stay.
    public async Task<SavedConnection> InstallSampleAsync()
    {
        var target = Path.Combine(Folder, "Samples", "Chinook.sqlite");
        if (!File.Exists(target))
        {
            Directory.CreateDirectory(Path.GetDirectoryName(target)!);
            var source = Path.Combine(AppContext.BaseDirectory, "Assets", "Samples", "Chinook.sqlite");
            File.Copy(source, target);
        }

        var snapshot = await Library.GetSnapshotAsync().ConfigureAwait(true);
        var existing = snapshot.Connections.FirstOrDefault(connection =>
            connection.EngineId == "sqlite" && string.Equals(connection.Database, target, StringComparison.OrdinalIgnoreCase));
        if (existing is not null)
        {
            return existing;
        }

        var sample = new SavedConnection(
            null, Strings.Get("SampleConnectionName"), "sqlite", string.Empty, 0, target, string.Empty, TlsSettings.Disabled);
        var saved = await Library.SaveAsync(sample, ConnectionSecrets.None).ConfigureAwait(true);
        NotifyLibraryChanged();
        return saved;
    }

    public void Dispose()
    {
        FilterPresets.Dispose();
        HighlightRules.Dispose();
        StopPolicy();
        _lifetime.Cancel();
        _signingIn?.Cancel();
        _readAccount = null;
        if (_savedQueries is { IsCompletedSuccessfully: true, Result: { } savedQueries })
        {
            savedQueries.Dispose();
        }

        if (_history is { IsCompletedSuccessfully: true, Result: { } history })
        {
            history.Dispose();
        }

        // Before the account, whose sign-in the service holds.
        CloseSync();
        if (_account is { IsCompletedSuccessfully: true, Result: { } account })
        {
            account.Dispose();
        }

        _lifetime.Dispose();
        Core.Dispose();
    }
}

internal sealed class ScopeReadFailedEventArgs(CoreError error, bool reverted) : EventArgs
{
    public CoreError Error { get; } = error;

    // The active project went back to the one the lists show.
    public bool Reverted { get; } = reverted;
}
