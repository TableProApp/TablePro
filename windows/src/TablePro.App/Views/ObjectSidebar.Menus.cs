using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The menus of the pane's rows, built when asked for with what the engine offers on each.
public sealed partial class ObjectSidebar
{
    private void OnObjectRowContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (sender is not TreeViewItem row)
        {
            return;
        }

        switch (ObjectTree.ItemFromContainer(row))
        {
            case ObjectNode { Entry: { } entry }:
                args.Handled = true;
                ShowObjectMenu(row, entry, args);
                break;
            case ObjectNode { Kind: ObjectNodeKind.Schema, Schema: { } schema }:
                args.Handled = true;
                ShowSchemaMenu(row, schema, args, copyName: true);
                break;
            case ObjectNode { Kind: ObjectNodeKind.Column or ObjectNodeKind.Index or ObjectNodeKind.ForeignKey, Owner: { } owner } part:
                args.Handled = true;
                ShowStructureMenu(row, owner, part, args);
                break;

            // With one schema the tree shows its folders with no row of its own, so they carry its commands.
            case ObjectNode { Kind: ObjectNodeKind.Folder, Schema: { } schema } when SingleSchema:
                args.Handled = true;
                ShowSchemaMenu(row, schema, args, copyName: false);
                break;
            default:
                break;
        }
    }

    // A key asks from the focused row, which is the list item around the template, so the list takes the event.
    private void OnObjectListContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (ListItemAt(args.OriginalSource) is { } row
            && ObjectList.ItemFromContainer(row) is ObjectNode { Entry: { } entry })
        {
            args.Handled = true;
            ShowObjectMenu(row, entry, args);
        }
    }

    private static ListViewItem? ListItemAt(object? source)
    {
        var element = source as DependencyObject;
        while (element is not null and not ListViewItem)
        {
            element = VisualTreeHelper.GetParent(element);
        }

        return element as ListViewItem;
    }

    // Built when asked for, as the tab menu is, with the macOS sidebar's commands for the object's kind.
    private void ShowObjectMenu(FrameworkElement row, ObjectEntry entry, ContextRequestedEventArgs args)
    {
        var menu = new MenuFlyout();
        if (ObjectFolders.HasRows(entry.Kind))
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuOpen", Symbol.OpenFile, () => _commands.Open(entry)));
            menu.Items.Add(ObjectMenuItem(
                "ObjectMenuOpenInNewTab", Symbol.NewWindow, () => _commands.OpenInNewTab(entry)));
            menu.Items.Add(ObjectMenuItem(
                "ObjectMenuShowStructure", Symbol.List, () => _commands.ShowStructure(entry)));
            menu.Items.Add(ObjectMenuItem("ObjectMenuShowDdl", Symbol.Preview, () => _commands.ShowDdl(entry)));
            if (entry.Kind is ObjectKind.Table or ObjectKind.PartitionedTable)
            {
                menu.Items.Add(ObjectMenuItem("ObjectMenuImportCsv", Symbol.Import, async () => await _commands.ImportCsvAsync(entry).ConfigureAwait(true)));
                if (_commands.Abilities.CreateTable)
                {
                    menu.Items.Add(ObjectMenuItem("ObjectMenuNewTable", Symbol.Add, () => _commands.NewTable(entry.Schema)));
                    menu.Items.Add(ObjectMenuItem("ObjectMenuImportCsvNewTable", Symbol.Import, async () => await _commands.ImportCsvNewTableAsync(entry.Schema).ConfigureAwait(true)));
                }
            }

            menu.Items.Add(new MenuFlyoutSeparator());
        }
        else if (ObjectFolders.HasDefinition(entry.Kind))
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuShowDdl", Symbol.Preview, () => _commands.Open(entry)));
            menu.Items.Add(new MenuFlyoutSeparator());
        }
        else if (entry.Kind == ObjectKind.Key)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuOpen", Symbol.OpenFile, () => _commands.Open(entry)));
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        menu.Items.Add(ObjectMenuItem("ObjectMenuCopyName", Symbol.Copy, () => AppClipboard.Copy(entry.Name, row)));
        AddChangeItems(menu, entry);
        AddMaintenanceItems(menu, entry);
        ShowMenu(menu, row, args);
    }

    // A schema row is a database where the server's databases are its schemas, as MySQL's are.
    private void ShowSchemaMenu(FrameworkElement row, string schema, ContextRequestedEventArgs args, bool copyName)
    {
        var menu = new MenuFlyout();
        var abilities = _commands.Abilities;
        if (abilities.CreateTable)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuNewTable", Symbol.Add, () => _commands.NewTable(schema)));
            menu.Items.Add(ObjectMenuItem("ObjectMenuImportCsvNewTable", Symbol.Import, async () => await _commands.ImportCsvNewTableAsync(schema).ConfigureAwait(true)));
        }

        if (_session is { Layout: DatabaseLayout.AsSchemas } session)
        {
            if (abilities.CreateDatabase)
            {
                menu.Items.Add(ObjectMenuItem(
                    abilities.Keyspaces ? "ObjectMenuNewKeyspace" : "ObjectMenuNewDatabase",
                    Symbol.Add,
                    async () => await _commands.NewDatabaseAsync().ConfigureAwait(true)));
            }

            AddContainerDrop(
                menu,
                ContainerOf(schema),
                abilities.DropDatabase && Droppable(session, schema),
                abilities.Keyspaces ? "ObjectMenuDropKeyspace" : "ObjectMenuDropDatabase",
                async () => await _commands.DropDatabaseAsync(schema).ConfigureAwait(true));
        }
        else if (_session is { } other)
        {
            if (abilities.CreateSchema)
            {
                menu.Items.Add(ObjectMenuItem("ObjectMenuNewSchema", Symbol.Add, async () => await _commands.NewSchemaAsync().ConfigureAwait(true)));
            }

            AddContainerDrop(
                menu,
                ContainerOf(schema),
                abilities.DropSchema && !other.ProtectsSchema(schema),
                "ObjectMenuDropSchema",
                async () => await _commands.DropSchemaAsync(schema).ConfigureAwait(true));
        }

        menu.Items.Add(ObjectMenuItem("ObjectMenuERDiagram", Symbol.PreviewLink, () => _commands.OpenDiagram(schema)));
        AddTransferItems(menu, schema, schemaRow: copyName);
        if (copyName)
        {
            if (menu.Items.Count > 0)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
            }

            menu.Items.Add(ObjectMenuItem("ObjectMenuCopyName", Symbol.Copy, () => AppClipboard.Copy(schema, row)));
        }

        if (menu.Items.Count > 0)
        {
            ShowMenu(menu, row, args);
        }
    }

    // What the menu offers to change on the object, and to take back once it waits for Save.
    private void AddChangeItems(MenuFlyout menu, ObjectEntry entry)
    {
        if (_commands.IsSavingPending)
        {
            return;
        }

        var target = PendingObject.Of(entry);
        var state = _pending.StateOf(target);
        var truncate = _commands.CanTruncate(entry);
        var drop = _commands.CanDrop(entry);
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
            menu.Items.Add(ObjectMenuItem("ObjectMenuTruncate", Symbol.Clear, async () => await _commands.TruncateAsync(entry).ConfigureAwait(true)));
        }

        if (state == PendingObjectChange.Drop)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuCancelDrop", Symbol.Undo, () => _pending.Unstage(target)));
        }
        else if (drop)
        {
            menu.Items.Add(ObjectMenuItem("ObjectMenuDrop", Symbol.Delete, async () => await _commands.DropAsync(entry).ConfigureAwait(true)));
        }
    }

    // A schema's or database's drop, or taking it back once it waits; neither while Save runs.
    private void AddContainerDrop(MenuFlyout menu, PendingObject target, bool offered, string text, Action drop)
    {
        if (_commands.IsSavingPending)
        {
            return;
        }

        if (_pending.StateOf(target) == PendingObjectChange.Drop)
        {
            menu.Items.Add(CancelDropItem(target));
        }
        else if (offered)
        {
            menu.Items.Add(NamedMenuItem(text, target.Name, drop));
        }
    }

    // Named, since the menu can be a folder's or the database button's rather than the schema's own row.
    private MenuFlyoutItem CancelDropItem(PendingObject target)
    {
        var item = new MenuFlyoutItem
        {
            Text = Strings.Format("ObjectMenuCancelDropNamed", target.Name),
            Icon = new SymbolIcon(Symbol.Undo),
        };
        item.Click += (_, _) => _pending.Unstage(target);
        return item;
    }

    // An operation that names an object is offered on the kinds it names; one for the whole database is offered from
    // any row, which is how SQLite's whole-file vacuum is reached.
    private static bool AppliesTo(MaintenanceOpInfo info, ObjectEntry entry) =>
        info.Scope switch
        {
            MaintenanceScope.Database => true,
            _ => info.AppliesTo.Contains(entry.Kind),
        };

    private void AddMaintenanceItems(MenuFlyout menu, ObjectEntry entry)
    {
        if (_session is not { IsReadOnly: false } session || _commands.IsBusy)
        {
            return;
        }

        IReadOnlyList<MaintenanceOpInfo> offered;
        try
        {
            offered = session.MaintenanceOperations();
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the menu was asked for.
            return;
        }

        List<MenuFlyoutItem> items = [];
        foreach (var info in offered.Where(info => AppliesTo(info, entry)))
        {
            items.Add(ObjectMenuItem(
                MaintenanceDialogs.MenuKey(info.Operation),
                Symbol.Refresh,
                async () => await _commands.MaintainAsync(entry, info).ConfigureAwait(true)));
        }

        if (items.Count == 0)
        {
            return;
        }

        if (menu.Items.Count > 0)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        var submenu = new MenuFlyoutSubItem { Text = Strings.Get("ObjectMenuMaintenance") };
        foreach (var item in items)
        {
            submenu.Items.Add(item);
        }

        menu.Items.Add(submenu);
    }

    // A database row exports and imports that database; a schema row exports its schema. A file connection's lone
    // schema imports too, since its folders are the whole database.
    private void AddTransferItems(MenuFlyout menu, string schema, bool schemaRow)
    {
        if (_session is not { } session)
        {
            return;
        }

        var transfer = _commands.Transfer;
        var asDatabase = session.Layout == DatabaseLayout.AsSchemas;
        List<MenuFlyoutItem> items = [];
        if (transfer.Dumps)
        {
            var picked = !asDatabase && schemaRow && session.Layout == DatabaseLayout.WithSchemas ? schema : null;
            items.Add(ObjectMenuItem(
                "ObjectMenuExportDatabase",
                Symbol.Download,
                async () => await _commands.ExportDatabaseAsync(picked, asDatabase ? schema : null).ConfigureAwait(true)));
        }

        if (transfer.Imports && (asDatabase || session.Layout == DatabaseLayout.OneDatabase))
        {
            items.Add(ObjectMenuItem(
                "ObjectMenuImportSqlFile",
                Symbol.Import,
                async () => await _commands.ImportSqlFileAsync(asDatabase ? schema : null).ConfigureAwait(true)));
        }

        if (session.Layout == DatabaseLayout.OneDatabase)
        {
            if (_commands.CanBackUpDatabase)
            {
                items.Add(ObjectMenuItem(
                    "ObjectMenuBackUpDatabase",
                    Symbol.Save,
                    async () => await _commands.BackUpDatabaseAsync().ConfigureAwait(true)));
            }

            if (_commands.CanRestoreDatabase)
            {
                items.Add(ObjectMenuItem(
                    "ObjectMenuRestoreDatabase",
                    Symbol.OpenFile,
                    async () => await _commands.RestoreDatabaseAsync().ConfigureAwait(true)));
            }
        }

        if (items.Count > 0 && menu.Items.Count > 0)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        foreach (var item in items)
        {
            menu.Items.Add(item);
        }
    }

    // Never the engine's own, nor the one this window is in, as macOS offers a drop.
    private bool Droppable(DatabaseSession session, string database) =>
        !session.ProtectsDatabase(database) && !_database.Uses(database);

    private static void ShowMenu(MenuFlyout menu, FrameworkElement row, ContextRequestedEventArgs args)
    {
        if (args.TryGetPosition(row, out var point))
        {
            menu.ShowAt(row, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(row);
        }
    }

    private static MenuFlyoutItem NamedMenuItem(string text, string name, Action invoke)
    {
        var item = new MenuFlyoutItem { Text = Strings.Format(text, name), Icon = new SymbolIcon(Symbol.Delete) };
        item.Click += (_, _) => invoke();
        return item;
    }

    private static MenuFlyoutItem ObjectMenuItem(string text, Symbol icon, Action invoke)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text), Icon = new SymbolIcon(icon) };
        item.Click += (_, _) => invoke();
        return item;
    }
}
