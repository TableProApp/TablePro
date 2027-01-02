using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A new schema or database runs once answered (core 0013); a truncate or drop waits for Save (windows 0040, 0059).
public sealed partial class WorkspaceView
{
    // Read-only, by the connection or its Safe Mode, offers none of them, nor does a window whose bar is busy with an
    // export, an import or another change.
    private CatalogAbilities Abilities =>
        _session is { IsReadOnly: false } session && !_activity.IsBusy && !EditingHeld
            ? session.CatalogAbilities
            : CatalogAbilities.None;

    public bool CanCreateDatabase => Abilities.CreateDatabase;

    public bool CanCreateSchema => Abilities.CreateSchema;

    public bool CanCreateTable => Abilities.CreateTable;

    // The designer on an empty draft, in schema or the connection's default (docs/decisions/0034-table-designer.md).
    public void NewTable(string? schema = null)
    {
        if (CanCreateTable)
        {
            // Where databases are schemas, the one picked in the window is where the table goes, as a query runs there.
            AddNewTable(schema ?? (_session is { Layout: DatabaseLayout.AsSchemas } ? _database.Default : null), null);
        }
    }

    public bool CanTruncate(ObjectEntry entry) => IsTable(entry) && Abilities.TruncateTable;

    public bool CanDrop(ObjectEntry entry) => IsTable(entry)
        ? Abilities.DropTable
        : DroppableObjects.Of(entry.Kind) is { } droppable && Abilities.Drops(droppable);

    public async Task NewSchemaAsync()
    {
        if (_session is not { } session || !CanCreateSchema)
        {
            return;
        }

        var abilities = Abilities;
        var choices = abilities.SchemaOwner ? await ChoicesAsync(session).ConfigureAwait(true) : NewDatabaseChoices.None;
        if (!Holds(session))
        {
            return;
        }

        using var change = await CatalogDialogs.AskNewSchemaAsync(this, session, abilities, choices).ConfigureAwait(true);
        if (change is null || !await RunCatalogChangeAsync(session, change, "CreateSchemaFailed").ConfigureAwait(true))
        {
            return;
        }

        await RefreshAsync().ConfigureAwait(true);
        if (CreatedName(change) is { } name)
        {
            Sidebar.RevealSchema(name);
        }
    }

    public async Task NewDatabaseAsync()
    {
        if (_session is not { } session || !CanCreateDatabase)
        {
            return;
        }

        var abilities = Abilities;
        var choices = await ChoicesAsync(session).ConfigureAwait(true);
        if (!Holds(session))
        {
            return;
        }

        using var change = await CatalogDialogs.AskNewDatabaseAsync(this, session, abilities, choices).ConfigureAwait(true);
        if (change is null
            || !await RunCatalogChangeAsync(session, change, abilities.Keyspaces ? "CreateKeyspaceFailed" : "CreateDatabaseFailed")
                .ConfigureAwait(true))
        {
            return;
        }

        if (session.Layout == DatabaseLayout.AsSchemas)
        {
            await RefreshAsync().ConfigureAwait(true);
        }

        // As macOS does, the window goes on in the new database.
        if (CreatedName(change) is { } name && Holds(session))
        {
            PickDatabase(session, name);
        }
    }

    private static bool IsTable(ObjectEntry entry) => entry.Kind is ObjectKind.Table or ObjectKind.PartitionedTable;

    private static string? CreatedName(CatalogChange change) => change.Operation switch
    {
        CatalogOperation.CreateSchema schema => schema.Name,
        CatalogOperation.CreateDatabase database => database.Draft.Name,
        _ => null,
    };

    // Only a creation is asked again with its statements.
    private string ReviewTitle(CatalogChange change)
    {
        var name = CreatedName(change) ?? string.Empty;
        return change.Operation is CatalogOperation.CreateSchema
            ? Strings.Format("CreateSchemaReviewTitle", name)
            : Strings.Format(Abilities.Keyspaces ? "CreateKeyspaceReviewTitle" : "CreateDatabaseReviewTitle", name);
    }

    private async Task TruncateAsync(ObjectEntry entry)
    {
        if (_session is not { } session || !CanTruncate(entry))
        {
            return;
        }

        var table = new TableName(entry.Schema, entry.Name);
        var abilities = Abilities;
        var referencing = await ReferencingAsync(session, table).ConfigureAwait(true);
        if (!Holds(session))
        {
            return;
        }

        if (referencing.Count > 0 && abilities.TruncateRefusedWhenReferenced)
        {
            await CatalogDialogs.ShowRefusedAsync(
                    this,
                    Strings.Get("TruncateRefusedTitle"),
                    Strings.Format("TruncateRefusedMessage", entry.Name, CatalogDialogs.Names(table, referencing)))
                .ConfigureAwait(true);
            return;
        }

        var clusters = abilities.OnCluster ? (await ChoicesAsync(session).ConfigureAwait(true)).Clusters : [];
        if (!Holds(session))
        {
            return;
        }

        using var change = await CatalogDialogs.AskTruncateAsync(this, session, table, abilities, clusters).ConfigureAwait(true);
        if (change is not null && Holds(session))
        {
            _pending.Stage(PendingObject.Of(entry), change.Operation);
        }
    }

    private async Task DropAsync(ObjectEntry entry)
    {
        if (_session is not { } session || !CanDrop(entry))
        {
            return;
        }

        var table = new TableName(entry.Schema, entry.Name);
        var abilities = Abilities;
        if (DroppableObjects.Of(entry.Kind) is { } droppable)
        {
            using var dropped = await CatalogDialogs.AskDropObjectAsync(this, session, droppable, table, abilities)
                .ConfigureAwait(true);
            if (dropped is not null && Holds(session))
            {
                _pending.Stage(PendingObject.Of(entry), dropped.Operation);
            }

            return;
        }

        // A table pointing at this one that already waits for its drop runs first in the same write, in the order held.
        IReadOnlyList<TableName> referencing =
            [.. (await ReferencingAsync(session, table).ConfigureAwait(true)).Where(source => !WaitsForDrop(source))];
        if (!Holds(session))
        {
            return;
        }

        if (referencing.Count > 0 && !abilities.DropTableCascade)
        {
            await CatalogDialogs.ShowRefusedAsync(
                    this,
                    Strings.Get("DropTableRefusedTitle"),
                    Strings.Format("DropTableRefusedMessage", entry.Name, CatalogDialogs.Names(table, referencing)))
                .ConfigureAwait(true);
            return;
        }

        using var change = await CatalogDialogs.AskDropTableAsync(this, session, table, abilities, referencing)
            .ConfigureAwait(true);
        if (change is not null && Holds(session))
        {
            _pending.Stage(PendingObject.Of(entry), change.Operation);
        }
    }

    private async Task DropSchemaAsync(string schema)
    {
        if (_session is not { } session || !Abilities.DropSchema)
        {
            return;
        }

        using var change = await CatalogDialogs.AskDropSchemaAsync(this, session, schema, Abilities).ConfigureAwait(true);
        if (change is not null && Holds(session))
        {
            _pending.Stage(PendingObject.OfSchema(schema), change.Operation);
        }
    }

    private async Task DropDatabaseAsync(string database)
    {
        if (_session is not { } session || !Abilities.DropDatabase)
        {
            return;
        }

        var abilities = Abilities;
        var clusters = abilities.OnCluster ? (await ChoicesAsync(session).ConfigureAwait(true)).Clusters : [];
        if (!Holds(session))
        {
            return;
        }

        using var change = await CatalogDialogs.AskDropDatabaseAsync(this, session, database, abilities, clusters)
            .ConfigureAwait(true);
        if (change is not null && Holds(session))
        {
            _pending.Stage(PendingObject.OfDatabase(database), change.Operation);
        }
    }

    // A creation that Safe Mode asks before is asked once more with the statements; the save of waiting changes asked its
    // own question. True only once the change landed on this window's session.
    private async Task<bool> RunCatalogChangeAsync(DatabaseSession session, CatalogChange change, string failedTitle) =>
        (await RunCatalogChangeOnceAsync(session, change, failedTitle).ConfigureAwait(true)).Run == CatalogRun.Landed;

    // Landed counts the operations known to have landed, in the order they ran.
    private async Task<(CatalogRun Run, int Landed)> RunCatalogChangeOnceAsync(
        DatabaseSession session,
        CatalogChange change,
        string failedTitle)
    {
        if (!Holds(session))
        {
            return (CatalogRun.NotRun, 0);
        }

        if (change.Gate == SaveGate.Refuse)
        {
            await CatalogDialogs.ShowRefusedAsync(this, Strings.Get(failedTitle), Strings.Get("EditLockReadOnly"))
                .ConfigureAwait(true);
            return (CatalogRun.NotRun, 0);
        }

        if (change.Gate == SaveGate.Confirm && !change.IsDestructive)
        {
            var statements = change.Statements.Select(statement => new PlannedStatement(statement, [])).ToList();
            if (!await RowEditDialogs.ConfirmRunAsync(this, ReviewTitle(change), session.Name, statements).ConfigureAwait(true))
            {
                return (CatalogRun.NotRun, 0);
            }
        }

        if (_activity.TryBegin() is not { } run)
        {
            return (CatalogRun.NotRun, 0);
        }

        // The bar's Cancel stops a change waiting on a lock, and leaving the window stops it too.
        using var running = run;
        Activity.ShowRunning(Strings.Format("CatalogChangeRunning", session.Name));
        CatalogChangeOutcome outcome;
        try
        {
            outcome = await change.RunAsync(confirmed: true, running.Token).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            await CatalogDialogs.ShowRefusedAsync(this, Strings.Get(failedTitle), Strings.Error(exception.Error))
                .ConfigureAwait(true);
            return (CatalogRun.NotRun, 0);
        }
        catch (OperationCanceledException)
        {
            // A statement stopped once sent may have run, so the tree is read again and nothing closes.
            if (Holds(session))
            {
                Activity.ShowEnded(InfoBarSeverity.Informational, Strings.Get("CatalogChangeStopped"));
                await RefreshAsync().ConfigureAwait(true);
            }

            return (CatalogRun.Unknown, 0);
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the change waited.
            return (CatalogRun.NotRun, 0);
        }
        finally
        {
            Activity.CloseIfRunning();
            running.Dispose();
        }

        switch (outcome)
        {
            case CatalogChangeOutcome.Failed failed:
                await CatalogDialogs.ShowRefusedAsync(this, Strings.Get(failedTitle), Strings.Error(failed.Error))
                    .ConfigureAwait(true);
                return (CatalogRun.NotRun, 0);
            case CatalogChangeOutcome.Unknown unknown:
                // It may not have landed, so the tree is read again but no tab or kept filter goes with it.
                await CatalogDialogs.ShowRefusedAsync(
                        this,
                        Strings.Get(failedTitle),
                        Strings.Sentences(Strings.Error(unknown.Error), Strings.Get("CatalogChangeUnknown")))
                    .ConfigureAwait(true);
                if (Holds(session))
                {
                    await RefreshAsync().ConfigureAwait(true);
                }

                return (CatalogRun.Unknown, unknown.Landed);
            default:
                return Holds(session) ? (CatalogRun.Landed, change.Operations.Count) : (CatalogRun.NotRun, 0);
        }
    }

    private enum CatalogRun
    {
        NotRun,
        Landed,

        // It may have landed in part or in full.
        Unknown,
    }

    private bool WaitsForDrop(TableName table) => _pending.Dropped.Any(dropped =>
        dropped.Kind is { } kind
        && ObjectFolders.HasRows(kind)
        && string.Equals(dropped.Name, table.Name, StringComparison.Ordinal)
        && (dropped.Schema is null || table.Schema is null || string.Equals(dropped.Schema, table.Schema, StringComparison.Ordinal)));

    // The keys that cannot be read leave the refusal to the server.
    private static async Task<IReadOnlyList<TableName>> ReferencingAsync(DatabaseSession session, TableName table)
    {
        try
        {
            using var keys = await session.ReadTableKeysAsync(table).ConfigureAwait(true);
            return keys.ReferencingTables;
        }
        catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
        {
            return [];
        }
    }

    // A server that lists none leaves every picker with only its own default.
    private static async Task<NewDatabaseChoices> ChoicesAsync(DatabaseSession session)
    {
        try
        {
            return await session.GetDatabaseChoicesAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is TableProException or ObjectDisposedException)
        {
            return NewDatabaseChoices.None;
        }
    }

    private List<TableTabView> TableViews() =>
        [.. _tabManager.TabItems.Select(item => _tabManager.ContentOf(item)).OfType<TableTabView>()];

    // A read can outlast the window's session: a disconnect replaces it, and the last holder disposes it.
    private bool Holds(DatabaseSession session) => ReferenceEquals(_session, session);

    // The schemas whose tables keep a filter, a preset, a layout, highlight rules or picker columns here.
    private IEnumerable<string?> RememberedSchemas(DatabaseSession session) =>
        _workbench.TableFilters.SchemasWithFilters(FilterConnection, session.Database)
            .Concat(_workbench.FilterPresets.SchemasWithPresets(FilterConnection, session.Database))
            .Concat(_workbench.ColumnLayouts.SchemasWithLayouts(FilterConnection, session.Database))
            .Concat(_workbench.HighlightRules.SchemasWithRules(FilterConnection, session.Database))
            .Concat(_workbench.ReferenceLabels.SchemasWithLabels(FilterConnection, session.Database))
            .Distinct();

    // Read from the server, since the tree can still show a table a query tab renamed.
    private async Task<ListedTables> ListRememberedAsync(DatabaseSession session)
    {
        var listed = new ListedTables();
        foreach (var schema in RememberedSchemas(session).ToList())
        {
            try
            {
                var scope = schema is null ? ObjectScope.DefaultSchema : ObjectScope.Schema(schema);
                var objects = await session.RefreshObjectsAsync(scope).ConfigureAwait(true);
                listed.Add(schema, objects.Select(entry => entry.Name));
            }
            catch (TableProException)
            {
            }
            catch (ObjectDisposedException)
            {
                break;
            }
        }

        return listed;
    }

    private void ForgetTable(DatabaseSession session, TableName table)
    {
        _workbench.TableFilters.ForgetTable(FilterConnection, session.Database, table);
        _workbench.FilterPresets.ForgetTable(FilterConnection, session.Database, table);
        _workbench.ColumnLayouts.ForgetTable(FilterConnection, session.Database, table);
        _workbench.HighlightRules.ForgetTable(FilterConnection, session.Database, table);
        _workbench.ReferenceLabels.ForgetTable(FilterConnection, session.Database, table);
    }

    // The objects of each schema a table or definition tab shows or a table keeps something in, read again. A tab on an
    // object the catalog no longer lists goes, and so does what a table kept that was listed before the drop. A schema
    // that cannot be read changes nothing.
    private async Task DiscardGoneTabsAsync(DatabaseSession session, string? dropped, ListedTables before)
    {
        HashSet<ShownObject> gone = [];
        var schemas = ObjectTabs().Select(shown => shown.Schema)
            .Concat(RememberedSchemas(session))
            .Append(dropped)
            .Distinct()
            .ToList();
        foreach (var schema in schemas)
        {
            IReadOnlyList<ObjectEntry> objects;
            try
            {
                var scope = schema is null ? ObjectScope.DefaultSchema : ObjectScope.Schema(schema);
                objects = await session.RefreshObjectsAsync(scope).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                continue;
            }
            catch (ObjectDisposedException)
            {
                return;
            }

            if (!Holds(session))
            {
                return;
            }

            foreach (var table in before.Gone(schema, objects.Select(entry => entry.Name)))
            {
                ForgetTable(session, table);
            }

            foreach (var shown in ObjectTabs().Where(shown => shown.Schema == schema))
            {
                if (!objects.Any(shown.Is))
                {
                    gone.Add(shown);
                }
            }
        }

        await DiscardObjectTabsAsync(gone.Contains).ConfigureAwait(true);

        // A table that stays can lose a foreign key into one that went, so every other table tab reads its keys again.
        foreach (var view in TableViews())
        {
            await view.ForgetCatalogAsync().ConfigureAwait(true);
        }
    }

    private List<ShownObject> ObjectTabs() =>
        [.. _tabManager.TabItems.Select(item => ShownObject.Of(_tabManager.ContentOf(item))).OfType<ShownObject>()];

    // The object is gone, so its tabs close without asking, and none is kept to reopen.
    private async Task DiscardObjectTabsAsync(Func<ShownObject, bool> shows)
    {
        var items = _tabManager.TabItems
            .Where(item => ShownObject.Of(_tabManager.ContentOf(item)) is { } shown && shows(shown))
            .ToList();
        foreach (var item in items)
        {
            await _tabManager.DiscardAsync(item).ConfigureAwait(true);
        }
    }

    // The table is gone, so its tabs close without asking about their changes, and none is kept to reopen.
    private async Task DiscardTabsAsync(Func<TableTabView, bool> shows)
    {
        var items = _tabManager.TabItems
            .Where(item => _tabManager.ContentOf(item) is TableTabView view && shows(view))
            .ToList();
        foreach (var item in items)
        {
            await _tabManager.DiscardAsync(item).ConfigureAwait(true);
        }
    }
}
