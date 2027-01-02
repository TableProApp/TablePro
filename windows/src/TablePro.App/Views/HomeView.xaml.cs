using System.Collections.ObjectModel;
using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using Microsoft.Windows.Storage.Pickers;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace TablePro.App.Views;

// Every change writes through the core and rebuilds the tree from a new snapshot.
public sealed partial class HomeView : UserControl
{
    private static readonly string[] TagColors = ["blue", "green", "orange", "purple", "teal", "red", "pink", "yellow", "slate"];

    // In the connection form's order, None first.
    private static readonly string[] GroupColors =
        ["", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];

    private readonly Workbench _workbench;
    private readonly IShell _shell;
    private readonly HashSet<string> _collapsed = [];
    private readonly LibrarySelection _selection = new();
    private LibrarySnapshot _snapshot = new([], [], [], []);
    private readonly LibraryReads _reads = new();
    private int _rebuild;
    private bool _rebuilding;
    private bool _checking;
    private bool _windowClosed;
    private List<LibraryNode>? _dragging;
    private LibraryItem? _renaming;

    // A pull or a team's change that came during a rename or a drag, shown once it ends.
    private bool _changeWaits;
    private bool _messagePromisesEdits;

    // What the tree gets back once its rows settled, null when nothing waits.
    private TreePlace? _restoring;
    private string? _reveal;

    // Connections an import wrote, checked once the snapshot that holds them is shown.
    private IReadOnlyList<Guid>? _select;

    // The first of them, scrolled to once the tree has opened the groups above it.
    private string? _showRow;

    // The search the tree was last built with.
    private string _shownQuery = string.Empty;

    // The team's copies the tree was last built with, and what its section said waits.
    private IReadOnlyList<TeamConnectionRow> _shownTeamRows = [];
    private string _shownTeamDetail = string.Empty;
    private IReadOnlyList<TeamNoticeRow> _shownTeamNotices = [];
    private IReadOnlyList<(TeamVaultRow Vault, string Detail)> _shownVaults = [];

    internal HomeView(Workbench workbench, IShell shell)
    {
        _workbench = workbench;
        _shell = shell;
        InitializeComponent();
        ConnectionTree.ItemInvoked += OnLibraryItemInvoked;
        workbench.LibraryChanged += async (_, _) => await ReloadAsync().ConfigureAwait(true);
        workbench.LibraryPulled += async (_, _) => await FollowAsync().ConfigureAwait(true);
        // A read that changed none of the team's rows leaves the tree alone.
        workbench.TeamLibraryChanged += (_, _) =>
        {
            CloseSettledMessage();
            ShowChange(_snapshot);
        };
        // A rename changes the switcher's text and leaves the scope alone.
        workbench.ProjectChanged += (_, _) => ShowSwitcher();
        workbench.ScopeChanged += async (_, _) =>
        {
            ShowSwitcher();
            // A snapshot of this scope already, as the one a library change brought, is not read twice.
            if (_reads.ScopeNeedsRead(ScopedSet.Of(_snapshot), workbench.Scope))
            {
                await FollowAsync().ConfigureAwait(true);
            }
        };
        workbench.ScopeReadFailed += async (_, failed) =>
        {
            ShowMessage(Strings.Error(failed.Error), InfoBarSeverity.Error);
            ShowSwitcher();
            // A reload that ran during the failed switch read the project the setting has left.
            if (failed.Reverted && _reads.ScopeNeedsRead(ScopedSet.Of(_snapshot), workbench.Scope))
            {
                await ReloadAsync().ConfigureAwait(true);
            }
        };
        ShowSwitcher();
        Loaded += async (_, _) =>
        {
            workbench.RefreshTeamLibrary();
            await ReloadAsync().ConfigureAwait(true);
        };
        // A payment or a sign-out while another page showed is read again as the page comes back.
        Loaded += (_, _) =>
        {
            _workbench.AccountChanged -= OnAccountChanged;
            _workbench.AccountChanged += OnAccountChanged;
            ShowSupportLink();
        };
        Unloaded += (_, _) => _workbench.AccountChanged -= OnAccountChanged;
        // The tag dots take the theme's shade of their colour.
        ActualThemeChanged += (_, _) => Rebuild();
    }

    public ObservableCollection<LibraryItem> Items { get; } = [];

    // Each snapshot the page read; a failed read raises nothing, so the setup guide's gate sees only a read library.
    public event EventHandler<LibrarySnapshot>? LibraryRead;

    public event EventHandler? SetupGuideRequested;

    // An empty project is not an empty library: the first-run page is for a library with nothing in it.
    public bool IsLibraryEmpty => LibraryScope.Emptiness(_snapshot) == LibraryEmptiness.Library;

    private bool Selecting => ConnectionTree.SelectionMode == TreeViewSelectionMode.Multiple;

    public void SetSettingsButtonVisible(bool visible)
    {
        SettingsButton.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
        SettingsSeparator.Visibility = SettingsButton.Visibility;
    }

    public void ShowMessage(string message, InfoBarSeverity severity)
    {
        _messagePromisesEdits = false;
        MessageBar.Severity = severity;
        MessageBar.Message = message;
        MessageBar.IsOpen = false;
        MessageBar.IsOpen = true;
    }

    // A bar that says edits go out later is wrong once they went, or once their team is gone.
    private void CloseSettledMessage()
    {
        if (_messagePromisesEdits && !_workbench.TeamLibrary.EditsWait)
        {
            _messagePromisesEdits = false;
            MessageBar.IsOpen = false;
        }
    }

    public void FocusSearch() => LibrarySearch.Focus(FocusState.Keyboard);

    // A pass queued before the window closed ran on its torn-down tree and crashed in UpdateLayout.
    internal void WindowClosed() => _windowClosed = true;

    public async Task ReloadAsync()
    {
        if (await ReadAsync().ConfigureAwait(true) is not { } snapshot)
        {
            return;
        }

        _changeWaits = false;
        Show(snapshot);
        LibraryRead?.Invoke(this, snapshot);
    }

    // After a sync pass or a change of the scope, which can come while the person works in the tree.
    private async Task FollowAsync()
    {
        if (await ReadAsync().ConfigureAwait(true) is { } snapshot)
        {
            ShowChange(snapshot);
            LibraryRead?.Invoke(this, snapshot);
        }
    }

    private async Task<LibrarySnapshot?> ReadAsync()
    {
        var read = _reads.Start();
        LibrarySnapshot snapshot;
        try
        {
            snapshot = await _workbench.Library.GetSnapshotAsync(_workbench.ActiveProject).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
            return null;
        }

        // A later reload started while this one read the file; its snapshot is the newer one, or the project's.
        return _reads.Show(read) ? snapshot : null;
    }

    // What came from elsewhere: nothing new leaves the tree alone, and a name being typed or a drag ends first.
    private void ShowChange(LibrarySnapshot snapshot)
    {
        if (LibraryReads.Same(snapshot, _snapshot) && TeamRowsShown())
        {
            return;
        }

        if (_renaming is not null || _dragging is not null)
        {
            _changeWaits = true;
            return;
        }

        Show(snapshot);
    }

    // The rows that stay keep the selection, the focus and the scroll position; another project starts at its top.
    private void Show(LibrarySnapshot snapshot)
    {
        var stays = snapshot.Scope == _snapshot.Scope;
        _snapshot = snapshot;
        ShowSwitcher();
        Rebuild(stays);
    }

    private void CatchUp()
    {
        if (_changeWaits)
        {
            _changeWaits = false;
            _ = FollowAsync();
        }
    }

    private void RestorePlace()
    {
        if (_restoring is not { } place)
        {
            return;
        }

        _restoring = null;
        if (!Selecting && ConnectionTree.SelectedItem is null && Row(place.Selected) is { } selected)
        {
            ConnectionTree.SelectedItem = selected;
        }

        if (RowList.FocusedRow(ConnectionTree) is { } row && RowList.FocusedKey<LibraryItem>(ConnectionTree) is { } on
            && Row(place.Focus?.Target(on, place.Selected, key => Row(key) is not null)) is { } wanted)
        {
            RowList.Focus(ConnectionTree, wanted, row.FocusState);
        }
    }

    private LibraryItem? Row(string? key) =>
        key is null ? null : Flatten(Items).FirstOrDefault(item => item.Node.Key == key);

    // The connections an import wrote: selection mode with each of them checked.
    public void SelectConnections(IReadOnlyList<Guid> ids)
    {
        ArgumentNullException.ThrowIfNull(ids);
        _select = ids;
        if (Holds(ids))
        {
            Rebuild();
        }
    }

    private bool Holds(IReadOnlyList<Guid> ids) =>
        ids.All(id => _snapshot.Connections.Any(connection => connection.Id == id));

    // Before the rows are made, so they start with the search and the folds that would hide the import undone.
    private IReadOnlyList<Guid>? TakeImported()
    {
        if (_select is not { } ids || !Holds(ids))
        {
            return null;
        }

        _select = null;
        var reveal = LibraryTree.Reveal(
            _snapshot,
            LibrarySearch.Text,
            _collapsed,
            ids,
            (id, recorded) => _workbench.EngineName(id, recorded),
            TeamConnectionRows());
        _collapsed.IntersectWith(reveal.Collapsed);
        _showRow = reveal.First;
        if (reveal.Query != LibrarySearch.Text)
        {
            _shownQuery = reveal.Query;
            LibrarySearch.Text = reveal.Query;
        }

        return ids;
    }

    private void ShowSwitcher()
    {
        var name = _workbench.ActiveProjectRecord?.Name ?? Strings.Get("ProjectAllConnections");
        ProjectSwitcher.Content = name;
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(
            ProjectSwitcher, Strings.Format("ProjectSwitcherName", name));
    }

    private void OnProjectMenuOpening(object sender, object e) =>
        ProjectMenus.Fill(
            ProjectMenu.Items,
            _workbench,
            string.Empty,
            async () => await NewProjectAsync().ConfigureAwait(true),
            async () => await ManageProjectsAsync().ConfigureAwait(true));

    // The new project becomes the active one, since the next step is to put connections in it.
    public async Task NewProjectAsync()
    {
        ConnectionProject? created = null;
        await AskNameAsync(
            Strings.Get("NewProjectTitle"),
            string.Empty,
            Strings.Get("CreateButton"),
            async name => created = await _workbench.Library.CreateProjectAsync(name).ConfigureAwait(true))
            .ConfigureAwait(true);
        if (created is not null)
        {
            _workbench.SetActiveProject(created.Id);
        }
    }

    public async Task ManageProjectsAsync()
    {
        if (XamlRoot is null || WindowDialogs.IsOpen(XamlRoot))
        {
            return;
        }

        await ManageProjectsDialog.RunAsync(this, _workbench).ConfigureAwait(true);
    }

    private void OnSearchAllConnections(object sender, RoutedEventArgs e) => _workbench.SetActiveProject(null);

    // Stays: the rows are merged into those shown rather than made again.
    private void Rebuild(bool stays = false)
    {
        if (_windowClosed)
        {
            return;
        }

        var teamRows = TeamConnectionRows();
        _shownTeamNotices = TeamNotices();
        _shownVaults = Vaults();
        var emptiness = LibraryScope.Emptiness(
            _snapshot,
            teamRows.Count > 0 || _shownTeamNotices.Count > 0 || _shownVaults.Count > 0);
        var empty = emptiness != LibraryEmptiness.NotEmpty;
        var firstRun = emptiness == LibraryEmptiness.Library;
        var fromTree = empty ? RowList.FocusedRow(ConnectionTree) : null;
        GetStarted.Visibility = firstRun ? Visibility.Visible : Visibility.Collapsed;
        EmptyProject.Visibility = emptiness == LibraryEmptiness.Project ? Visibility.Visible : Visibility.Collapsed;
        if (fromTree is not null)
        {
            // Before the tree goes, and its focus with it.
            UpdateLayout();
            Control first = firstRun ? NewConnectionCard : EmptyProjectNewConnection;
            first.Focus(fromTree.FocusState);
        }

        if (LibraryScope.Active(_snapshot) is { } active)
        {
            EmptyProjectTitle.Text = Strings.Format("EmptyProjectTitle", active.Name);
        }

        ConnectionTree.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
        SearchHost.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
        foreach (var command in new UIElement[] { TagsButton, SelectButton })
        {
            command.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
        }

        // An empty project still takes a new group; the first-run page offers only its cards.
        foreach (var command in new UIElement[] { LibrarySeparator, NewGroupButton })
        {
            command.Visibility = firstRun ? Visibility.Collapsed : Visibility.Visible;
        }

        if (empty && Selecting)
        {
            SetSelecting(false);
        }

        var imported = TakeImported();
        var query = LibrarySearch.Text;
        _shownQuery = query;
        var searching = !string.IsNullOrWhiteSpace(query);
        // Clearing the rows reports them collapsed and unchecked, which is not the user's doing.
        _rebuilding = true;
        _checking = true;
        var rebuild = ++_rebuild;
        var roots = LibraryTree.Build(
            _snapshot,
            query,
            (id, recorded) => _workbench.EngineName(id, recorded),
            teamRows,
            _shownTeamNotices,
            [.. _shownVaults.Select(shown => shown.Vault)]);
        List<LibraryItem> rows = [.. roots.Select(node => ToItem(node, searching))];
        if (stays)
        {
            MergeRows(rows);
        }
        else
        {
            _restoring = null;
            _renaming = null;
            Items.Clear();
            foreach (var row in rows)
            {
                Items.Add(row);
            }
        }

        _checking = false;
        _selection.Retain(roots);
        if (imported is { } ids)
        {
            SetSelecting(true);
            _selection.Apply(
                Flatten(Items).Select(item => item.Node).Where(node => node.Id is { } id && ids.Contains(id)),
                []);
        }

        ApplyExpansion(Items);
        SyncChecks();
        UpdateSelectionCommands();
        var nothingFound = searching && Items.Count == 0 && !empty;
        NoResultsText.Visibility = nothingFound ? Visibility.Visible : Visibility.Collapsed;
        SearchAllConnectionsButton.Visibility =
            nothingFound && _snapshot.Scope is not null ? Visibility.Visible : Visibility.Collapsed;

        // The tree sets each new row's state in a later pass, which can fold a row opened here (seen on Arm64).
        var reveal = _reveal;
        _reveal = null;
        void Settle(int passes)
        {
            DispatcherQueue.TryEnqueueUi(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                if (rebuild != _rebuild || _windowClosed)
                {
                    return;
                }

                ApplyExpansion(Items);
                SyncChecks();
                if (reveal is not null
                    && Flatten(Items).FirstOrDefault(item => item.Node.Key == reveal) is { } group
                    && ConnectionTree.ContainerFromItem(group) is TreeViewItem row)
                {
                    Expand(row);
                }

                if (_showRow is { } key)
                {
                    ShowRow(key);
                }

                // A slower machine lays the rows out over more than one pass.
                if (passes > 1)
                {
                    Settle(passes - 1);
                }
                else
                {
                    _rebuilding = false;
                    RestorePlace();
                    _showRow = null;
                }
            });
        }

        Settle(2);
    }

    private void MergeRows(List<LibraryItem> rows)
    {
        if (_renaming is { } renamed)
        {
            // The row takes the focus before its box goes.
            _renaming = null;
            if (RowList.FocusedRow(ConnectionTree) is { } row)
            {
                row.Focus(FocusState.Keyboard);
            }

            renamed.IsRenaming = false;
        }

        // A change that has not settled yet still holds what was picked before it.
        var selected = _restoring?.Selected ?? (Selecting ? null : (ConnectionTree.SelectedItem as LibraryItem)?.RowKey);
        var focus = RowList.Merge(ConnectionTree, Items, rows, LibrarySearch);
        _restoring = new TreePlace(selected, focus?.Over(_restoring?.Focus) ?? _restoring?.Focus);
    }

    // Through the container: setting the node of a row the tree had not prepared yet left its section folded.
    private static void Expand(TreeViewItem row) => row.IsExpanded = true;

    // TreeView has no ScrollIntoView; the list inside it holds the nodes and makes the row it scrolls to.
    private void ShowRow(string key)
    {
        if (Flatten(Items).FirstOrDefault(item => item.Node.Key == key) is not { } item)
        {
            return;
        }

        if (ConnectionTree.ContainerFromItem(item) is TreeViewItem row)
        {
            row.StartBringIntoView();
            return;
        }

        var node = Nodes(ConnectionTree.RootNodes).FirstOrDefault(candidate => ReferenceEquals(candidate.Content, item));
        if (node is not null && RowList.Rows(ConnectionTree) is { } list)
        {
            list.ScrollIntoView(node);
        }
    }

    private LibraryItem ToItem(LibraryNode node, bool searching)
    {
        var (title, detail, symbol) = node.Kind switch
        {
            LibraryNodeKind.Favorites => (Strings.Get("SectionFavorites"), string.Empty, Symbol.Favorite),
            LibraryNodeKind.Recent => (Strings.Get("SectionRecent"), string.Empty, Symbol.Clock),
            LibraryNodeKind.AllConnections => (Strings.Get("SectionConnections"), string.Empty, Symbol.Library),
            LibraryNodeKind.Group => (node.Title, string.Empty, Symbol.Folder),
            LibraryNodeKind.TeamLibrary => (Strings.Get("SectionTeamLibrary"), LibraryDetail(), Symbol.People),
            LibraryNodeKind.Vault => (TeamText.Team(node.Title), VaultDetail(node.Vault!), Symbol.People),
            LibraryNodeKind.TeamConnection => (node.Title, Describe(node.TeamConnection!.Connection), Symbol.Library),
            LibraryNodeKind.TeamNotice => (
                _shownVaults.Count > 0
                    ? Strings.Get(TeamLibraryNotices.VaultTitleKey(node.TeamNotice!.Notice))
                    : TeamText.Team(node.Title),
                TeamEncryptionText.Notice(node.TeamNotice!.Notice, node.TeamNotice.WaitingItems, node.TeamNotice.InVault),
                Symbol.Important),
            _ => (node.Title, Describe(node.Connection!), Symbol.Library),
        };
        var tags = node.Tags
            .Select(tag => new TagChip(tag.Name, EngineIcons.Brush(ActualTheme, tag.Color)))
            .ToList();
        var item = new LibraryItem(node, title, detail, symbol, searching || !_collapsed.Contains(node.Key), tags);
        foreach (var child in node.Children)
        {
            item.Children.Add(ToItem(child, searching));
        }

        return item;
    }

    private string Describe(SavedConnection connection) => Strings.Format(
        "ConnectionDescription",
        _workbench.EngineName(connection.EngineId, connection.RecordedType),
        ConnectionSearch.Describe(connection, _workbench.IsFileEngine(connection.EngineId)));

    private void OnSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => ShowSearch();

    // An import's clear of the search was built before the box raised its change.
    private void ShowSearch()
    {
        if (LibrarySearch.Text != _shownQuery)
        {
            Rebuild();
        }
    }

    // Enter in the search box connects to the first match, as on Linux and macOS.
    private void OnSearchSubmitted(AutoSuggestBox sender, AutoSuggestBoxQuerySubmittedEventArgs args)
    {
        // The box reports a change 150 ms after the last key and Enter at once, so the rows can be an earlier search's.
        ShowSearch();
        var first = Flatten(Items)
            .Select(item => item.Node)
            .FirstOrDefault(node => node.Connection is not null || node.TeamConnection is not null);
        if (first?.Connection is { } connection)
        {
            _shell.Connect(connection);
        }
        else if (first?.TeamConnection is { } row)
        {
            _shell.Connect(row);
        }
    }

    private void OnLibraryItemInvoked(TreeView sender, TreeViewItemInvokedEventArgs args)
    {
        if (Selecting)
        {
            return;
        }

        if (args.InvokedItem is LibraryItem
            {
                Node.Kind: not (LibraryNodeKind.Connection or LibraryNodeKind.TeamConnection or LibraryNodeKind.TeamNotice)
            } item
            && sender.ContainerFromItem(item) is TreeViewItem container)
        {
            container.IsExpanded = !container.IsExpanded;
        }
    }

    private void OnLibraryExpanding(TreeView sender, TreeViewExpandingEventArgs args)
    {
        if (!_rebuilding && args.Item is LibraryItem item)
        {
            _collapsed.Remove(item.Node.Key);
        }
    }

    private void OnLibraryCollapsed(TreeView sender, TreeViewCollapsedEventArgs args)
    {
        if (!_rebuilding && args.Item is LibraryItem item)
        {
            _collapsed.Add(item.Node.Key);
        }
    }

    // A bound IsExpanded is overwritten as the row joins the tree, and a row's children get containers only once open.
    private void ApplyExpansion(IEnumerable<LibraryItem> items)
    {
        ConnectionTree.UpdateLayout();
        var opened = new List<LibraryItem>();
        foreach (var item in items.Where(item => item.StartsExpanded && item.Children.Count > 0))
        {
            if (ConnectionTree.ContainerFromItem(item) is TreeViewItem row)
            {
                Expand(row);
                opened.Add(item);
            }
        }

        if (opened.Count > 0)
        {
            ApplyExpansion(opened.SelectMany(item => item.Children));
        }
    }

    private void OnLibraryRowLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is not TreeViewItem row || ConnectionTree.ItemFromContainer(row) is not LibraryItem item)
        {
            return;
        }

        if (item is { StartsExpanded: true, Children.Count: > 0 })
        {
            Expand(row);
        }

        // A row the tree had no node for when its twin was checked gets its check once it exists.
        if (Selecting && _selection.IsChecked(item.Node) && ConnectionTree.NodeFromContainer(row) is { } node)
        {
            Check(node, true);
        }
    }

    private void OnLibraryDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (Selecting || ConnectionTree.ItemFromContainer((DependencyObject)sender) is not LibraryItem item)
        {
            return;
        }

        if (item.Node.Connection is { } connection)
        {
            e.Handled = true;
            _shell.Connect(connection);
        }
        else if (item.Node.TeamConnection is { } row)
        {
            e.Handled = true;
            _shell.Connect(row);
        }
        else if (item.Node.TeamNotice is { } notice)
        {
            e.Handled = true;
            _ = RunNoticeAsync(notice);
        }
    }

    private async void OnLibraryKeyDown(object sender, KeyRoutedEventArgs e)
    {
        // The rename box takes its own keys.
        if (_renaming is not null || e.OriginalSource is TextBox || ConnectionTree.SelectedItem is not LibraryItem item)
        {
            return;
        }

        switch (e.Key)
        {
            case VirtualKey.Enter when !Selecting && item.Node.Connection is { } connection:
                e.Handled = true;
                _shell.Connect(connection);
                break;
            case VirtualKey.Enter when !Selecting && item.Node.TeamConnection is { } row:
                e.Handled = true;
                _shell.Connect(row);
                break;
            case VirtualKey.Enter when !Selecting && item.Node.TeamNotice is { } notice:
                e.Handled = true;
                await RunNoticeAsync(notice).ConfigureAwait(true);
                break;
            case VirtualKey.F2 when item.CanRename:
                e.Handled = true;
                StartRename(item);
                break;
            case VirtualKey.Delete when Selecting:
                e.Handled = true;
                await DeleteSelectedAsync().ConfigureAwait(true);
                break;
            case VirtualKey.Delete when item.Node.Connection is { } connection:
                e.Handled = true;
                await DeleteConnectionsAsync([connection]).ConfigureAwait(true);
                break;
            case VirtualKey.Delete when item.Node.TeamConnection is { CanWrite: true } row:
                e.Handled = true;
                await DeleteTeamRowsAsync([row]).ConfigureAwait(true);
                break;
            case VirtualKey.Delete when item.Node.Group is { } group:
                e.Handled = true;
                await DeleteGroupAsync(group).ConfigureAwait(true);
                break;
            case VirtualKey.Escape when Selecting:
                e.Handled = true;
                SetSelecting(false);
                break;
            default:
                break;
        }
    }

    private void OnLibraryContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (ConnectionTree.ItemFromContainer(sender) is not LibraryItem item)
        {
            return;
        }

        var menu = new MenuFlyout();
        var mixed = Selecting && _selection.IsMixed && _selection.IsChecked(item.Node);
        if (item.Node.Connection is { } connection)
        {
            List<SavedConnection> targets = Selecting && _selection.IsChecked(item.Node)
                ? SelectedConnections()
                : [connection];
            AddItem(menu, "MenuConnect", Symbol.Play, () => Connect(targets));
            if (targets.Count == 1)
            {
                AddItem(menu, "MenuEdit", Symbol.Edit, () => _shell.EditConnection(connection));
                AddItem(menu, "MenuRename", Symbol.Rename, () => StartRename(item));
                AddItem(menu, "MenuDuplicate", Symbol.Copy, async () => await DuplicateAsync(connection).ConfigureAwait(true));
            }

            var ids = Ids(targets);
            var favorite = ids.All(_snapshot.Favorites.Contains);
            AddItem(
                menu,
                favorite ? "MenuRemoveFavorite" : "MenuAddFavorite",
                favorite ? Symbol.UnFavorite : Symbol.Favorite,
                async () => await Write(() => favorite
                    ? _workbench.Library.RemoveFavoritesAsync(ids)
                    : _workbench.Library.AddFavoritesAsync(ids)).ConfigureAwait(true));
            menu.Items.Add(MoveMenu(targets));
            if (_snapshot.Projects.Count > 0 && LibraryScope.CanMove(targets))
            {
                menu.Items.Add(ProjectMenus.MoveMenu(
                    _snapshot.Projects,
                    targets.Select(target => target.ProjectId),
                    project => Write(() => _workbench.Library.MoveToProjectAsync(ids, project))));
            }

            menu.Items.Add(TagMenu(targets));
            if (PublishMenu(targets) is { } publish)
            {
                menu.Items.Add(publish);
            }

            // As on the Mac: only while a service syncs, and Include once every connection picked is kept here.
            if (_workbench.Settings.Sync.Provider == SyncProvider.TableProSync)
            {
                var kept = targets.All(target => target.LocalOnly == true);
                AddItem(
                    menu,
                    kept ? "MenuIncludeInSync" : "MenuExcludeFromSync",
                    null,
                    async () => await SetLocalOnlyAsync(targets, !kept).ConfigureAwait(true));
            }

            if (!mixed)
            {
                menu.Items.Add(new MenuFlyoutSeparator());
                AddItem(menu, "MenuDelete", Symbol.Delete, async () => await DeleteConnectionsAsync(targets).ConfigureAwait(true));
            }
        }
        else if (item.Node.Kind is LibraryNodeKind.TeamLibrary or LibraryNodeKind.Vault
            && ConflictsIn(item.Node.Vault?.Id) > 0)
        {
            AddItem(menu, "MenuResolveTeamConflicts", null, async () =>
                await TeamDialogs.ResolveConflictsAsync(this, _workbench).ConfigureAwait(true));
        }
        else if (item.Node.TeamConnection is { } row)
        {
            IReadOnlyList<TeamConnectionRow> targets = Selecting && _selection.IsChecked(item.Node)
                ? SelectedTeamRows()
                : [row];
            AddItem(menu, "MenuConnect", Symbol.Play, () =>
            {
                foreach (var target in targets)
                {
                    _shell.Connect(target);
                }
            });
            if (targets.Count == 1 && row.CanWrite)
            {
                AddItem(menu, "MenuEdit", Symbol.Edit, () => _shell.EditTeamConnection(row));
            }

            if (targets.Count == 1 && _workbench.TeamLibrary.HistoryOf(row.Team) is not null)
            {
                AddItem(menu, "MenuVersionHistory", Symbol.Clock, async () => await ItemHistoryDialogs.ShowAsync(
                    this,
                    _workbench,
                    _shell,
                    row.Team,
                    new TeamItemRef(TeamItemKind.Connection, row.Id),
                    row.Name).ConfigureAwait(true));
            }

            if (!mixed && TeamConnections.CanDelete(targets))
            {
                menu.Items.Add(new MenuFlyoutSeparator());
                AddItem(menu, "MenuDelete", Symbol.Delete, async () => await DeleteTeamRowsAsync(targets).ConfigureAwait(true));
            }
        }
        else if (item.Node.TeamNotice is { } notice
            && TeamEncryptionText.NoticeAction(TeamLibraryNotices.ActionOf(notice.Notice)) is { } act)
        {
            var run = new MenuFlyoutItem { Text = act };
            AutomationProperties.SetAutomationId(run, "MenuTeamNotice");
            run.Click += async (_, _) => await RunNoticeAsync(notice).ConfigureAwait(true);
            menu.Items.Add(run);
        }
        else if (item.Node.Group is { } group)
        {
            AddItem(menu, "MenuNewSubgroup", Symbol.NewFolder, async () => await NewGroupAsync(group.Id).ConfigureAwait(true));
            AddItem(menu, "MenuRename", Symbol.Rename, () => StartRename(item));
            menu.Items.Add(GroupColorMenu(group));
            if (_snapshot.Projects.Count > 0 && LibraryScope.CanMove(group))
            {
                menu.Items.Add(ProjectMenus.MoveMenu(
                    _snapshot.Projects,
                    [group.ProjectId],
                    project => Write(() => _workbench.Library.MoveGroupsToProjectAsync([group.Id], project))));
            }

            menu.Items.Add(new MenuFlyoutSeparator());
            AddItem(menu, "MenuDelete", Symbol.Delete, async () => await DeleteGroupAsync(group).ConfigureAwait(true));
        }
        else
        {
            return;
        }

        args.Handled = true;
        if (args.TryGetPosition(sender, out var point))
        {
            menu.ShowAt(sender, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt((FrameworkElement)sender);
        }
    }

    // Every team's copies under the sign-in shown, which the tree lists last.
    private IReadOnlyList<TeamConnectionRow> TeamConnectionRows()
    {
        _shownTeamRows = _workbench.TeamLibraryAvailable ? _workbench.TeamLibrary.Connections : [];
        _shownTeamDetail = LibraryDetail();
        return _shownTeamRows;
    }

    private bool TeamRowsShown()
    {
        IReadOnlyList<TeamConnectionRow> now = _workbench.TeamLibraryAvailable ? _workbench.TeamLibrary.Connections : [];
        return now.Select(Shown).SequenceEqual(_shownTeamRows.Select(Shown)) && LibraryDetail() == _shownTeamDetail
            && TeamNotices().SequenceEqual(_shownTeamNotices) && Vaults().SequenceEqual(_shownVaults);
    }

    // Each with what its row says beside it, so a change of either builds the rows again.
    private IReadOnlyList<(TeamVaultRow Vault, string Detail)> Vaults() => _workbench.TeamLibraryAvailable
        ? [.. _workbench.TeamLibrary.Vaults.Select(vault => (vault, VaultDetail(vault)))]
        : [];

    private string VaultDetail(TeamVaultRow vault)
    {
        var waits = TeamSectionDetail(vault.Id);
        return waits.Length > 0 || vault.TakesChanges ? waits : Strings.Get("VaultReadOnly");
    }

    // A row for every team together, which only a plan that ended closes to all of them.
    private string LibraryDetail()
    {
        var waits = TeamSectionDetail();
        var teams = _workbench.TeamLibrary.Teams;
        return waits.Length > 0 || teams.Count == 0 || !teams.All(team => team.Paused) ? waits : Strings.Get("VaultReadOnly");
    }

    // Why a team lists no connections here, or why its changes wait.
    private IReadOnlyList<TeamNoticeRow> TeamNotices() => _workbench.TeamLibraryAvailable
        ?
        [
            .. _workbench.TeamLibrary.Teams
                .Select(team => (Team: team, Notice: TeamLibraryNotices.Of(team)))
                .Where(each => each.Notice is { } notice && TeamLibraryNotices.ShowsOnConnections(notice))
                .Select(each => new TeamNoticeRow(
                    each.Team.TeamId,
                    each.Team.Name,
                    each.Notice!.Value,
                    each.Team.WaitingItems,
                    each.Team.VaultOf is not null)),
        ]
        : [];

    private async Task RunNoticeAsync(TeamNoticeRow notice)
    {
        switch (TeamLibraryNotices.ActionOf(notice.Notice))
        {
            case TeamLibraryNoticeAction.ShowWords:
                await TeamDialogs.OwnWordsAsync(this, _workbench).ConfigureAwait(true);
                break;
            case TeamLibraryNoticeAction.OpenAccountKeys:
                _shell.ShowAccountKeys();
                break;
            // The vault's page says what its key needs, and holds the button.
            case TeamLibraryNoticeAction.OpenTeamKeys when _workbench.VaultOf(notice.Team) is { } team:
                _shell.ShowVault(team, notice.Team);
                break;
            case TeamLibraryNoticeAction.OpenTeamKeys:
                _shell.ShowTeamKeys();
                break;
            case TeamLibraryNoticeAction.SignIn:
                try
                {
                    await _workbench.SignInAsync().ConfigureAwait(true);
                }
                catch (TableProException exception)
                {
                    ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
                }

                break;
            default:
                break;
        }
    }

    // What waits in Team Library, as the macOS section header counts it: conflicts first, then edits not uploaded.
    // Of one vault, or of everything while there is one Team Library row.
    private string TeamSectionDetail(string? vault = null)
    {
        var conflicts = ConflictsIn(vault);
        var unsent = _workbench.TeamLibrary.Unsent.Count(edit => vault is null || edit.TeamId == vault);
        return conflicts > 0
            ? Strings.Plural("TeamSectionConflicts", conflicts, conflicts)
            : unsent > 0
                ? Strings.Plural("TeamSectionNotUploaded", unsent, unsent)
                : string.Empty;
    }

    private int ConflictsIn(string? vault) =>
        _workbench.TeamLibrary.Conflicts.Count(conflict => vault is null || conflict.Record.Scope == vault);

    // What a row shows and opens with: its name, its glyph and the server its detail names.
    private static string Shown(TeamConnectionRow row) => string.Join(
        '\n',
        row.Team,
        row.Id,
        row.CanWrite,
        row.Name,
        row.Connection.EngineId,
        row.Connection.Color,
        ConnectionSearch.Describe(row.Connection, isFileEngine: false));

    // One item per team the account writes to, as macOS's Publish to Team Library submenu lists them.
    private MenuFlyoutSubItem? PublishMenu(List<SavedConnection> targets)
    {
        if (!_workbench.TeamLibraryAvailable || _workbench.TeamLibrary.WritableTeams is not { Count: > 0 } teams)
        {
            return null;
        }

        var menu = new MenuFlyoutSubItem
        {
            Text = Strings.Plural(
                _workbench.TeamLibrary.HasVaults ? "MenuPublishToVault" : "MenuPublishToTeamLibrary",
                targets.Count,
                targets.Count),
            Icon = new SymbolIcon(Symbol.Upload),
        };
        AutomationProperties.SetAutomationId(menu, "MenuPublishToTeamLibrary");
        foreach (var team in teams)
        {
            var item = new MenuFlyoutItem { Text = Strings.Format("MenuTeamName", TeamText.Team(team.Name)) };
            item.Click += async (_, _) => await PublishAsync(targets, team).ConfigureAwait(true);
            menu.Items.Add(item);
        }

        return menu;
    }

    private async Task PublishAsync(IReadOnlyList<SavedConnection> targets, TeamView team)
    {
        if (_workbench.TeamLibrary.IsPublishing
            || await TeamConnectionDialogs.ConfirmPublishAsync(this, _workbench, targets, team).ConfigureAwait(true)
                is not { } destination)
        {
            return;
        }

        var outcome = await TeamEncryptionDialogs.PublishAsync(
            this,
            _workbench,
            destination,
            () => _workbench.TeamLibrary.PublishConnectionsAsync(destination, Ids(targets))).ConfigureAwait(true);
        await ShowTeamOutcomeAsync(outcome).ConfigureAwait(true);
    }

    private async Task DeleteTeamRowsAsync(IReadOnlyList<TeamConnectionRow> rows)
    {
        if (_workbench.TeamLibrary.IsPublishing)
        {
            return;
        }

        var outcomes = await TeamConnectionDialogs.DeleteAsync(this, _workbench, rows).ConfigureAwait(true);
        var messages = outcomes.Select(TeamText.Deletion).OfType<(string Message, bool IsFailure)>().Distinct().ToList();
        if (messages.Count > 0)
        {
            ShowMessage(
                Strings.Sentences([.. messages.Select(each => each.Message)]),
                messages.Any(each => each.IsFailure) ? InfoBarSeverity.Error : InfoBarSeverity.Warning);
            _messagePromisesEdits = outcomes.Any(TeamLibraryModel.LeavesEditsWaiting);
        }

        if (outcomes.Any(outcome => outcome is TeamPublishOutcome.Conflicts))
        {
            await TeamDialogs.ResolveConflictsAsync(this, _workbench).ConfigureAwait(true);
        }
    }

    // What a publish or an edit of a team's copy did; what both sides changed is settled next.
    internal async Task ShowTeamOutcomeAsync(TeamPublishOutcome outcome)
    {
        ArgumentNullException.ThrowIfNull(outcome);
        if (outcome is TeamPublishOutcome.Cancelled)
        {
            return;
        }

        if (outcome is TeamPublishOutcome.Failed failed)
        {
            CrashLog.Note("team publish", failed.Code);
        }

        ShowMessage(TeamText.Outcome(outcome), outcome switch
        {
            TeamPublishOutcome.Published or TeamPublishOutcome.Unchanged => InfoBarSeverity.Success,
            TeamPublishOutcome.Queued or TeamPublishOutcome.PublishedWithoutPasswords or TeamPublishOutcome.Waiting
                or TeamPublishOutcome.NeedsEncryption or TeamPublishOutcome.NoVaultKey => InfoBarSeverity.Warning,
            TeamPublishOutcome.Conflicts => InfoBarSeverity.Informational,
            _ => InfoBarSeverity.Error,
        });
        _messagePromisesEdits = TeamLibraryModel.LeavesEditsWaiting(outcome);
        if (outcome is TeamPublishOutcome.Conflicts)
        {
            await TeamDialogs.ResolveConflictsAsync(this, _workbench).ConfigureAwait(true);
        }
    }

    // As macOS offers it: None and each colour a connection can take, the group's own checked.
    private MenuFlyoutSubItem GroupColorMenu(ConnectionGroup group)
    {
        var menu = new MenuFlyoutSubItem
        {
            Text = Strings.Get("MenuGroupColor"),
            Icon = new SymbolIcon(Symbol.FontColor),
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(menu, "GroupColorMenu");
        foreach (var color in GroupColors)
        {
            var choice = new RadioMenuFlyoutItem
            {
                Text = Strings.Get(color.Length == 0 ? "ColorNone" : "Color_" + color),
                GroupName = "GroupColor",
                IsChecked = string.Equals(group.Color ?? string.Empty, color, StringComparison.Ordinal),
            };
            if (color.Length > 0)
            {
                var icon = new SymbolIcon(Symbol.Folder);
                EngineIcons.Tint(icon, color);
                choice.Icon = icon;
            }

            var picked = color.Length == 0 ? null : color;
            choice.Click += async (_, _) =>
                await Write(() => _workbench.Library.SetGroupColorAsync(group.Id, picked)).ConfigureAwait(true);
            menu.Items.Add(choice);
        }

        return menu;
    }

    private MenuFlyoutSubItem MoveMenu(IReadOnlyList<SavedConnection> targets)
    {
        var move = new MenuFlyoutSubItem { Text = Strings.Get("MenuMoveToGroup"), Icon = new SymbolIcon(Symbol.MoveToFolder) };
        FillMoveMenu(move.Items, targets);
        return move;
    }

    private void FillMoveMenu(IList<MenuFlyoutItemBase> items, IReadOnlyList<SavedConnection> targets)
    {
        items.Clear();
        AddItem(items, "MenuNoGroup", null, async () => await Move(targets, null).ConfigureAwait(true), targets.All(target => target.GroupId is null));
        var groups = _snapshot.Groups.ToDictionary(group => group.Id);
        foreach (var group in _snapshot.Groups)
        {
            var target = group.Id;
            var entry = new MenuFlyoutItem
            {
                Text = LibraryTree.GroupPath(group.Id, groups) ?? group.Name,
                IsEnabled = targets.Any(connection => connection.GroupId != group.Id),
            };
            entry.Click += async (_, _) => await Move(targets, target).ConfigureAwait(true);
            items.Add(entry);
        }
    }

    private MenuFlyoutSubItem TagMenu(IReadOnlyList<SavedConnection> targets)
    {
        var menu = new MenuFlyoutSubItem { Text = Strings.Get("MenuTags"), Icon = new SymbolIcon(Symbol.Tag) };
        var ids = Ids(targets);
        foreach (var tag in _snapshot.Tags)
        {
            var tagged = targets.All(target => target.Tags.Contains(tag.Id));
            var entry = new ToggleMenuFlyoutItem { Text = tag.Name, IsChecked = tagged, Icon = TagIcon(tag) };
            entry.Click += async (_, _) =>
                await Write(() => _workbench.Library.TagAsync(ids, tag.Id, !tagged)).ConfigureAwait(true);
            menu.Items.Add(entry);
        }

        if (_snapshot.Tags.Count > 0)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
        }

        AddItem(menu.Items, "MenuNewTag", Symbol.Add, async () => await NewTagAsync(ids).ConfigureAwait(true));
        return menu;
    }

    private SymbolIcon TagIcon(ConnectionTag tag)
    {
        var icon = new SymbolIcon(Symbol.Tag);
        if (EngineIcons.Brush(ActualTheme, tag.Color) is { } brush)
        {
            icon.Foreground = brush;
        }

        return icon;
    }

    private void OnTagsMenuOpening(object sender, object e)
    {
        TagsMenu.Items.Clear();
        foreach (var tag in _snapshot.Tags)
        {
            var entry = new MenuFlyoutSubItem { Text = tag.Name, Icon = TagIcon(tag) };
            AddItem(entry.Items, "MenuRename", Symbol.Rename, async () => await RenameTagAsync(tag).ConfigureAwait(true));
            var colors = new MenuFlyoutSubItem { Text = Strings.Get("MenuTagColor"), Icon = new SymbolIcon(Symbol.FontColor) };
            foreach (var color in TagColors)
            {
                var choice = new RadioMenuFlyoutItem
                {
                    Text = Strings.Get("Color_" + color),
                    GroupName = "TagColor",
                    IsChecked = tag.Color == color,
                };
                choice.Click += async (_, _) =>
                    await Write(() => _workbench.Library.UpdateTagAsync(tag.Id, tag.Name, color)).ConfigureAwait(true);
                colors.Items.Add(choice);
            }

            entry.Items.Add(colors);
            entry.Items.Add(new MenuFlyoutSeparator());
            AddItem(entry.Items, "MenuDelete", Symbol.Delete, async () => await DeleteTagAsync(tag).ConfigureAwait(true));
            TagsMenu.Items.Add(entry);
        }

        if (_snapshot.Tags.Count > 0)
        {
            TagsMenu.Items.Add(new MenuFlyoutSeparator());
        }

        AddItem(TagsMenu.Items, "MenuNewTag", Symbol.Add, async () => await NewTagAsync([]).ConfigureAwait(true));
    }

    private static void AddItem(MenuFlyout menu, string text, Symbol? icon, Action action) =>
        AddItem(menu.Items, text, icon, action);

    private static void AddItem(IList<MenuFlyoutItemBase> items, string text, Symbol? icon, Action action, bool disabled = false)
    {
        var item = new MenuFlyoutItem { Text = Strings.Get(text), IsEnabled = !disabled };
        if (icon is { } symbol)
        {
            item.Icon = new SymbolIcon(symbol);
        }

        item.Click += (_, _) => action();
        items.Add(item);
    }

    private static List<Guid> Ids(IEnumerable<SavedConnection> connections) =>
        [.. connections.Where(connection => connection.Id is not null).Select(connection => connection.Id!.Value).Distinct()];

    private Task Move(IReadOnlyList<SavedConnection> connections, Guid? group) =>
        Write(() => _workbench.Library.MoveToGroupAsync(Ids(connections), group));

    private void Connect(IReadOnlyList<SavedConnection> connections)
    {
        foreach (var connection in connections)
        {
            _shell.Connect(connection);
        }
    }

    private async Task Write(Func<Task> change)
    {
        try
        {
            await change().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
        }

        _workbench.NotifyLibraryChanged();
    }

    // Leaving asks first, as on the Mac; each device keeps its own passwords, so the others lose none.
    private async Task SetLocalOnlyAsync(List<SavedConnection> connections, bool localOnly)
    {
        if (localOnly)
        {
            var dialog = new ContentDialog
            {
                XamlRoot = XamlRoot,
                RequestedTheme = ActualTheme,
                Title = Strings.Get("ExcludeFromSyncTitle"),
                Content = new TextBlock
                {
                    Text = Strings.Plural("ExcludeFromSyncMessage", connections.Count, connections.Count),
                    TextWrapping = TextWrapping.Wrap,
                },
                PrimaryButtonText = Strings.Get("ExcludeFromSyncButton"),
                CloseButtonText = Strings.Get("Cancel"),
                DefaultButton = ContentDialogButton.Close,
            };
            if (await WindowDialogs.ShowAsync(dialog, this) != ContentDialogResult.Primary)
            {
                return;
            }
        }

        await Write(() => _workbench.Library.SetLocalOnlyAsync(Ids(connections), localOnly)).ConfigureAwait(true);
    }

    // As macOS does, the form opens on the copy, which sits right after its original.
    private async Task DuplicateAsync(SavedConnection connection)
    {
        if (connection.Id is not { } id)
        {
            return;
        }

        SavedConnection copy;
        try
        {
            var name = CopyName.For(
                connection.Name,
                _snapshot.Connections.Select(saved => saved.Name),
                Strings.Get("CopyNamePattern"),
                Strings.Get("CopyNameNumberedPattern"));
            copy = await _workbench.Library.DuplicateAsync(id, name).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            ShowMessage(Strings.Format("DuplicateFailed", Strings.Error(exception.Error)), InfoBarSeverity.Error);
            return;
        }
        finally
        {
            _workbench.NotifyLibraryChanged();
        }

        // As listed, since a save hands back no Local only, which the copy keeps from its original.
        try
        {
            var listed = await _workbench.Library.GetSnapshotAsync().ConfigureAwait(true);
            copy = listed.Connections.FirstOrDefault(connection => connection.Id == copy.Id) ?? copy;
        }
        catch (TableProException exception)
        {
            CrashLog.Note("duplicate read back", exception.Code);
        }

        _shell.EditConnection(copy);
    }

    // The file is the one Import reads: what the active project shows, or the whole library, and no password.
    public async Task ExportConnectionsAsync()
    {
        if (XamlRoot is not { } root)
        {
            return;
        }

        var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = Strings.Get("ExportConnectionsFileName"),
        };
        picker.FileTypeChoices.Add(Strings.Get("ConnectionsFileType"), [".json"]);
        var result = await picker.PickSaveFileAsync();
        if (result is null)
        {
            return;
        }

        try
        {
            var count = await _workbench.Library.ExportAsync(result.Path, _snapshot.Scope).ConfigureAwait(true);
            ShowMessage(Strings.Plural("ExportConnectionsDone", count, count), InfoBarSeverity.Success);
        }
        catch (TableProException exception)
        {
            ShowMessage(Strings.Format("ExportConnectionsFailed", Strings.Error(exception.Error)), InfoBarSeverity.Error);
        }
    }

    private async Task DeleteConnectionsAsync(List<SavedConnection> connections)
    {
        if (connections.Count == 0)
        {
            return;
        }

        // As Linux offers it: the runs stay unless asked, and then show only under all connections.
        var history = new CheckBox
        {
            Content = Strings.Plural("DeleteHistoryChoice", connections.Count, connections.Count),
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(history, "DeleteHistoryCheckBox");
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = connections is [var single]
                ? Strings.Format("DeleteConnectionTitle", single.Name)
                : Strings.Plural("DeleteConnectionsTitle", connections.Count, connections.Count),
            Content = new StackPanel
            {
                Spacing = 12,
                Children =
                {
                    new TextBlock
                    {
                        Text = Strings.Plural("DeleteConnectionsMessage", connections.Count, connections.Count),
                        TextWrapping = TextWrapping.Wrap,
                    },
                    history,
                },
            },
            PrimaryButtonText = Strings.Get("DeleteButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await WindowDialogs.ShowAsync(dialog, this) != ContentDialogResult.Primary)
        {
            return;
        }

        var deleteHistory = history.IsChecked == true;
        var cleanup = new DeletedConnectionCleanup();
        await Write(async () =>
        {
            foreach (var id in Ids(connections))
            {
                await _workbench.Library.DeleteAsync(id).ConfigureAwait(true);
                await _workbench.PurgeDeletedAsync(id, deleteHistory, cleanup).ConfigureAwait(true);
            }
        }).ConfigureAwait(true);
        if (!cleanup.IsClean)
        {
            ShowMessage(string.Join(' ', LeftBehind(cleanup)), InfoBarSeverity.Warning);
        }
    }

    // The dialog promised they leave the PC, so what stayed is said, as Linux reports a failed purge.
    private static IEnumerable<string> LeftBehind(DeletedConnectionCleanup cleanup)
    {
        var count = Math.Max(cleanup.SavedQueriesKept, cleanup.HistoryKept);
        if (count > 0)
        {
            yield return Strings.Plural(
                cleanup.HistoryKept == 0 ? "DeleteKeptSavedQueries"
                    : cleanup.SavedQueriesKept == 0 ? "DeleteKeptHistory"
                    : "DeleteKeptBoth",
                count,
                count);
        }

        if (cleanup.TablesKept > 0)
        {
            yield return count > 0
                ? Strings.Get("DeleteKeptTablesToo")
                : Strings.Plural("DeleteKeptTables", cleanup.TablesKept, cleanup.TablesKept);
        }
    }

    private async Task DeleteGroupAsync(ConnectionGroup group)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Format("DeleteGroupTitle", group.Name),
            Content = Strings.Get("DeleteGroupMessage"),
            PrimaryButtonText = Strings.Get("DeleteButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await WindowDialogs.ShowAsync(dialog, this) == ContentDialogResult.Primary)
        {
            await Write(() => _workbench.Library.DeleteGroupAsync(group.Id)).ConfigureAwait(true);
        }
    }

    private async Task DeleteTagAsync(ConnectionTag tag)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Format("DeleteTagTitle", tag.Name),
            Content = Strings.Get("DeleteTagMessage"),
            PrimaryButtonText = Strings.Get("DeleteButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await WindowDialogs.ShowAsync(dialog, this) == ContentDialogResult.Primary)
        {
            await Write(() => _workbench.Library.DeleteTagAsync(tag.Id)).ConfigureAwait(true);
        }
    }

    private Task NewGroupAsync(Guid? parent) =>
        AskNameAsync(
            Strings.Get("NewGroupTitle"),
            string.Empty,
            Strings.Get("CreateButton"),
            name => _workbench.Library.CreateGroupAsync(name, parent, _snapshot.Scope));

    private Task NewTagAsync(List<Guid> connections)
    {
        var color = TagColors.FirstOrDefault(color => _snapshot.Tags.All(tag => tag.Color != color))
            ?? TagColors[_snapshot.Tags.Count % TagColors.Length];
        return AskNameAsync(
            Strings.Get("NewTagTitle"),
            string.Empty,
            Strings.Get("CreateButton"),
            async name =>
            {
                var tag = await _workbench.Library.CreateTagAsync(name, color).ConfigureAwait(true);
                if (connections.Count > 0)
                {
                    await _workbench.Library.TagAsync(connections, tag.Id, tagged: true).ConfigureAwait(true);
                }
            });
    }

    private Task RenameTagAsync(ConnectionTag tag) =>
        AskNameAsync(
            Strings.Get("RenameTagTitle"),
            tag.Name,
            Strings.Get("RenameButton"),
            name => _workbench.Library.UpdateTagAsync(tag.Id, name, tag.Color));

    private async Task AskNameAsync(string title, string name, string action, Func<string, Task> apply)
    {
        var box = new TextBox
        {
            Header = Strings.Get("GroupNameHeader"),
            Text = name,
            SelectionStart = 0,
            SelectionLength = name.Length,
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(box, "NameDialogBox");
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = title,
            Content = box,
            PrimaryButtonText = action,
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try
            {
                await apply(box.Text).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                args.Cancel = true;
                FieldMessage.Show(box, Strings.Error(exception.Error));
            }
            finally
            {
                deferral.Complete();
            }
        };
        if (await WindowDialogs.ShowAsync(dialog, this) == ContentDialogResult.Primary)
        {
            _workbench.NotifyLibraryChanged();
        }
    }

    private void StartRename(LibraryItem item)
    {
        if (!item.CanRename || Selecting)
        {
            return;
        }

        if (_renaming is { } previous)
        {
            previous.IsRenaming = false;
        }

        _renaming = item;
        item.IsRenaming = true;
        ConnectionTree.UpdateLayout();
        if (ConnectionTree.ContainerFromItem(item) is TreeViewItem row && Descendant<TextBox>(row) is { } box)
        {
            box.Text = item.Title;
            box.Focus(FocusState.Keyboard);
            box.SelectAll();
        }
    }

    private async void OnRenameKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.Enter:
                e.Handled = true;
                await FinishRenameAsync((TextBox)sender, save: true).ConfigureAwait(true);
                break;
            case VirtualKey.Escape:
                e.Handled = true;
                await FinishRenameAsync((TextBox)sender, save: false).ConfigureAwait(true);
                break;
            default:
                break;
        }
    }

    private async void OnRenameLostFocus(object sender, RoutedEventArgs e) =>
        await FinishRenameAsync((TextBox)sender, save: true).ConfigureAwait(true);

    private async Task FinishRenameAsync(TextBox box, bool save)
    {
        if (_renaming is not { } item)
        {
            return;
        }

        _renaming = null;
        if (box.FocusState != FocusState.Unfocused)
        {
            // Before the box goes, and the focus with it.
            FocusRow(item);
        }

        item.IsRenaming = false;
        var name = box.Text.Trim();
        if (!save || name.Length == 0 || name == item.Title)
        {
            CatchUp();
            return;
        }

        try
        {
            if (item.Node.Group is { } group)
            {
                await _workbench.Library.RenameGroupAsync(group.Id, name).ConfigureAwait(true);
            }
            else if (item.Node.Id is { } id)
            {
                await _workbench.Library.RenameAsync(id, name).ConfigureAwait(true);
            }
        }
        catch (TableProException exception)
        {
            ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
            CatchUp();
            return;
        }

        _workbench.NotifyLibraryChanged();
    }

    private void FocusRow(LibraryItem item)
    {
        if (ConnectionTree.ContainerFromItem(item) is TreeViewItem row)
        {
            row.Focus(FocusState.Keyboard);
        }
    }

    private void OnSelectMode(object sender, RoutedEventArgs e) => SetSelecting(SelectButton.IsChecked == true);

    private void SetSelecting(bool selecting)
    {
        if (_renaming is { } item)
        {
            item.IsRenaming = false;
            _renaming = null;
            CatchUp();
        }

        _selection.Clear();
        SelectButton.IsChecked = selecting;
        RowBoxes.Show(ConnectionTree, selecting);
        foreach (var command in new UIElement[] { SelectionConnectButton, SelectionFavoriteButton, SelectionMoveButton, SelectionDeleteButton })
        {
            command.Visibility = selecting ? Visibility.Visible : Visibility.Collapsed;
        }

        SyncChecks();
        UpdateSelectionCommands();
    }

    private void OnLibrarySelectionChanged(TreeView sender, TreeViewSelectionChangedEventArgs args)
    {
        if (Selecting && !_checking)
        {
            _selection.Apply(Rows(args.AddedItems), Rows(args.RemovedItems));
            SyncChecks();
        }

        UpdateSelectionCommands();
    }

    private static IEnumerable<LibraryNode> Rows(IEnumerable<object> items) =>
        items.OfType<LibraryItem>().Select(item => item.Node);

    // Through the tree's nodes, since a row scrolled away or under a folded section has no container to check.
    private void SyncChecks()
    {
        if (!Selecting)
        {
            return;
        }

        foreach (var node in Nodes(ConnectionTree.RootNodes))
        {
            if (node.Content is LibraryItem { Node.Kind: LibraryNodeKind.Connection or LibraryNodeKind.TeamConnection } item)
            {
                Check(node, _selection.IsChecked(item.Node));
            }
        }
    }

    private void Check(TreeViewNode node, bool isChecked)
    {
        var selected = ConnectionTree.SelectedNodes;
        if (isChecked == selected.Contains(node))
        {
            return;
        }

        _checking = true;
        try
        {
            if (isChecked)
            {
                selected.Add(node);
            }
            else
            {
                selected.Remove(node);
            }
        }
        finally
        {
            _checking = false;
        }
    }

    private static IEnumerable<TreeViewNode> Nodes(IEnumerable<TreeViewNode> nodes) =>
        nodes.SelectMany(node => Nodes(node.Children).Prepend(node));

    private void UpdateSelectionCommands()
    {
        var any = Selecting && SelectedConnections().Count > 0;
        foreach (var command in new Control[] { SelectionConnectButton, SelectionFavoriteButton, SelectionMoveButton })
        {
            command.IsEnabled = any;
        }

        SelectionDeleteButton.IsEnabled = Selecting && !_selection.IsMixed
            && (any || TeamConnections.CanDelete(SelectedTeamRows()));
    }

    private List<SavedConnection> SelectedConnections() => [.. _selection.Connections(_snapshot)];

    private IReadOnlyList<TeamConnectionRow> SelectedTeamRows() => _selection.TeamRows(_shownTeamRows);

    private async Task DeleteSelectedAsync()
    {
        if (_selection.IsMixed)
        {
            return;
        }

        var rows = SelectedTeamRows();
        if (rows.Count == 0)
        {
            await DeleteConnectionsAsync(SelectedConnections()).ConfigureAwait(true);
        }
        else if (TeamConnections.CanDelete(rows))
        {
            await DeleteTeamRowsAsync(rows).ConfigureAwait(true);
        }
    }

    private void OnConnectSelected(object sender, RoutedEventArgs e) => Connect(SelectedConnections());

    private async void OnFavoriteSelected(object sender, RoutedEventArgs e) =>
        await Write(() => _workbench.Library.AddFavoritesAsync(Ids(SelectedConnections()))).ConfigureAwait(true);

    private void OnSelectionMoveOpening(object sender, object e) =>
        FillMoveMenu(SelectionMoveMenu.Items, SelectedConnections());

    private async void OnDeleteSelected(object sender, RoutedEventArgs e) =>
        await DeleteSelectedAsync().ConfigureAwait(true);

    private void OnDragItemsStarting(TreeView sender, TreeViewDragItemsStartingEventArgs args)
    {
        if (args.Items.OfType<LibraryItem>().FirstOrDefault() is not { CanDrag: true } item || _renaming is not null)
        {
            args.Cancel = true;
            return;
        }

        List<LibraryNode> nodes = Selecting && ConnectionTree.SelectedItems.Contains(item)
            ? ConnectionTree.SelectedItems.OfType<LibraryItem>()
                .Where(selected => selected.CanDrag)
                .Select(selected => selected.Node)
                .DistinctBy(node => (node.Kind, node.Id))
                .ToList()
            : [item.Node];
        _dragging = nodes;
        args.Data.RequestedOperation = DataPackageOperation.Move;
        args.Data.SetText(string.Join(Environment.NewLine, nodes.Select(node => node.Title)));
    }

    private void OnDragItemsCompleted(TreeView sender, TreeViewDragItemsCompletedEventArgs args)
    {
        _dragging = null;
        CatchUp();
    }

    private void OnRowDragOver(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (_dragging is not { } dragging || RowItem(sender) is not { } target
            || LibraryDrop.Resolve(dragging, target.Node, _snapshot.Groups) is not { } drop)
        {
            e.AcceptedOperation = DataPackageOperation.None;
            return;
        }

        e.AcceptedOperation = DataPackageOperation.Move;
        e.DragUIOverride.Caption = drop switch
        {
            LibraryDrop.AddFavorites => Strings.Get("DropAddFavorites"),
            LibraryDrop.MoveConnections { Before: not null } => Strings.Format("DropBefore", target.Title),
            _ => Strings.Format("DropInto", target.Title),
        };
        e.DragUIOverride.IsCaptionVisible = true;
        e.DragUIOverride.IsGlyphVisible = false;
    }

    private void OnRowDragLeave(object sender, DragEventArgs e) => e.Handled = true;

    private async void OnRowDrop(object sender, DragEventArgs e)
    {
        e.Handled = true;
        var dragging = _dragging;
        _dragging = null;
        if (dragging is null || RowItem(sender) is not { } target
            || LibraryDrop.Resolve(dragging, target.Node, _snapshot.Groups) is not { } drop)
        {
            return;
        }

        // The rows dropped are shown where they went.
        _reveal = target.Node.Kind == LibraryNodeKind.Group ? target.Node.Key : null;
        if (_reveal is { } key)
        {
            _collapsed.Remove(key);
        }

        await Write(() => drop switch
        {
            LibraryDrop.AddFavorites favorites => _workbench.Library.AddFavoritesAsync(favorites.Ids, favorites.Before),
            LibraryDrop.MoveConnections move => _workbench.Library.MoveToGroupAsync(move.Ids, move.Group, move.Before),
            LibraryDrop.MoveGroups groups => MoveGroupsAsync(groups),
            _ => Task.CompletedTask,
        }).ConfigureAwait(true);
    }

    private async Task MoveGroupsAsync(LibraryDrop.MoveGroups drop)
    {
        await _workbench.Library.MoveGroupsAsync(drop.Ids, drop.Parent).ConfigureAwait(true);
        if (drop.Connections.Count > 0)
        {
            await _workbench.Library.MoveToGroupAsync(drop.Connections, drop.Parent).ConfigureAwait(true);
        }
    }

    private static LibraryItem? RowItem(object sender) =>
        sender is FrameworkElement { DataContext: LibraryItem item } ? item : null;

    private void OnNewConnection(object sender, RoutedEventArgs e) => _shell.NewConnection();

    // As macOS's Import from URL, a URL already on the clipboard is filled in.
    private async void OnHomeUrlFlyoutOpened(object sender, object e)
    {
        FieldMessage.Clear(HomeUrlBox);
        HomeUrlBox.Focus(FocusState.Programmatic);
        if (HomeUrlBox.Text.Length == 0 && PastedUrl.In(await ReadClipboardAsync().ConfigureAwait(true)) is { } url
            && HomeUrlBox.Text.Length == 0)
        {
            HomeUrlBox.Text = url;
            HomeUrlBox.SelectAll();
        }
    }

    private void OnHomeUrlKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            e.Handled = true;
            ContinueFromUrl();
        }
    }

    private void OnHomeUrlContinue(object sender, RoutedEventArgs e) => ContinueFromUrl();

    private void ContinueFromUrl()
    {
        if (StartFromUrl(HomeUrlBox.Text.Trim()) is { } error)
        {
            FieldMessage.Show(HomeUrlBox, error);
            return;
        }

        HomeUrlBox.Text = string.Empty;
        HomeUrlFlyout.Hide();
    }

    // Ctrl+V while the page shows, outside a text box, a dialog or a menu, opens the form on a URL the clipboard holds.
    private async void OnPasteInvoked(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (_renaming is not null || XamlRoot is not { } root)
        {
            return;
        }

        var focused = FocusManager.GetFocusedElement(root) as DependencyObject;
        if (focused is TextBox or PasswordBox or RichEditBox || InPopup(focused, root))
        {
            return;
        }

        args.Handled = true;
        if (PastedUrl.In(await ReadClipboardAsync().ConfigureAwait(true)) is { } url && StartFromUrl(url) is { } error)
        {
            ShowMessage(error, InfoBarSeverity.Error);
        }
    }

    // An element of a dialog or a flyout sits in a popup, so its ancestors do not include the window's content.
    private static bool InPopup(DependencyObject? element, XamlRoot root)
    {
        if (element is null)
        {
            return false;
        }

        for (var node = element; node is not null; node = VisualTreeHelper.GetParent(node))
        {
            if (ReferenceEquals(node, root.Content))
            {
                return false;
            }
        }

        return true;
    }

    // Null once the form opens; otherwise why the URL cannot start a connection.
    private string? StartFromUrl(string text)
    {
        try
        {
            var parsed = TableProCore.ParseConnectionUrl(text);
            if (_workbench.Engine(parsed.EngineId) is not { } engine)
            {
                return Strings.Get("Error_url_unknown_scheme");
            }

            // The core parses a lone surrogate as U+FFFD, so a path the URL names, a file engine's database or a
            // server's TLS file, would come back as another file. The URL is not shown, as it can hold a password.
            if (!Utf8Text.CanEncode(text))
            {
                return Strings.Get("UrlNotText");
            }

            _shell.NewConnection(ConnectionDraft.FromUrl(parsed, engine, text));
            return null;
        }
        catch (TableProException exception)
        {
            return Strings.Error(exception.Error);
        }
    }

    // Null when the clipboard holds no text or does not answer. A program holding it open, as Remote Desktop's
    // clipboard copy does after each change, makes a read throw for a moment, so it is tried again.
    private static async Task<string?> ReadClipboardAsync()
    {
        for (var attempt = 1; ; attempt++)
        {
            try
            {
                var content = Clipboard.GetContent();
                return content.Contains(StandardDataFormats.Text) ? await content.GetTextAsync() : null;
            }
            catch (COMException) when (attempt < 5)
            {
                await Task.Delay(20).ConfigureAwait(true);
            }
            catch (COMException)
            {
                return null;
            }
        }
    }

    private async void OnOpenFile(object sender, RoutedEventArgs e) => await _shell.OpenFileAsync().ConfigureAwait(true);

    private async void OnImport(object sender, RoutedEventArgs e) => await _shell.ImportAsync().ConfigureAwait(true);

    private async void OnImportFromApp(object sender, RoutedEventArgs e) =>
        await _shell.ImportFromAppAsync().ConfigureAwait(true);

    private async void OnExportConnections(object sender, RoutedEventArgs e) => await ExportConnectionsAsync().ConfigureAwait(true);

    private void OnSetupGuide(object sender, RoutedEventArgs e) => SetupGuideRequested?.Invoke(this, EventArgs.Empty);

    private async void OnNewGroup(object sender, RoutedEventArgs e) => await NewGroupAsync(null).ConfigureAwait(true);

    private void OnSettings(object sender, RoutedEventArgs e) => _shell.ShowSettings();

    private void OnAccountChanged(object? sender, EventArgs e) => ShowSupportLink();

    private void ShowSupportLink() =>
        SupportLink.Visibility = SupportPrompt.Shows(_workbench.HasPaid) ? Visibility.Visible : Visibility.Collapsed;

    private async void OnSupportLink(object sender, RoutedEventArgs e) =>
        await _shell.ShowSupportAsync(SupportReferrer.Welcome).ConfigureAwait(true);

    private static T? Descendant<T>(DependencyObject root)
        where T : DependencyObject
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if (child is T found && (found is not UIElement element || element.Visibility == Visibility.Visible))
            {
                return found;
            }

            if (Descendant<T>(child) is { } deeper)
            {
                return deeper;
            }
        }

        return null;
    }

    private static IEnumerable<LibraryItem> Flatten(IEnumerable<LibraryItem> items) =>
        items.SelectMany(item => Flatten(item.Children).Prepend(item));

    private sealed record TreePlace(string? Selected, RowFocus? Focus);
}
