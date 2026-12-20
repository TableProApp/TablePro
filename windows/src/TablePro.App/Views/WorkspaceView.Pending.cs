using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Truncate and Drop wait in the window until Save, marked on their rows and listed in a bar, then run as one change
// the core orders and Safe Mode asks about with every statement, as the Mac holds them (docs/decisions/0040).
public sealed partial class WorkspaceView
{
    private readonly PendingCatalogChanges _pending = new();

    // Set from Save's question until its outcome is read, so nothing takes back a change the run may still make.
    private bool _savingPending;

    public bool HasPendingChanges => !_pending.IsEmpty;

    public bool CanChangePending => !_pending.IsEmpty && !_savingPending;

    private void OnPendingChanged(object? sender, EventArgs e)
    {
        ShowPending();
        MarkPending(Objects);
        if (ObjectList.ItemsSource is IEnumerable<ObjectNode> listed)
        {
            foreach (var node in listed)
            {
                MarkPending(node);

                // The list names a row's container once, when it is made (OnObjectContainerChanging).
                if (ObjectList.ContainerFromItem(node) is DependencyObject container)
                {
                    Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(container, node.AccessibleName);
                }
            }
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void MarkPending(IEnumerable<ObjectNode> nodes)
    {
        foreach (var node in nodes)
        {
            MarkPending(node);
            if (node.Kind is ObjectNodeKind.Schema or ObjectNodeKind.Folder)
            {
                MarkPending(node.Children);
            }
        }
    }

    private ObjectNode MarkPending(ObjectNode node)
    {
        node.Pending = node is { Kind: ObjectNodeKind.Item, Entry: { } entry }
            ? _pending.StateOf(PendingObject.Of(entry))
            : PendingObjectChange.None;
        return node;
    }

    private void ShowPending()
    {
        if (_pending.IsEmpty)
        {
            PendingBar.IsOpen = false;
            PendingBar.Visibility = Visibility.Collapsed;
            return;
        }

        var truncated = _pending.Truncated.Select(target => target.Name).ToList();
        var dropped = _pending.Dropped.Select(target => target.Name).ToList();
        PendingBar.Title = Strings.Plural("PendingBarTitle", _pending.Count, _pending.Count);
        PendingBar.Message = Strings.Sentences(
            truncated.Count > 0 ? Strings.Format("PendingTruncateList", Strings.List(truncated)) : null,
            dropped.Count > 0 ? Strings.Format("PendingDropList", Strings.List(dropped)) : null);
        UpdatePendingButtons();
        PendingBar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes, so it opens again.
        PendingBar.IsOpen = false;
        PendingBar.IsOpen = true;
    }

    private void UpdatePendingButtons()
    {
        PendingSaveButton.IsEnabled = !_savingPending && !EditingHeld;
        PendingDiscardButton.IsEnabled = !_savingPending && !EditingHeld;
    }

    private async void OnSavePending(object sender, RoutedEventArgs e) => await SavePendingAsync().ConfigureAwait(true);

    private async void OnPreviewPending(object sender, RoutedEventArgs e) => await PreviewPendingAsync().ConfigureAwait(true);

    private async void OnDiscardPending(object sender, RoutedEventArgs e) => await DiscardPendingAsync().ConfigureAwait(true);

    // Every statement in the order it runs, as Save plans it now; a plan the engine refuses says why instead.
    public async Task PreviewPendingAsync()
    {
        if (_pending.IsEmpty || _session is not { } session)
        {
            return;
        }

        try
        {
            using var change = session.PlanCatalogChanges(_pending.Operations);
            await RowEditDialogs.ShowPreviewAsync(this, Planned(change), null).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            await RowEditDialogs.ShowPreviewAsync(this, [], Strings.Error(exception.Error)).ConfigureAwait(true);
        }
    }

    public async Task<bool> DiscardPendingAsync()
    {
        if (_pending.IsEmpty)
        {
            return true;
        }

        if (_savingPending)
        {
            return false;
        }

        if (!await RowEditDialogs.ConfirmDiscardAsync(this).ConfigureAwait(true))
        {
            return false;
        }

        _pending.Clear();
        return true;
    }

    // True once every change landed, or there was none. A change the server refused leaves them all waiting.
    public async Task<bool> SavePendingAsync()
    {
        if (_pending.IsEmpty)
        {
            return true;
        }

        if (_session is not { } session || _exporting is not null || _savingPending)
        {
            return false;
        }

        _savingPending = true;
        OnPendingChanged(this, EventArgs.Empty);
        try
        {
            return await SavePendingAsync(session).ConfigureAwait(true);
        }
        finally
        {
            _savingPending = false;
            OnPendingChanged(this, EventArgs.Empty);
        }
    }

    private async Task<bool> SavePendingAsync(DatabaseSession session)
    {
        CatalogChange change;
        try
        {
            change = session.PlanCatalogChanges(_pending.Operations);
        }
        catch (TableProException exception)
        {
            await CatalogDialogs.ShowRefusedAsync(this, Strings.Get("PendingSaveFailed"), Strings.Error(exception.Error))
                .ConfigureAwait(true);
            return false;
        }

        using (change)
        {
            // Emptying and dropping ask at every level but Read-only, which the run refuses with its own reason.
            if (change.Gate != SaveGate.Refuse
                && !await RowEditDialogs.ConfirmSaveAsync(this, session.Name, Planned(change)).ConfigureAwait(true))
            {
                return false;
            }

            var (run, landed) = await RunCatalogChangeOnceAsync(session, change, "PendingSaveFailed").ConfigureAwait(true);
            switch (run)
            {
                case CatalogRun.Landed:
                    await FollowSavedAsync(session, _pending.ForgetLanded(change.Operations)).ConfigureAwait(true);
                    return true;
                case CatalogRun.Unknown when Holds(session):
                    // What landed before the run stopped is done, so a second Save never runs it again.
                    await FollowSavedAsync(session, _pending.ForgetLanded(change.Operations.Take(landed)))
                        .ConfigureAwait(true);
                    await ForgetGoneDropsAsync(session, _pending.Dropped).ConfigureAwait(true);
                    return false;
                default:
                    return false;
            }
        }
    }

    // Before a window closes or disconnects: Save closes once they landed, Don't save drops them, Cancel keeps all.
    internal async Task<bool> ConfirmPendingAsync(bool offerSave)
    {
        // A save that runs now stops with the window, as any catalog change does.
        if (_pending.IsEmpty || _savingPending)
        {
            return true;
        }

        var answer = await RowEditDialogs.AskSaveBeforeCloseAsync(this, _connection.Title, offerSave && _session is not null)
            .ConfigureAwait(true);
        switch (answer)
        {
            case SaveBeforeClose.Save:
                return await SavePendingAsync().ConfigureAwait(true);
            case SaveBeforeClose.DontSave:
                _pending.Clear();
                return true;
            default:
                return false;
        }
    }

    private static List<PlannedStatement> Planned(CatalogChange change) =>
        [.. change.Statements.Select(statement => new PlannedStatement(statement, []))];

    // As each change did when it ran at once: emptied tables read again, a dropped object's tabs, filter and layout
    // go, and the tree is read again.
    private async Task FollowSavedAsync(DatabaseSession session, IReadOnlyList<PendingLanded> landed)
    {
        var truncated = landed.Where(each => each.Change == PendingObjectChange.Truncate).Select(each => each.Target).ToList();
        var dropped = landed.Where(each => each.Change == PendingObjectChange.Drop).Select(each => each.Target).ToList();
        foreach (var target in dropped)
        {
            if (ObjectFolders.HasRows(target.Kind))
            {
                await DiscardTabsAsync(view => view.Shows(target.Schema, target.Name)).ConfigureAwait(true);
                _workbench.TableFilters.ForgetTable(FilterConnection, session.Database, target.Table);
                _workbench.ColumnLayouts.ForgetTable(FilterConnection, session.Database, target.Table);
                _workbench.HighlightRules.ForgetTable(FilterConnection, session.Database, target.Table);
            }
            else
            {
                await DiscardObjectTabsAsync(shown => shown.Kind == target.Kind && shown.Name == target.Name
                        && (shown.Schema is null || target.Schema is null || shown.Schema == target.Schema))
                    .ConfigureAwait(true);
            }
        }

        if (dropped.Count > 0)
        {
            // Cascade takes the views on a dropped table with it, and a partitioned table its partitions.
            foreach (var schema in dropped.Select(target => target.Schema).Distinct())
            {
                await DiscardGoneTabsAsync(session, schema).ConfigureAwait(true);
            }

            await RefreshAsync().ConfigureAwait(true);
        }

        if (truncated.Count > 0)
        {
            // A cascade empties the tables pointing at an emptied one, so every table tab reads again; one holding
            // edits comes forward first, since the question names no table.
            foreach (var item in _tabManager.TabItems.Where(item => _tabManager.ContentOf(item) is TableTabView).ToList())
            {
                if (_tabManager.ContentOf(item) is TableTabView view && _tabManager.IndexOf(item) >= 0)
                {
                    if (view.Model.HasUnsavedChanges)
                    {
                        _tabManager.SelectedItem = item;
                    }

                    await view.RefreshRowsAsync().ConfigureAwait(true);
                }
            }
        }

        if (dropped.Select(target => target.Schema).Distinct().ToList() is [{ } only] && !_singleSchema)
        {
            RevealSchema(only);
        }
    }

    // A save that may have run in part keeps waiting only what the catalog still lists.
    private async Task ForgetGoneDropsAsync(DatabaseSession session, IReadOnlyList<PendingObject> dropped)
    {
        foreach (var schema in dropped.Select(target => target.Schema).Distinct())
        {
            IReadOnlyList<ObjectEntry> objects;
            try
            {
                var scope = schema is null ? ObjectScope.DefaultSchema : ObjectScope.Schema(schema);
                objects = await session.RefreshObjectsAsync(scope).ConfigureAwait(true);
            }
            catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
            {
                continue;
            }

            if (!Holds(session))
            {
                return;
            }

            // Gone, so it ran: its tabs, filter and layout go as a landed drop's do.
            var gone = _pending.ForgetDropped(target => target.Schema == schema
                && !objects.Any(entry => entry.Name == target.Name && entry.Kind == target.Kind));
            await FollowSavedAsync(session, gone).ConfigureAwait(true);
        }
    }
}
