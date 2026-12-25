using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The database the workspace is in, and the menu that picks another.
public sealed partial class ObjectSidebar
{
    internal void ShowDatabase()
    {
        if (_session is not { Layout: not DatabaseLayout.OneDatabase } session)
        {
            DatabaseButton.Visibility = Visibility.Collapsed;
            return;
        }

        var current = _database.Current;
        DatabaseButton.Visibility = Visibility.Visible;
        DatabaseButtonText.Text = current ?? Strings.Get("DatabaseNone");
        CutText.SetTip(DatabaseButtonText, current);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(
            DatabaseButton, Strings.Format("DatabaseButtonName", current ?? Strings.Get("DatabaseNone")));
        if (_followed is not null)
        {
            SelectFollowed();
        }
        if (current is null)
        {
            _ = LearnOwnDatabaseAsync(session);
        }
    }

    // A connection saved with no database is in the one the server gives the login, which the listing marks.
    private async Task LearnOwnDatabaseAsync(DatabaseSession session)
    {
        try
        {
            var databases = await session.GetDatabasesAsync().ConfigureAwait(true);
            if (ReferenceEquals(_session, session)
                && databases.FirstOrDefault(database => database.IsDefault) is { } own)
            {
                _database.Learn(own.Name);
                ShowDatabase();
            }
        }
        catch (TableProException)
        {
            // The button still lists the databases when opened, and names none until then.
        }
    }

    private async void OnDatabaseButtonClick(object sender, RoutedEventArgs e) => await ShowDatabaseMenuAsync();

    // Read from the server each time, so a database made or dropped since is there, the user's first, then the engine's.
    internal async Task ShowDatabaseMenuAsync()
    {
        if (_session is not { } session)
        {
            return;
        }

        _listingDatabases?.Cancel();
        using var listing = new CancellationTokenSource();
        _listingDatabases = listing;
        IReadOnlyList<SchemaEntry> databases;
        try
        {
            databases = await session.GetDatabasesAsync(listing.Token).ConfigureAwait(true);
        }
        catch (OperationCanceledException)
        {
            return;
        }
        catch (TableProException exception)
        {
            if (Holds(session))
            {
                _reads.Fail(new ObjectReadFailure(
                    ObjectReadKind.Databases, null, Strings.Error(exception.Error), ShowDatabaseMenuAsync));
            }

            return;
        }
        finally
        {
            if (ReferenceEquals(_listingDatabases, listing))
            {
                _listingDatabases = null;
            }
        }

        if (!ReferenceEquals(_session, session) || !DatabaseButton.IsLoaded)
        {
            return;
        }

        _reads.Succeed(ObjectReadKind.Databases);
        _database.Learn(databases.FirstOrDefault(database => database.IsDefault)?.Name);
        var current = _database.Current;
        var menu = new MenuFlyout();
        foreach (var system in new[] { false, true })
        {
            var group = databases.Where(database => database.IsSystem == system).ToList();
            if (group.Count > 0 && menu.Items.Count > 0)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
            }

            foreach (var database in group)
            {
                var item = new RadioMenuFlyoutItem
                {
                    Text = database.Name,
                    GroupName = "Databases",
                    IsChecked = database.Name == current,
                };
                var name = database.Name;
                item.Click += (_, _) => _commands.PickDatabase(session, name);
                menu.Items.Add(item);
            }
        }

        if (menu.Items.Count == 0)
        {
            menu.Items.Add(new MenuFlyoutItem { Text = Strings.Get("DatabaseNoneListed"), IsEnabled = false });
        }

        AddDatabaseCommands(menu, session, databases);
        menu.ShowAt(DatabaseButton, new FlyoutShowOptions { Placement = FlyoutPlacementMode.BottomEdgeAlignedLeft });
    }

    // New database at the foot of the list, as macOS has it, and a drop of any but the engine's own and this one. A drop
    // that waits is taken back here too, since the tree may have no row for the database.
    private void AddDatabaseCommands(MenuFlyout menu, DatabaseSession session, IReadOnlyList<SchemaEntry> databases)
    {
        var abilities = _commands.Abilities;
        var saving = _commands.IsSavingPending;
        List<PendingObject> waiting = saving
            ? []
            : [.. _pending.Dropped.Where(target => target.Container == PendingContainer.Database)];
        List<SchemaEntry> droppable = abilities.DropDatabase && !saving
            ? [.. databases.Where(database => !database.IsSystem
                && Droppable(session, database.Name)
                && !waiting.Contains(PendingObject.OfDatabase(database.Name)))]
            : [];
        if (!abilities.CreateDatabase && droppable.Count == 0 && waiting.Count == 0)
        {
            return;
        }

        menu.Items.Add(new MenuFlyoutSeparator());
        if (abilities.CreateDatabase)
        {
            menu.Items.Add(ObjectMenuItem(
                abilities.Keyspaces ? "ObjectMenuNewKeyspace" : "ObjectMenuNewDatabase",
                Symbol.Add,
                async () => await _commands.NewDatabaseAsync().ConfigureAwait(true)));
        }

        if (droppable.Count > 0)
        {
            var drop = new MenuFlyoutSubItem
            {
                Text = Strings.Get(abilities.Keyspaces ? "DatabaseMenuDropKeyspace" : "DatabaseMenuDropDatabase"),
                Icon = new SymbolIcon(Symbol.Delete),
            };
            foreach (var database in droppable)
            {
                var name = database.Name;
                var item = new MenuFlyoutItem { Text = name };
                item.Click += async (_, _) => await _commands.DropDatabaseAsync(name).ConfigureAwait(true);
                drop.Items.Add(item);
            }

            menu.Items.Add(drop);
        }

        foreach (var target in waiting)
        {
            menu.Items.Add(CancelDropItem(target));
        }
    }
}
