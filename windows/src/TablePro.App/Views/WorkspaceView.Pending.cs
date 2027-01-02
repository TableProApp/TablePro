using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Truncate and Drop wait in the window until Save, marked on their rows and listed in a bar, then run as one change
// the core orders and Safe Mode asks about with every statement, as the Mac holds them (docs/decisions/0040, 0059).
public sealed partial class WorkspaceView
{
    private readonly PendingCatalogChanges _pending = new();

    // Set from Save's question until its outcome is read, so nothing takes back a change the run may still make.
    private bool _savingPending;

    public bool HasPendingChanges => !_pending.IsEmpty;

    public bool CanChangePending => !_pending.IsEmpty && !_savingPending;

    private void OnPendingChanged(object? sender, EventArgs e) => ShowPending();

    private void ShowPending()
    {
        PendingChanges.Show(_pending, _session?.CatalogAbilities.Keyspaces == true);
        ShowPendingAnswers();
        Sidebar.ShowPendingMarks();
        CommandsChanged?.Invoke(this, EventArgs.Empty);
    }

    private void ShowPendingAnswers() => PendingChanges.AllowAnswers(!_savingPending && !EditingHeld);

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

        if (_session is not { } session || _activity.IsBusy || _savingPending)
        {
            return false;
        }

        _savingPending = true;
        ShowPending();
        try
        {
            return await SavePendingAsync(session).ConfigureAwait(true);
        }
        finally
        {
            _savingPending = false;
            ShowPending();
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

            var before = _pending.Dropped.Count > 0
                ? await ListRememberedAsync(session).ConfigureAwait(true)
                : new ListedTables();
            var (run, landed) = await RunCatalogChangeOnceAsync(session, change, "PendingSaveFailed").ConfigureAwait(true);
            switch (run)
            {
                case CatalogRun.Landed:
                    await FollowSavedAsync(session, _pending.ForgetLanded(change.Operations), before)
                        .ConfigureAwait(true);
                    return true;
                case CatalogRun.Unknown when Holds(session):
                    // What landed before the run stopped is done, so a second Save never runs it again.
                    await FollowSavedAsync(session, _pending.ForgetLanded(change.Operations.Take(landed)), before)
                        .ConfigureAwait(true);
                    await ForgetGoneDropsAsync(session, _pending.Dropped, before).ConfigureAwait(true);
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
    private async Task FollowSavedAsync(
        DatabaseSession session, IReadOnlyList<PendingLanded> landed, ListedTables before)
    {
        var truncated = landed.Where(each => each.Change == PendingObjectChange.Truncate).Select(each => each.Target).ToList();
        var dropped = landed.Where(each => each.Change == PendingObjectChange.Drop).Select(each => each.Target).ToList();
        var objects = dropped.Where(target => target.Container is null).ToList();
        var databases = dropped.Where(target => target.Container == PendingContainer.Database).ToList();
        // Where databases are schemas, one is a schema of this connection's catalog.
        var schemas = dropped.Where(target => target.Container == PendingContainer.Schema)
            .Concat(session.Layout == DatabaseLayout.AsSchemas ? databases : [])
            .Select(target => target.Name)
            .ToList();
        foreach (var target in objects)
        {
            if (target.Kind is { } kind && ObjectFolders.HasRows(kind))
            {
                await DiscardTabsAsync(view => view.Shows(target.Schema, target.Name)).ConfigureAwait(true);
                ForgetTable(session, target.Table);
            }
            else
            {
                await DiscardObjectTabsAsync(shown => shown.Kind == target.Kind && shown.Name == target.Name
                        && (shown.Schema is null || target.Schema is null || shown.Schema == target.Schema))
                    .ConfigureAwait(true);
            }
        }

        foreach (var schema in schemas)
        {
            await DiscardObjectTabsAsync(shown => string.Equals(shown.Schema, schema, StringComparison.Ordinal))
                .ConfigureAwait(true);
            _workbench.TableFilters.ForgetSchema(FilterConnection, session.Database, schema);
            _workbench.FilterPresets.ForgetSchema(FilterConnection, session.Database, schema);
            _workbench.ColumnLayouts.ForgetSchema(FilterConnection, session.Database, schema);
            _workbench.HighlightRules.ForgetSchema(FilterConnection, session.Database, schema);
            _workbench.ReferenceLabels.ForgetSchema(FilterConnection, session.Database, schema);
            if (session.Layout == DatabaseLayout.AsSchemas && _database.Dropped(schema))
            {
                SessionChanged?.Invoke(this, EventArgs.Empty);
            }
        }

        // Elsewhere a dropped database is another catalog than this window's, which keeps its tabs and its tree.
        foreach (var database in session.Layout == DatabaseLayout.AsSchemas ? [] : databases)
        {
            _workbench.TableFilters.ForgetDatabase(FilterConnection, database.Name);
            _workbench.FilterPresets.ForgetDatabase(FilterConnection, database.Name);
            _workbench.ColumnLayouts.ForgetDatabase(FilterConnection, database.Name);
            _workbench.HighlightRules.ForgetDatabase(FilterConnection, database.Name);
            _workbench.ReferenceLabels.ForgetDatabase(FilterConnection, database.Name);
        }

        var kept = objects.Select(target => target.Schema)
            .Where(schema => schema is null || !schemas.Contains(schema))
            .Distinct()
            .ToList();
        if (objects.Count > 0 || schemas.Count > 0)
        {
            // Cascade takes the views on a dropped table with it, a partitioned table its partitions, and a schema the
            // views in other schemas that read its tables.
            foreach (var schema in kept.Count > 0 ? kept : [null])
            {
                await DiscardGoneTabsAsync(session, schema, before).ConfigureAwait(true);
            }

            await RefreshAsync().ConfigureAwait(true);
            if (databases.Count > 0)
            {
                Sidebar.ShowDatabase();
            }
        }

        if (truncated.Count > 0)
        {
            // A cascade empties the tables pointing at an emptied one, so every table tab reads again; one holding
            // edits comes forward first, so its question is asked over its own rows.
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

        if (kept is [{ } only] && !Sidebar.SingleSchema)
        {
            Sidebar.RevealSchema(only);
        }
    }

    // A save that may have run in part keeps waiting only what the catalog still lists.
    private async Task ForgetGoneDropsAsync(
        DatabaseSession session, IReadOnlyList<PendingObject> dropped, ListedTables before)
    {
        foreach (var schema in dropped.Where(target => target.Container is null).Select(target => target.Schema).Distinct())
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
            var gone = _pending.ForgetDropped(target => target.Container is null
                && target.Schema == schema
                && !objects.Any(entry => entry.Name == target.Name && entry.Kind == target.Kind));
            await FollowSavedAsync(session, gone, before).ConfigureAwait(true);
        }

        foreach (var container in dropped.Select(target => target.Container).OfType<PendingContainer>().Distinct())
        {
            IReadOnlyList<SchemaEntry> listed;
            try
            {
                listed = container == PendingContainer.Schema
                    ? await session.RefreshSchemasAsync().ConfigureAwait(true)
                    : await session.GetDatabasesAsync().ConfigureAwait(true);
            }
            catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
            {
                continue;
            }

            if (!Holds(session))
            {
                return;
            }

            var gone = _pending.ForgetDropped(target => target.Container == container
                && !listed.Any(entry => entry.Name == target.Name));
            await FollowSavedAsync(session, gone, before).ConfigureAwait(true);
        }
    }
}
