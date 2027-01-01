using System.Collections.ObjectModel;
using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// One saved connection's queries in their folders, and each team's; the core keeps them, and the tree is read again
// after each change.
public sealed partial class SavedQueriesPane : UserControl
{
    private readonly SavedQueries? _store;
    private readonly Workbench? _workbench;
    private readonly Guid _connectionId;
    private readonly Func<string> _connectionName;

    // Folders the user opened and sections they folded, by row id, kept across the rebuild each change makes.
    private readonly HashSet<string> _expanded = new(StringComparer.Ordinal);
    private readonly HashSet<string> _folded = new(StringComparer.Ordinal);
    private IReadOnlyList<QueryRow> _rows = [];
    private SavedQueryList _list = new([], []);
    private Guid? _reveal;
    private int _reading;
    private int _rebuild;

    // What the tree gets back once its rows settled, null when nothing waits.
    private QueryTreeState? _restoring;

    // Clearing the rows reports them collapsed, which is not the user's doing.
    private bool _rebuilding;

    // Null store: the saved queries' database could not open, so nothing is kept or shown. Null workbench: no Team
    // Library section.
    internal SavedQueriesPane(SavedQueries? store, Guid connectionId, Func<string> connectionName, Workbench? workbench)
    {
        InitializeComponent();
        _store = store;
        _workbench = workbench;
        _connectionId = connectionId;
        _connectionName = connectionName;
        NameCommands();
        FollowTeamLibrary();
        KeyDown += OnPaneKeyDown;
        if (store is null)
        {
            NewFolderButton.IsEnabled = false;
            ShowFailure(Strings.Get("SavedQueriesUnavailableTitle"), Strings.Get("SavedQueriesUnavailableMessage"), closable: false);
        }
    }

    // Insert in editor, the primary action: the workspace puts the text in the shown query tab, or a new one.
    public event EventHandler<string>? InsertRequested;

    public event EventHandler<string>? OpenRequested;

    // A team's query opens in the tab that edits it, or in the one that already does.
    public event EventHandler<TeamQuery>? TeamQueryRequested;

    public event EventHandler? CloseRequested;

    public ObservableCollection<SavedQueryItem> Items { get; } = [];

    public Task RefreshAsync() => RefreshAsync(keepsFailure: false);

    // KeepsFailure: a read nobody asked for leaves what the last command said.
    private async Task RefreshAsync(bool keepsFailure)
    {
        if (_store is not { } store)
        {
            return;
        }

        var reading = ++_reading;
        SavedQueryList list;
        try
        {
            list = await store.GetAsync(_connectionId).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            if (reading == _reading)
            {
                ShowFailure(Strings.Get("SavedQueriesReadFailedTitle"), Strings.Error(exception.Error), closable: false);
            }

            return;
        }

        if (reading != _reading)
        {
            return;
        }

        if (!keepsFailure || !FailureBar.IsClosable)
        {
            HideFailure();
        }

        _list = list;
        ShowRows();
    }

    // After a save from elsewhere: the folder it went into opens.
    internal Task RevealAsync(SavedQueryPlace place)
    {
        ArgumentNullException.ThrowIfNull(place);
        _reveal = place.FolderId;
        return RefreshAsync();
    }

    // A pane shown for the first time joins the tree only on the next layout, and an unloaded row takes no focus.
    public void FocusTree()
    {
        if (!IsLoaded)
        {
            void OnLoaded(object sender, RoutedEventArgs e)
            {
                Loaded -= OnLoaded;
                FocusTree();
            }

            Loaded += OnLoaded;
            return;
        }

        var item = QueryTree.SelectedItem ?? Items.FirstOrDefault();
        if (item is null
            || QueryTree.ContainerFromItem(item) is not TreeViewItem row
            || !row.Focus(FocusState.Programmatic))
        {
            NewFolderButton.Focus(FocusState.Programmatic);
        }
    }

    private void ShowRows()
    {
        if (_reveal is { } folder)
        {
            _expanded.UnionWith(SavedQueryTree.FolderAndAncestors(folder, _list).Select(id =>
                new QueryRow(QueryPlace.MyQueries, QueryRowKind.Folder, id.ToString(), string.Empty).RowId));
            _reveal = null;
        }

        var library = ShownLibrary;
        var teams = library?.Teams ?? [];
        var inVaults = library?.HasVaults == true;
        var rows = QueryLibraryTree.Build(_list, teams, library?.Moves ?? QueryMoveList.Empty);
        ShowMoveCommands(teams.Count > 0);
        EmptyText.Visibility = rows.Count == 0 && _store is not null ? Visibility.Visible : Visibility.Collapsed;
        if (Items.Count > 0 && QueryRow.Same(rows, _rows))
        {
            ApplyExpansion(Items);
            return;
        }

        _restoring = new QueryTreeState(
            (QueryTree.SelectedItem as SavedQueryItem)?.Row.RowId,
            Selecting ? Picked().Select(row => row.RowId).ToHashSet(StringComparer.Ordinal) : [],
            Focus: null).Over(_restoring);
        _rows = rows;
        var rebuild = ++_rebuild;
        _rebuilding = true;
        if (RowList.Merge(QueryTree, Items, [.. rows.Select(row => ToItem(row, teams.Count, inVaults))], NewFolderButton) is { } focus)
        {
            _restoring = _restoring with { Focus = focus.Over(_restoring.Focus) };
        }

        ApplyExpansion(Items);
        Settle(rebuild, passes: 2, Restore);
    }

    // What was picked stays picked, and the keyboard follows a row that moved to another folder.
    private void Restore()
    {
        if (_restoring is not { } state)
        {
            return;
        }

        _restoring = null;
        if (Selecting)
        {
            // From the leaves up, since checking a folder checks what is in it.
            foreach (var node in Nodes(QueryTree.RootNodes))
            {
                if (node.Children.Count > 0 || node.Content is not SavedQueryItem item)
                {
                    continue;
                }

                var picked = state.Checked.Contains(item.Row.RowId);
                if (picked && !QueryTree.SelectedNodes.Contains(node))
                {
                    QueryTree.SelectedNodes.Add(node);
                }
                else if (!picked)
                {
                    // A query that came into a checked folder.
                    QueryTree.SelectedNodes.Remove(node);
                }
            }
        }
        else if (state.Selected is { } selected && QueryTree.SelectedItem is null
            && Item(selected) is { } same)
        {
            QueryTree.SelectedItem = same;
        }

        if (RowList.FocusedRow(QueryTree) is { } row && RowList.FocusedKey<SavedQueryItem>(QueryTree) is { } on
            && Item(state.Focus?.Target(on, state.Selected, id => Item(id) is not null)) is { } wanted)
        {
            RowList.Focus(QueryTree, wanted, row.FocusState);
        }
    }

    private static IEnumerable<TreeViewNode> Nodes(IEnumerable<TreeViewNode> nodes) =>
        nodes.SelectMany(node => Nodes(node.Children).Prepend(node));

    private SavedQueryItem? Item(string? id) =>
        id is null ? null : Flatten(Items).FirstOrDefault(item => item.Row.RowId == id);

    private static IEnumerable<SavedQueryItem> Flatten(IEnumerable<SavedQueryItem> items) =>
        items.SelectMany(item => Flatten(item.Children).Prepend(item));

    // The tree sets each new row's state in a later pass, which can fold a row opened here (seen on Arm64).
    private void Settle(int rebuild, int passes, Action settled)
    {
        DispatcherQueue.TryEnqueueUi(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (rebuild != _rebuild)
            {
                return;
            }

            ApplyExpansion(Items);
            if (passes > 1)
            {
                Settle(rebuild, passes - 1, settled);
            }
            else
            {
                _rebuilding = false;
                settled();
            }
        });
    }

    private static SavedQueryItem ToItem(QueryRow row, int teams, bool inVaults)
    {
        var item = new SavedQueryItem(row, onlyTeam: teams == 1 && !inVaults, inVaults);
        foreach (var child in row.Children)
        {
            item.Children.Add(ToItem(child, teams, inVaults));
        }

        return item;
    }

    // A bound IsExpanded is overwritten as the row joins the tree, and a row's children get containers only once open.
    private void ApplyExpansion(IEnumerable<SavedQueryItem> items)
    {
        QueryTree.UpdateLayout();
        var opened = new List<SavedQueryItem>();
        foreach (var item in items.Where(IsOpen))
        {
            if (QueryTree.ContainerFromItem(item) is TreeViewItem row)
            {
                row.IsExpanded = true;
                opened.Add(item);
            }
        }

        if (opened.Count > 0)
        {
            ApplyExpansion(opened.SelectMany(item => item.Children));
        }
    }

    private bool IsOpen(SavedQueryItem item) => item.Children.Count > 0 && item.Row.Kind switch
    {
        QueryRowKind.Section => !_folded.Contains(item.Row.RowId),
        QueryRowKind.Folder => _expanded.Contains(item.Row.RowId),
        _ => false,
    };

    private void OnRowLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is TreeViewItem row && QueryTree.ItemFromContainer(row) is SavedQueryItem item && IsOpen(item))
        {
            row.IsExpanded = true;
        }
    }

    private void OnFolderExpanding(TreeView sender, TreeViewExpandingEventArgs args)
    {
        if (!_rebuilding && args.Item is SavedQueryItem { Row: var row })
        {
            _expanded.Add(row.RowId);
            _folded.Remove(row.RowId);
        }
    }

    private void OnFolderCollapsed(TreeView sender, TreeViewCollapsedEventArgs args)
    {
        if (!_rebuilding && args.Item is SavedQueryItem { Row: var row })
        {
            _expanded.Remove(row.RowId);
            _folded.Add(row.RowId);
        }
    }

    // While several are picked a click checks the row instead.
    private void OnItemInvoked(TreeView sender, TreeViewItemInvokedEventArgs args)
    {
        if (!Selecting && args.InvokedItem is SavedQueryItem { Row.Kind: not QueryRowKind.Query } item
            && QueryTree.ContainerFromItem(item) is TreeViewItem row)
        {
            row.IsExpanded = !row.IsExpanded;
        }
    }

    private void OnRowDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (!Selecting && QueryTree.ItemFromContainer((DependencyObject)sender) is SavedQueryItem { Row.Kind: QueryRowKind.Query } item)
        {
            e.Handled = true;
            Open(item.Row);
        }
    }

    // The primary action of a query.
    private void Open(QueryRow row)
    {
        if (row.TeamQuery is { } shared)
        {
            TeamQueryRequested?.Invoke(this, shared);
        }
        else if (row.Query is { } query)
        {
            InsertRequested?.Invoke(this, query.Sql);
        }
    }

    private async void OnTreeKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (Selecting || QueryTree.SelectedItem is not SavedQueryItem { Row: var row } || row.Kind == QueryRowKind.Section)
        {
            return;
        }

        switch (e.Key)
        {
            case VirtualKey.Enter when row.Kind == QueryRowKind.Query:
                e.Handled = true;
                Open(row);
                break;
            case VirtualKey.F2 when CanChange(row) && row.TeamFolder is null:
                e.Handled = true;
                await EditAsync(row).ConfigureAwait(true);
                break;
            case VirtualKey.Delete when CanChange(row) && row.TeamFolder is null:
                e.Handled = true;
                await DeleteAsync(row).ConfigureAwait(true);
                break;
            default:
                break;
        }
    }

    // An item a move has on its way stays as it is, and so does a team's while its library takes no changes.
    private bool CanChange(QueryRow row) => ShownLibrary is { } library
        ? library.CanChange(row) && (!row.Place.IsMyQueries || _store is not null)
        : row.Place.IsMyQueries && _store is not null;

    private Task EditAsync(QueryRow row) => row switch
    {
        { Query: { } query } => EditAsync(query),
        { Folder: { } folder } => RenameFolderAsync(folder),
        { TeamQuery: { } shared } => EditTeamQueryAsync(shared),
        _ => Task.CompletedTask,
    };

    private Task DeleteAsync(QueryRow row) => row switch
    {
        { Query: { } query } => DeleteAsync(query),
        { Folder: { } folder } => DeleteFolderAsync(folder),
        { TeamQuery: { } shared } => DeleteTeamQueryAsync(shared),
        _ => Task.CompletedTask,
    };

    // Built when asked for, since a menu keeps the window it first opened in and a tab can move to another.
    private void OnRowContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (QueryTree.ItemFromContainer(sender) is not SavedQueryItem { Row: var row })
        {
            return;
        }

        args.Handled = true;
        var menu = RowMenu(row, (FrameworkElement)sender);
        if (menu.Items.Count == 0)
        {
            return;
        }

        if (args.TryGetPosition(sender, out var point))
        {
            menu.ShowAt(sender, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt((FrameworkElement)sender);
        }
    }

    // Only what can run now.
    private MenuFlyout RowMenu(QueryRow row, FrameworkElement owner)
    {
        // A row among several picked stands for all of them.
        var picked = Selecting ? Picked() : [];
        var several = picked.Count > 1 && picked.Any(each => each.RowId == row.RowId);
        var changes = !several && CanChange(row);
        var selection = QueryMoveSelection.Of(several ? picked : [row]);
        var menu = new MenuFlyout();
        if (!several && row is { Kind: QueryRowKind.Query, Sql: { } sql })
        {
            if (row.Query is not null)
            {
                Add(menu, "SavedQueryMenuInsert", Symbol.Paste, () => InsertRequested?.Invoke(this, sql));
                Add(menu, "SavedQueryMenuOpen", Symbol.Add, () => OpenRequested?.Invoke(this, sql));
            }
            else
            {
                Add(menu, "SavedQueryMenuOpen", Symbol.Add, () => Open(row));
            }

            Add(menu, "SavedQueryMenuCopy", Symbol.Copy, () => AppClipboard.Copy(sql, owner));
            Separate(menu);
        }

        if (changes && row.Folder is { } parent)
        {
            Add(menu, "SavedQueryMenuNewSubfolder", Symbol.NewFolder, () => NewFolderAsync(parent.Id));
        }

        if (changes && row.TeamFolder is null)
        {
            var folder = row.Kind == QueryRowKind.Folder;
            Add(menu, folder ? "MenuRename" : "MenuEdit", folder ? Symbol.Rename : Symbol.Edit, () => EditAsync(row));
        }

        AddMoves(menu, changes ? row.Query : null, selection);
        if (!several && row.TeamQuery is { } shared && _workbench is { } workbench
            && workbench.TeamLibrary.HistoryOf(shared.Team) is not null)
        {
            Add(menu, "MenuVersionHistory", Symbol.Clock, () => ItemHistoryDialogs.ShowAsync(
                this, workbench, null, shared.Team, new TeamItemRef(TeamItemKind.Query, shared.Id), shared.Name));
        }

        if (changes && row.TeamFolder is null)
        {
            Separate(menu);
            Add(
                menu,
                row.Kind == QueryRowKind.Folder ? "SavedQueryMenuDeleteFolder" : "MenuDelete",
                Symbol.Delete,
                () => DeleteAsync(row));
        }

        if (menu.Items.Count > 0 && menu.Items[^1] is MenuFlyoutSeparator last)
        {
            menu.Items.Remove(last);
        }

        return menu;
    }

    private static void Add(MenuFlyout menu, string text, Symbol? icon, Action run) => Add(menu, text, icon, () =>
    {
        run();
        return Task.CompletedTask;
    });

    private static void Add(MenuFlyout menu, string text, Symbol? icon, Func<Task> run)
    {
        var item = MenuItem(text, icon);
        item.Click += async (_, _) => await run().ConfigureAwait(true);
        menu.Items.Add(item);
    }

    private static void Separate(MenuFlyout menu)
    {
        if (menu.Items.Count > 0 && menu.Items[^1] is not MenuFlyoutSeparator)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }
    }

    private static MenuFlyoutItem MenuItem(string text, Symbol? icon)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text) };
        if (icon is { } symbol)
        {
            item.Icon = new SymbolIcon(symbol);
        }

        AutomationProperties.SetAutomationId(item, text);
        return item;
    }

    private async Task EditAsync(SavedQuery query)
    {
        if (_store is not { } store)
        {
            return;
        }

        if (await SaveQueryDialog.EditAsync(this, store, _connectionId, _connectionName(), query).ConfigureAwait(true)
            is { } place)
        {
            await RevealAsync(place).ConfigureAwait(true);
        }
    }

    private async Task MoveAsync(SavedQuery query, Guid? folderId)
    {
        _reveal = folderId;
        await ChangeAsync(store => store.MoveAsync(query.Id, folderId)).ConfigureAwait(true);
    }

    private async Task DeleteAsync(SavedQuery query)
    {
        if (await SaveQueryDialog.ConfirmDeleteAsync(
                this,
                Strings.Get("DeleteSavedQueryTitle"),
                Strings.Format("DeleteSavedQueryMessage", query.Name)).ConfigureAwait(true))
        {
            await ChangeAsync(store => store.DeleteAsync(query.Id)).ConfigureAwait(true);
        }
    }

    // Null parent: a folder at the top level.
    private async Task NewFolderAsync(Guid? parentId)
    {
        if (_store is not { } store)
        {
            return;
        }

        var title = Strings.Get(parentId is null ? "NewSavedFolderTitle" : "NewSavedSubfolderTitle");
        if (await SaveQueryDialog.AskNameAsync(
                this,
                title,
                Strings.Get("NewSavedFolderName"),
                Strings.Get("CreateButton"),
                name => store.CreateFolderAsync(_connectionId, name, parentId)).ConfigureAwait(true))
        {
            _reveal = parentId;
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    private async Task RenameFolderAsync(SavedQueryFolder folder)
    {
        if (_store is not { } store)
        {
            return;
        }

        if (await SaveQueryDialog.AskNameAsync(
                this,
                Strings.Get("RenameSavedFolderTitle"),
                folder.Name,
                Strings.Get("RenameButton"),
                name => store.RenameFolderAsync(folder.Id, name)).ConfigureAwait(true))
        {
            await RefreshAsync().ConfigureAwait(true);
        }
    }

    private async Task DeleteFolderAsync(SavedQueryFolder folder)
    {
        if (await SaveQueryDialog.ConfirmDeleteAsync(
                this,
                Strings.Get("DeleteSavedFolderTitle"),
                Strings.Format("DeleteSavedFolderMessage", folder.Name)).ConfigureAwait(true))
        {
            await ChangeAsync(store => store.DeleteFolderAsync(folder.Id)).ConfigureAwait(true);
        }
    }

    // The list is read again either way, since a refused change can follow one made in another window.
    private async Task ChangeAsync(Func<SavedQueries, Task> change)
    {
        if (_store is not { } store)
        {
            return;
        }

        string? failure = null;
        try
        {
            await change(store).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            failure = Strings.Error(exception.Error);
        }

        await RefreshAsync().ConfigureAwait(true);
        if (failure is not null)
        {
            ShowFailure(Strings.Get("SavedQueriesChangeFailedTitle"), failure, closable: true);
        }
    }

    private void ShowFailure(string title, string message, bool closable)
    {
        FailureBar.IsClosable = closable;
        if (FailureBar.IsOpen && FailureBar.Title == title && FailureBar.Message == message)
        {
            return;
        }

        FailureBar.Title = title;
        FailureBar.Message = message;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        FailureBar.IsOpen = false;
        // A closed InfoBar keeps its margin, so OnFailureBarClosed collapses the bar, also for the close just above.
        FailureBar.Visibility = Visibility.Visible;
        FailureBar.IsOpen = true;
    }

    // Before a command, so what stays in the bar is what this one said.
    private void ClearFailure()
    {
        if (FailureBar.IsClosable)
        {
            HideFailure();
        }
    }

    private void HideFailure()
    {
        FailureBar.IsOpen = false;
        FailureBar.Visibility = Visibility.Collapsed;
    }

    private void OnFailureBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        FailureBar.Visibility = Visibility.Collapsed;

    private async void OnNewFolder(object sender, RoutedEventArgs e) => await NewFolderAsync(null).ConfigureAwait(true);

    private void OnClose(object sender, RoutedEventArgs e) => CloseRequested?.Invoke(this, EventArgs.Empty);
}

public sealed partial class SavedQueryItem : INotifyPropertyChanged, IMergedRow<SavedQueryItem>
{
    private static readonly FontFamily Monospace = new("Cascadia Mono, Consolas, Courier New");

    // OnlyTeam: the one team there is reads as Team Library, and several read by their names.
    internal SavedQueryItem(QueryRow row, bool onlyTeam, bool inVaults)
    {
        Row = row;
        Title = row switch
        {
            { Kind: not QueryRowKind.Section } => row.Name,
            { Team: null } => Strings.Get("MyQueries"),
            _ when onlyTeam => Strings.Get("SectionTeamLibrary"),
            _ => TeamText.Team(row.Name),
        };
        Detail = row switch
        {
            { Query: { } query } => SavedQueryText.FirstLine(query.Sql),
            { TeamQuery: { } shared } => TeamText.Changed(shared.UpdatedBy, shared.UpdatedAt),
            { Kind: QueryRowKind.Section, Team: null, Children.Count: 0 } => Strings.Get("MyQueriesEmpty"),
            { Team: { } team } when team.Paused || (inVaults && !team.TakesChanges) => Strings.Get("VaultReadOnly"),
            { Team: { } team, Children.Count: 0 } when TeamLibraryNotices.Of(team) is null =>
                Strings.Get(inVaults ? "VaultNoQueries" : "TeamNoQueries"),
            { Team: { } team } => TeamEncryptionText.Short(team),
            _ => string.Empty,
        };
        Mark = QueryMoveText.Mark(row.Mark);
        AccessibleName = string.Join(", ", new[] { Title, Detail, Mark }.Where(part => part.Length > 0));
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    public QueryRow Row { get; private set; }

    public string RowKey => Row.RowId;

    public string Title { get; private set; }

    public Windows.UI.Text.FontWeight TitleWeight =>
        Row.Kind == QueryRowKind.Section ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal;

    // Under the pane's own title.
    public AutomationHeadingLevel HeadingLevel =>
        Row.Kind == QueryRowKind.Section ? AutomationHeadingLevel.Level3 : AutomationHeadingLevel.None;

    // A query's first line of text under its name, or who last changed a team's.
    public string Detail { get; private set; }

    public FontFamily DetailFont => Row.Query is null ? FontFamily.XamlAutoFontFamily : Monospace;

    public Visibility DetailVisibility => Detail.Length == 0 ? Visibility.Collapsed : Visibility.Visible;

    // Where a move of the row stands.
    public string Mark { get; private set; }

    public Visibility MarkVisibility => Mark.Length == 0 ? Visibility.Collapsed : Visibility.Visible;

    public Symbol Icon => Row switch
    {
        { Kind: QueryRowKind.Folder } => Symbol.Folder,
        { Kind: QueryRowKind.Query } => Symbol.Document,
        { Team: null } => Symbol.Contact,
        _ => Symbol.People,
    };

    public string AccessibleName { get; private set; }

    public ObservableCollection<SavedQueryItem> Children { get; } = [];

    public void Take(SavedQueryItem newer)
    {
        ArgumentNullException.ThrowIfNull(newer);
        var changed = AccessibleName != newer.AccessibleName;
        Row = newer.Row;
        if (changed)
        {
            (Title, Detail, Mark, AccessibleName) = (newer.Title, newer.Detail, newer.Mark, newer.AccessibleName);
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
        }
    }
}
