using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A schema or database change runs once answered (core 0013); a truncate or object drop waits for Save (windows 0040).
public sealed partial class WorkspaceView
{
    // Read-only, by the connection or its Safe Mode, offers none of them, nor does a window whose bar is busy with an
    // export, an import or another change.
    private CatalogAbilities Abilities =>
        _session is { IsReadOnly: false } session && _exporting is null && !EditingHeld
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
            AddNewTable(schema ?? (_session is { Layout: DatabaseLayout.AsSchemas } ? _defaultDatabase : null), null);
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
            RevealSchema(name);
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

    // What the menu offers to change on the object, and to take back once it waits for Save.
    private void AddChangeItems(MenuFlyout menu, ObjectEntry entry)
    {
        if (_savingPending)
        {
            return;
        }

        var target = PendingObject.Of(entry);
        var state = _pending.StateOf(target);
        var truncate = CanTruncate(entry);
        var drop = CanDrop(entry);
        if (!truncate && !drop && state == PendingObjectChange.None)
        {
            return;
        }

        menu.Items.Add(new MenuFlyoutSeparator());
        if (state == PendingObjectChange.Truncate)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuCancelTruncate", Symbol.Undo, () => _pending.Unstage(target)));
        }
        else if (truncate)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuTruncate", Symbol.Clear, async () => await TruncateAsync(entry).ConfigureAwait(true)));
        }

        if (state == PendingObjectChange.Drop)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuCancelDrop", Symbol.Undo, () => _pending.Unstage(target)));
        }
        else if (drop)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuDrop", Symbol.Delete, async () => await DropAsync(entry).ConfigureAwait(true)));
        }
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
        if (change is null || !await RunCatalogChangeAsync(session, change, "DropSchemaFailed").ConfigureAwait(true))
        {
            return;
        }

        await DiscardObjectTabsAsync(shown => string.Equals(shown.Schema, schema, StringComparison.Ordinal))
            .ConfigureAwait(true);
        _workbench.TableFilters.ForgetSchema(FilterConnection, session.Database, schema);
        _workbench.ColumnLayouts.ForgetSchema(FilterConnection, session.Database, schema);
        _workbench.HighlightRules.ForgetSchema(FilterConnection, session.Database, schema);
        // Cascade drops the views in other schemas that read this one's tables too.
        await DiscardGoneTabsAsync(session, null).ConfigureAwait(true);
        await RefreshAsync().ConfigureAwait(true);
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
        if (change is null
            || !await RunCatalogChangeAsync(session, change, abilities.Keyspaces ? "DropKeyspaceFailed" : "DropDatabaseFailed")
                .ConfigureAwait(true))
        {
            return;
        }

        if (session.Layout == DatabaseLayout.AsSchemas)
        {
            // Each database is a schema of this connection's catalog, so its tabs and filters go with it.
            await DiscardObjectTabsAsync(shown => string.Equals(shown.Schema, database, StringComparison.Ordinal))
                .ConfigureAwait(true);
            _workbench.TableFilters.ForgetSchema(FilterConnection, session.Database, database);
            _workbench.ColumnLayouts.ForgetSchema(FilterConnection, session.Database, database);
            _workbench.HighlightRules.ForgetSchema(FilterConnection, session.Database, database);
            await DiscardGoneTabsAsync(session, null).ConfigureAwait(true);
            if (string.Equals(_defaultDatabase, database, StringComparison.Ordinal))
            {
                _defaultDatabase = null;
                SessionChanged?.Invoke(this, EventArgs.Empty);
            }

            await RefreshAsync().ConfigureAwait(true);
            ShowDatabase();
        }
        else
        {
            _workbench.TableFilters.ForgetDatabase(FilterConnection, database);
            _workbench.ColumnLayouts.ForgetDatabase(FilterConnection, database);
            _workbench.HighlightRules.ForgetDatabase(FilterConnection, database);
        }
    }

    // A creation that Safe Mode asks before is asked once more with the statements, as a save is; a drop was asked in its
    // own question, which showed them. True only once the change landed on this window's session.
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
            if (!await RowEditDialogs.ConfirmSaveAsync(this, session.Name, statements).ConfigureAwait(true))
            {
                return (CatalogRun.NotRun, 0);
            }
        }

        if (_exporting is not null)
        {
            return (CatalogRun.NotRun, 0);
        }

        // The bar's Cancel stops a change waiting on a lock, and leaving the window stops it too.
        using var running = new CancellationTokenSource();
        _exporting = running;
        ShowExport(InfoBarSeverity.Informational, Strings.Format("CatalogChangeRunning", session.Name), running: true);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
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
                ShowExport(InfoBarSeverity.Informational, Strings.Get("CatalogChangeStopped"), running: false);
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
            _exporting = null;
            if (ExportBar.Severity == InfoBarSeverity.Informational && !ExportBar.IsClosable)
            {
                ExportBar.IsOpen = false;
            }

            CommandsChanged?.Invoke(this, EventArgs.Empty);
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
        ObjectFolders.HasRows(dropped.Kind)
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

    // The objects of each schema a table or definition tab shows or a kept filter or layout names, read again: what the
    // catalog no longer lists loses its tabs, its filter and its layout. A schema that cannot be read changes nothing.
    private async Task DiscardGoneTabsAsync(DatabaseSession session, string? dropped)
    {
        HashSet<ShownObject> gone = [];
        var schemas = ObjectTabs().Select(shown => shown.Schema)
            .Concat(_workbench.TableFilters.SchemasWithFilters(FilterConnection, session.Database))
            .Concat(_workbench.ColumnLayouts.SchemasWithLayouts(FilterConnection, session.Database))
            .Concat(_workbench.HighlightRules.SchemasWithRules(FilterConnection, session.Database))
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

            var present = objects.Select(entry => entry.Name).ToHashSet(StringComparer.Ordinal);
            _workbench.TableFilters.ForgetMissing(FilterConnection, session.Database, schema, present);
            _workbench.ColumnLayouts.ForgetMissing(FilterConnection, session.Database, schema, present);
            _workbench.HighlightRules.ForgetMissing(FilterConnection, session.Database, schema, present);

            // A tab opened from the tree and one restored can spell the default schema apart, so a name with no
            // schema on either side is the same object; a trigger is its table's.
            foreach (var shown in ObjectTabs().Where(shown => shown.Schema == schema))
            {
                if (!objects.Any(entry => entry.Name == shown.Name
                    && (shown.Kind is null || (entry.Kind == shown.Kind && entry.ParentTable == shown.ParentTable))
                    && (entry.Schema is null || schema is null || entry.Schema == schema)))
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

    // What a table or definition tab shows; a table tab's kind is left open, since a table and a view read alike.
    private readonly record struct ShownObject(string? Schema, string Name, ObjectKind? Kind, string? ParentTable);

    private static ShownObject? ShownBy(object? content) => content switch
    {
        TableTabView table => new ShownObject(table.Model.Table.Schema, table.Model.Table.Name, null, null),
        DefinitionTabView definition =>
            new ShownObject(definition.Entry.Schema, definition.Entry.Name, definition.Entry.Kind, definition.Entry.ParentTable),
        _ => null,
    };

    private List<ShownObject> ObjectTabs() =>
        [.. _tabManager.TabItems.Select(item => ShownBy(_tabManager.ContentOf(item))).OfType<ShownObject>()];

    // The object is gone, so its tabs close without asking, and none is kept to reopen.
    private async Task DiscardObjectTabsAsync(Func<ShownObject, bool> shows)
    {
        var items = _tabManager.TabItems
            .Where(item => ShownBy(_tabManager.ContentOf(item)) is { } shown && shows(shown))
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
