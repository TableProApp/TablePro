using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The controls the workspace is made of, and what the object pane asks of it.
public sealed partial class WorkspaceView : IObjectCommands
{
    private readonly WorkspaceDatabase _database = new();
    private readonly WorkspaceActivity _activity = new();

    private void AttachControls()
    {
        Sidebar.Attach(this, _database, _pending);
        Notices.Attach(_workbench, _connection, () => CredentialPrompter);
        Notices.TabRequested += (_, target) => _tabManager.SelectedIndex = target;
        Notices.CameBack += (_, _) =>
        {
            foreach (var tab in _tabManager.TabItems.Select(_tabManager.ContentOf).OfType<QueryTabView>())
            {
                tab.ReadAsSession();
            }
        };
        Activity.Attach(_activity);
        _activity.Changed += (_, _) => CommandsChanged?.Invoke(this, EventArgs.Empty);
        CommandsChanged += (_, _) => Sidebar.ShowEmpty();
        Status.CancelRequested += (_, _) => _connection.CancelConnect();
        Status.RetryRequested += async (_, _) => await _connection.ConnectAsync(byPerson: true).ConfigureAwait(true);
        Status.EditRequested += (_, _) => EditRequested?.Invoke(this, EventArgs.Empty);
        PendingChanges.SaveRequested += async (_, _) => await SavePendingAsync().ConfigureAwait(true);
        PendingChanges.PreviewRequested += async (_, _) => await PreviewPendingAsync().ConfigureAwait(true);
        PendingChanges.DiscardRequested += async (_, _) => await DiscardPendingAsync().ConfigureAwait(true);
        AttachSidePane();
        WatchPanes();
    }

    public void Rename(string name) => Status.Rename(name);

    public void ShowConnecting()
    {
        ObjectsSplit.Visibility = Microsoft.UI.Xaml.Visibility.Collapsed;
        Status.ShowConnecting(_connection.Title);
    }

    public void ShowFailed(string message, string details)
    {
        ObjectsSplit.Visibility = Microsoft.UI.Xaml.Visibility.Collapsed;
        Status.ShowFailed(_connection.Title, message, details, canEdit: _connection.ConnectionId is not null);
    }

    internal void CancelRecovery() => Notices.CancelRecovery();

    internal bool ShowsChangesOnConnect => Notices.ShowsChangesOnConnect;

    internal void ShowChangesOnConnect(bool asksBeforeWrites) => Notices.ShowChangesOnConnect(asksBeforeWrites);

    internal void HideChangesOnConnect() => Notices.HideChangesOnConnect();

    private void ShowElsewhere() => Notices.ShowElsewhere(
    [
        .. _tabManager.TabItems.Select(item => _tabManager.ContentOf(item) is { } content
                ? new HeldTab(content.Title, content.Transaction, ReferenceEquals(item, _tabManager.SelectedItem))
                : null)
            .OfType<HeldTab>(),
    ]);

    CatalogAbilities IObjectCommands.Abilities => Abilities;

    SqlTransfer IObjectCommands.Transfer => Transfer;

    bool IObjectCommands.CanBackUpDatabase => CanBackUpDatabase;

    bool IObjectCommands.CanRestoreDatabase => CanRestoreDatabase;

    bool IObjectCommands.IsBusy => _activity.IsBusy || _savingPending;

    bool IObjectCommands.IsSavingPending => _savingPending;

    // Rows open a table tab, code a definition tab; an unknown kind has nothing to open.
    bool IObjectCommands.Open(ObjectEntry entry)
    {
        if (ObjectFolders.HasRows(entry.Kind))
        {
            OpenAndFollow(() => OpenTable(entry));
        }
        else if (ObjectFolders.HasDefinition(entry.Kind))
        {
            OpenAndFollow(() => OpenDefinition(entry));
        }
        else if (entry.Kind == ObjectKind.Key)
        {
            OpenAndFollow(() => OpenKey(entry));
        }
        else
        {
            return false;
        }

        return true;
    }

    // A tab already in front is not selected again, while the tree can show a row picked since.
    private void OpenAndFollow(Action open)
    {
        var front = _tabManager.SelectedItem;
        UncoverTabs();
        open();
        if (ReferenceEquals(front, _tabManager.SelectedItem))
        {
            FollowActiveTab();
        }
    }

    void IObjectCommands.OpenInNewTab(ObjectEntry entry)
    {
        UncoverTabs();
        AddTable(entry.Schema, entry.Name, entry.Kind, null, null);
    }

    void IObjectCommands.ShowStructure(ObjectEntry entry) => OpenAndFollow(() => OpenTable(entry)?.ShowStructure());

    void IObjectCommands.ShowDdl(ObjectEntry entry) => OpenAndFollow(() => OpenTable(entry)?.ShowDdl());

    void IObjectCommands.OpenDiagram(string? schema) => OpenAndFollow(() => OpenDiagram(schema));

    void IObjectCommands.NewTable(string? schema)
    {
        UncoverTabs();
        NewTable(schema);
    }

    void IObjectCommands.PickDatabase(DatabaseSession session, string name) => PickDatabase(session, name);

    Task IObjectCommands.DropDatabaseAsync(string database) => DropDatabaseAsync(database);

    Task IObjectCommands.DropSchemaAsync(string schema) => DropSchemaAsync(schema);

    Task IObjectCommands.TruncateAsync(ObjectEntry entry) => TruncateAsync(entry);

    Task IObjectCommands.DropAsync(ObjectEntry entry) => DropAsync(entry);

    Task IObjectCommands.MaintainAsync(ObjectEntry entry, MaintenanceOpInfo info) => MaintainAsync(entry, info);

    Task IObjectCommands.ImportCsvAsync(ObjectEntry entry) => ImportCsvAsync(entry);

    Task IObjectCommands.BackUpDatabaseAsync() => BackUpDatabaseAsync();

    Task IObjectCommands.RestoreDatabaseAsync() => RestoreDatabaseAsync();
}
