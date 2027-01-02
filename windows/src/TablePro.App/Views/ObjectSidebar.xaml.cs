using System.Collections.ObjectModel;
using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// One connection's databases, schemas and objects: the tree, the list that takes its place while filtering, the path
// of what is selected and the database button. The workspace says which session it lists and runs what a row asks for.
public sealed partial class ObjectSidebar : UserControl
{
    private readonly ObservableCollection<BreadcrumbItem> _path = [];
    private readonly ObjectReads _reads = new();

    // Schemas a refresh reads again, the next time each one opens.
    private readonly HashSet<string> _stale = [];

    // The rows that are open, whose children a refresh reads again.
    private readonly HashSet<string> _openRows = new(StringComparer.Ordinal);

    // The row that was selected when a refresh began to change the rows, until they have settled.
    private string? _picked;

    // Where the keyboard was in the tree at that time.
    private RowFocus? _focus;

    private IObjectCommands _commands = null!;
    private WorkspaceDatabase _database = null!;
    private PendingCatalogChanges _pending = null!;
    private DatabaseSession? _session;
    private Task<ObjectCatalog>? _everyObject;

    // The core keeps every schema's list apart from those a refresh reads, so after one the filter reads it again.
    private bool _staleCatalog;
    private int _filterGeneration;
    private CancellationTokenSource? _filtering;
    private CancellationTokenSource? _loadingTree;
    private CancellationTokenSource? _listingDatabases;
    private ShownObject? _followed;
    private string? _defaultSchema;

    // The one whose folders are the tree, where there is one schema.
    private string? _onlySchema;

    // Above zero while the tree clears or opens rebuilt rows, whose collapses are not the user's.
    private int _treeRebuilds;

    public ObjectSidebar()
    {
        InitializeComponent();
        ObjectBreadcrumb.ItemsSource = _path;
        ObjectList.ContainerContentChanging += OnObjectContainerChanging;
        _reads.Changed += (_, _) => ShowReads();
        DisplaySettings.FollowKeys(
            this,
            () => ToolTipService.SetToolTip(DatabaseButton, DisplaySettings.Tip(Strings.Get("DatabaseButtonTip"), "openDatabase")));
    }

    public ObservableCollection<ObjectNode> Objects { get; } = [];

    // With one schema the tree shows its folders with no row of its own.
    internal bool SingleSchema { get; private set; }

    internal void Attach(IObjectCommands commands, WorkspaceDatabase database, PendingCatalogChanges pending)
    {
        _commands = commands;
        _database = database;
        _pending = pending;
    }

    internal void SetSession(DatabaseSession session)
    {
        _session = session;
        ForgetCatalog();
        _staleCatalog = false;
        ShowDatabase();
    }

    // Called before the workspace lets go of the pending changes, since their marks read the session.
    internal void EndSession()
    {
        _session = null;
        _loadingTree?.Cancel();
        _loadingTree = null;
        _filtering?.Cancel();
        _filtering = null;
        _listingDatabases?.Cancel();
        _listingDatabases = null;
        _followed = null;
        _picked = null;
        _focus = null;
        ClearRows(Objects);
        _reads.Reset();
        ObjectFilter.Text = string.Empty;
        ShowTree();
        _path.Clear();
        ForgetCatalog();
    }

    internal async Task LoadAsync() => await LoadTreeAsync().ConfigureAwait(true);

    internal async Task RefreshAsync()
    {
        ForgetCatalog();
        _staleCatalog = true;
        // The list was read from the catalog the refresh dropped; a load another took over leaves the list to that one.
        if (await LoadTreeAsync(refresh: true).ConfigureAwait(true) && ObjectFilter.Text.Length > 0)
        {
            // Not waited for: whoever asked for the refresh needs the tree, and this can read every schema.
            _ = FilterAsync(ObjectFilter.Text);
        }
    }

    internal bool FocusFilter() => ObjectFilter.Focus(FocusState.Keyboard);

    // The row picked, else the first; the filter while neither is there to focus.
    internal void FocusRows()
    {
        DependencyObject? row = null;
        if (ObjectList.Visibility == Visibility.Visible)
        {
            row = ObjectList.ContainerFromIndex(Math.Max(0, ObjectList.SelectedIndex));
        }
        else if ((ObjectTree.SelectedItem ?? Objects.FirstOrDefault()) is { } item)
        {
            row = ObjectTree.ContainerFromItem(item);
        }

        if (row is not Control control || !control.Focus(FocusState.Keyboard))
        {
            FocusFilter();
        }
    }

    internal void ShowPendingMarks()
    {
        MarkPending(Objects);
        if (ObjectList.ItemsSource is IEnumerable<ObjectNode> listed)
        {
            foreach (var node in listed)
            {
                MarkPending(node);

                // The list names a row's container once, when it is made (OnObjectContainerChanging).
                if (ObjectList.ContainerFromItem(node) is DependencyObject container)
                {
                    AutomationProperties.SetName(container, node.AccessibleName);
                }
            }
        }
    }

    // A read can outlast the workspace's session: a disconnect replaces it, and the last holder disposes it.
    private bool Holds(DatabaseSession session) => ReferenceEquals(_session, session);

    private async Task<bool> LoadTreeAsync(bool refresh = false)
    {
        var session = _session;
        if (session is null)
        {
            return false;
        }

        // Each load clears the tree before it adds, so a refresh pressed again ends the load still running.
        _loadingTree?.Cancel();
        using var loading = new CancellationTokenSource();
        _loadingTree = loading;
        using var read = _reads.Begin();
        try
        {
            // A refresh reads the schemas again too, so one made or dropped in the editor shows.
            var schemas = refresh
                ? await session.RefreshSchemasAsync(loading.Token).ConfigureAwait(true)
                : await session.GetSchemasAsync(loading.Token).ConfigureAwait(true);
            loading.Token.ThrowIfCancellationRequested();
            var shown = schemas.Where(schema => !schema.IsSystem).ToList();
            if (shown.Count == 0)
            {
                shown = [.. schemas];
            }

            if (refresh)
            {
                await RefreshRowsAsync(session, shown, loading.Token).ConfigureAwait(true);
                return true;
            }

            _openRows.Clear();
            _picked = null;
            _focus = null;
            ObjectTree.SelectedItem = null;

            _defaultSchema = shown.FirstOrDefault(schema => schema.IsDefault)?.Name;
            ClearRows(Objects);
            SingleSchema = shown.Count <= 1;
            _onlySchema = SingleSchema ? shown.FirstOrDefault()?.Name : null;
            // A filter typed while the schemas were read may have read the other scope.
            ForgetCatalog();
            if (SingleSchema)
            {
                var objects = await session.GetObjectsAsync(ObjectScope.DefaultSchema, loading.Token).ConfigureAwait(true);
                // The core may answer after the cancel, and its answer then is the replaced load's.
                loading.Token.ThrowIfCancellationRequested();
                // The filter reads the same list where there is one schema.
                _staleCatalog = false;
                var folders = await GroupAsync(objects).ConfigureAwait(true);
                loading.Token.ThrowIfCancellationRequested();
                AddFolders(Objects, shown.FirstOrDefault()?.Name, folders);
                foreach (var folder in Objects.Where(node => node.Folder?.Kind == FolderKind.Tables))
                {
                    RealizeFolder(folder);
                    folder.StartsExpanded = true;
                }

                OpenRows(Objects);
                SelectFollowed();
                _reads.TreeRead(isEmpty: Objects.Count == 0);
                return true;
            }

            // The default schema opens, and its objects load when it does.
            foreach (var schema in shown.OrderByDescending(schema => schema.IsDefault))
            {
                var node = SchemaNode(schema.Name);
                node.StartsExpanded = schema.IsDefault;
                Objects.Add(MarkPending(node));
            }

            // Before the rows open, whose own reads can fail.
            _reads.TreeRead(isEmpty: false);
            OpenRows(Objects);
            SelectFollowed();
            return true;
        }
        catch (Exception exception) when (loading.IsCancellationRequested
            && exception is OperationCanceledException or TableProException)
        {
            // A newer load, or the session closing, took over the tree.
        }
        catch (TableProException exception)
        {
            _reads.Fail(new ObjectReadFailure(
                ObjectReadKind.Tree, null, Strings.Error(exception.Error), refresh ? RefreshAsync : LoadAsync));
        }
        finally
        {
            if (ReferenceEquals(_loadingTree, loading))
            {
                _loadingTree = null;
            }
        }

        return false;
    }

    // A bound TreeViewItem.IsExpanded is overwritten when the row joins the tree, so a row opens once it has loaded.
    private void OnObjectRowLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is TreeViewItem row && ObjectTree.ItemFromContainer(row) is ObjectNode { StartsExpanded: true } node)
        {
            node.StartsExpanded = false;
            row.IsExpanded = true;
        }
    }

    // A new row can get the container an old row had, which raises no Loaded again, so the rows open here.
    // The tree sets each new row's state in a later pass, which can fold a row opened here, as HomeView.Rebuild finds,
    // so two more passes open the rows again.
    private void OpenRows(IEnumerable<ObjectNode> nodes)
    {
        // A row has its container once the row above it is open, so each level opens in turn.
        List<List<ObjectNode>> opening = [];
        for (var level = nodes.Where(node => node.StartsExpanded).ToList();
            level.Count > 0;
            level = [.. level.SelectMany(node => node.Children).Where(node => node.StartsExpanded)])
        {
            opening.Add(level);
        }

        if (opening.Count == 0)
        {
            return;
        }

        _treeRebuilds++;
        Open(opening);
        Settle(2);

        void Settle(int passes)
        {
            var queued = DispatcherQueue.TryEnqueueUi(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                Open(opening);
                if (passes > 1)
                {
                    Settle(passes - 1);
                }
                else
                {
                    _treeRebuilds--;
                    SettleRows();
                }
            });
            if (!queued)
            {
                _treeRebuilds--;
            }
        }
    }

    // A row with no container yet keeps StartsExpanded, and OnObjectRowLoaded opens it.
    private void Open(List<List<ObjectNode>> levels)
    {
        foreach (var level in levels)
        {
            ObjectTree.UpdateLayout();
            foreach (var node in level)
            {
                if (ObjectTree.ContainerFromItem(node) is TreeViewItem row)
                {
                    node.StartsExpanded = false;
                    row.IsExpanded = true;
                }
            }
        }
    }

    // The tree makes the rows after it says one is opening.
    private void OpenRowsSoon(ObjectNode opened)
    {
        if (opened.Children.Any(node => node.StartsExpanded))
        {
            DispatcherQueue.TryEnqueueUi(() => OpenRows(opened.Children));
        }
    }

    // Rows leaving the tree are not closed by the user, so they stay in _openRows.
    private void ClearRows(ObservableCollection<ObjectNode> rows)
    {
        _treeRebuilds++;
        try
        {
            rows.Clear();
        }
        finally
        {
            _treeRebuilds--;
        }
    }

    private void OnTreeCollapsed(TreeView sender, TreeViewCollapsedEventArgs args)
    {
        if (_treeRebuilds == 0 && args.Item is ObjectNode node)
        {
            _openRows.Remove(node.RowKey);
        }
    }

    private async Task RealizeSchemaAsync(ObjectNode node)
    {
        if (_session is not { } session || node.Schema is not { } schema)
        {
            return;
        }

        node.HasUnrealizedChildren = false;
        var scope = ObjectScope.Schema(schema);
        var stale = _stale.Remove(schema);
        using var read = _reads.Begin();
        IReadOnlyList<ObjectEntry> objects;
        try
        {
            objects = stale
                ? await session.RefreshObjectsAsync(scope).ConfigureAwait(true)
                : await session.GetObjectsAsync(scope).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            // A refresh since then reads the schema on a row of its own.
            if (Holds(session) && Objects.Contains(node))
            {
                if (stale)
                {
                    _stale.Add(schema);
                }

                node.HasUnrealizedChildren = true;
                _reads.Fail(new ObjectReadFailure(
                    ObjectReadKind.Schema, schema, Strings.Error(exception.Error), () => RetrySchemaAsync(node)));
            }

            return;
        }

        var folders = await GroupAsync(objects).ConfigureAwait(true);
        ClearRows(node.Children);
        AddFolders(node.Children, schema, folders);
        foreach (var folder in node.Children.Where(folder => _openRows.Contains(folder.RowKey)))
        {
            RealizeFolder(folder);
            folder.StartsExpanded = true;
        }

        OpenRows(node.Children);
        SelectFollowedIn(node);
        if (Objects.Contains(node))
        {
            _reads.Succeed(ObjectReadKind.Schema, schema);
        }
    }

    // A row closed since the read failed opens, which reads it; one still open is read under it.
    private async Task RetrySchemaAsync(ObjectNode node)
    {
        if (!node.HasUnrealizedChildren)
        {
            return;
        }

        if (ObjectTree.ContainerFromItem(node) is TreeViewItem { IsExpanded: false } closed)
        {
            closed.IsExpanded = true;
            return;
        }

        await RealizeSchemaAsync(node).ConfigureAwait(true);
    }

    // A schema can hold tens of thousands of objects, and a culture-aware sort of them would stall the UI thread.
    private static Task<IReadOnlyList<ObjectFolder>> GroupAsync(IReadOnlyList<ObjectEntry> objects)
    {
        var culture = CultureInfo.CurrentCulture;
        return Task.Run(() => ObjectFolders.Group(objects, culture));
    }

    private static void AddFolders(ObservableCollection<ObjectNode> target, string? schema, IReadOnlyList<ObjectFolder> folders)
    {
        foreach (var folder in folders)
        {
            target.Add(FolderNode(schema, folder));
        }
    }

    private static ObjectNode FolderNode(string? schema, ObjectFolder folder) =>
        new(ObjectNodeKind.Folder, Strings.Get("Folder_" + folder.Kind))
        {
            Icon = Symbol.Folder,
            Detail = folder.Objects.Count.ToString(CultureInfo.CurrentCulture),
            Schema = schema,
            Folder = folder,
            HasUnrealizedChildren = folder.Objects.Count > 0,
        };

    private static ObjectNode SchemaNode(string name) =>
        new(ObjectNodeKind.Schema, name) { Icon = Symbol.Folder, Schema = name, HasUnrealizedChildren = true };

    // TreeView realizes a container per item, so a folder holds its first page; the rest is a list away.
    private void RealizeFolder(ObjectNode node)
    {
        if (node.Folder is not { } folder || !node.HasUnrealizedChildren)
        {
            return;
        }

        node.HasUnrealizedChildren = false;
        foreach (var entry in folder.Objects.Take(ObjectFolders.PageSize))
        {
            var row = MarkPending(EntryNode(entry, showSchema: false));
            row.StartsExpanded = _openRows.Contains(row.RowKey);
            node.Children.Add(row);
        }

        if (folder.Objects.Count > ObjectFolders.PageSize)
        {
            node.Children.Add(new ObjectNode(
                ObjectNodeKind.ShowAll,
                Strings.Format("ShowAllObjects", folder.Objects.Count))
            {
                Icon = Symbol.More,
                Folder = folder,
                Schema = node.Schema,
            });
            node.Children.Add(new ObjectNode(ObjectNodeKind.FilterHint, Strings.Get("TypeToFilter"))
            {
                Icon = Symbol.Find,
            });
        }
    }

    // A row that has columns opens into its columns, indexes and foreign keys (ObjectSidebar.Structure).
    private static ObjectNode EntryNode(ObjectEntry entry, bool showSchema) =>
        new(ObjectNodeKind.Item, entry.Name)
        {
            Entry = entry,
            Schema = entry.Schema,
            Detail = showSchema ? entry.Schema ?? string.Empty : string.Empty,
            Icon = ObjectNode.IconOf(entry.Kind),
            HasUnrealizedChildren = HasStructure(entry),
        };

    private async void OnTreeExpanding(TreeView sender, TreeViewExpandingEventArgs args)
    {
        if (args.Item is not ObjectNode node)
        {
            return;
        }

        _openRows.Add(node.RowKey);

        if (!node.HasUnrealizedChildren)
        {
            SelectFollowedSoon(node);
            return;
        }

        if (node.Kind == ObjectNodeKind.Schema)
        {
            await RealizeSchemaAsync(node).ConfigureAwait(true);
        }
        else if (node.Kind == ObjectNodeKind.Item)
        {
            await RealizeStructureAsync(node).ConfigureAwait(true);
        }
        else
        {
            RealizeFolder(node);
            OpenRowsSoon(node);
            SelectFollowedSoon(node);
        }
    }

    private void OnTreeItemInvoked(TreeView sender, TreeViewItemInvokedEventArgs args)
    {
        if (args.InvokedItem is not ObjectNode node)
        {
            return;
        }

        _picked = null;
        switch (node.Kind)
        {
            // A table's row opens it; only its chevron opens the columns under it.
            case ObjectNodeKind.Item:
                args.Handled = true;
                if (Open(node))
                {
                    // The path is the tab's now, which can be of another session's object.
                    return;
                }

                break;
            case ObjectNodeKind.ShowAll when node.Folder is { } folder:
                ShowList(
                    [.. folder.Objects.Select(entry => EntryNode(entry, showSchema: false))],
                    Strings.Format("FolderListHeader", Strings.Get("Folder_" + folder.Kind), folder.Objects.Count));
                break;
            case ObjectNodeKind.Column or ObjectNodeKind.Index or ObjectNodeKind.ForeignKey when node.Owner is { } owner:
                args.Handled = true;
                _commands.ShowStructure(owner);
                break;
            case ObjectNodeKind.FilterHint:
                FocusFilter();
                break;
            default:
                // The user went elsewhere in the tree, so a later read does not take them back.
                _followed = null;
                break;
        }

        ShowPath(PathOf(node));
    }

    // A list item's name comes from its container, not from the template inside it.
    private static void OnObjectContainerChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (args.Item is ObjectNode node)
        {
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(args.ItemContainer, node.AccessibleName);
        }
    }

    private void OnObjectListClick(object sender, ItemClickEventArgs args)
    {
        if (args.ClickedItem is ObjectNode node)
        {
            Open(node);
        }
    }

    private bool Open(ObjectNode node) => node.Entry is { } entry && _commands.Open(entry);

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
        node.Pending = node switch
        {
            { Kind: ObjectNodeKind.Item, Entry: { } entry } => _pending.StateOf(PendingObject.Of(entry)),
            { Kind: ObjectNodeKind.Schema, Schema: { } schema } => _pending.StateOf(ContainerOf(schema)),
            _ => PendingObjectChange.None,
        };
        return node;
    }

    // A schema row is a database where the server's databases are its schemas.
    private PendingObject ContainerOf(string schema) => _session is { Layout: DatabaseLayout.AsSchemas }
        ? PendingObject.OfDatabase(schema)
        : PendingObject.OfSchema(schema);
}
