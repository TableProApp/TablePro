using Microsoft.UI.Xaml;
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

internal sealed class TabManager : IWorkspaceTabsView<TabViewItem>
{
    private readonly TabView _strip;
    private readonly WorkspaceTabs<TabViewItem> _tabs;
    private readonly WorkspaceView _owner;
    private readonly Dictionary<TabViewItem, ITabContent> _contents = new();

    private TabRename? _renaming;
    private TabViewItem? _pressedTab;
    private Windows.Foundation.Point _stripOrigin;

    internal TabManager(TabView strip, WorkspaceView owner)
    {
        _strip = strip;
        _owner = owner;
        _tabs = new WorkspaceTabs<TabViewItem>(this);
        _tabs.Emptied += (_, _) => Emptied?.Invoke(this, EventArgs.Empty);
        _tabs.ClosingChanged += (_, _) => ClosingChanged?.Invoke(this, EventArgs.Empty);
    }

    internal event EventHandler? Emptied;

    internal event EventHandler? ClosingChanged;

    internal event EventHandler? CommandsChanged;

    internal event EventHandler? SessionChanged;

    internal event Action<TabViewItem>? TabAttaching;

    internal event Action<TabViewItem, bool>? TabDetaching;

    internal event EventHandler? RenameFinished;

    internal TabView Strip => _strip;

    internal int Count => OwnItems().Count();

    internal int ClosedCount => _tabs.ClosedCount;

    internal bool AnyRunning => _tabs.AnyRunning;

    internal bool IsClosing => _tabs.IsClosing;

    internal TabViewItem? SelectedItem
    {
        get => _strip.SelectedItem is TabViewItem item && IsOwn(item) ? item : null;
        // Asked for by name, so its connection comes to the front with it.
        set => _strip.SelectedItem = value;
    }

    internal int SelectedIndex
    {
        get
        {
            if (_strip.SelectedItem is not TabViewItem item || !IsOwn(item))
            {
                return -1;
            }

            return OwnItems().TakeWhile(own => !ReferenceEquals(own, item)).Count();
        }
        set
        {
            var items = OwnItems().ToList();
            if (value >= 0 && value < items.Count)
            {
                Choose(items[value]);
            }
        }
    }

    internal ITabContent? ActiveContent
    {
        get
        {
            if (_strip.SelectedItem is TabViewItem item && IsOwn(item))
            {
                return ContentOf(item);
            }

            return null;
        }
    }

    internal IEnumerable<TabViewItem> TabItems => OwnItems();

    internal ITabContent? ContentOf(TabViewItem item) =>
        _contents.TryGetValue(item, out var content) ? content : null;

    internal TabViewItem AddTab(ITabContent content, IconSource icon, int? index = null)
    {
        var item = new TabViewItem
        {
            Header = content.Title,
            IconSource = icon,
        };
        _contents[item] = content;
        Take(item, content, index);
        return item;
    }

    internal void Take(TabViewItem item, ITabContent content, int? index = null)
    {
        _contents[item] = content;
        item.Tag = _owner;
        item.ContextRequested += OnTabContextRequested;
        item.KeyDown += OnTabKeyDown;
        item.DoubleTapped += OnTabDoubleTapped;
        content.StateChanged += OnTabStateChanged;
        if (content.Editor is { } editor)
        {
            editor.TextChanged += OnEditorTextChanged;
            editor.FoldsChanged += OnEditorFoldsChanged;
        }

        TabAttaching?.Invoke(item);

        ShowHeader(item);
        var ownItems = OwnItems().ToList();
        if (index is { } at && at >= 0 && at <= ownItems.Count)
        {
            var globalIndex = at < ownItems.Count
                ? _strip.TabItems.IndexOf(ownItems[at])
                : FindInsertionPoint();
            _strip.TabItems.Insert(globalIndex, item);
        }
        else
        {
            var insertAt = FindInsertionPoint();
            _strip.TabItems.Insert(insertAt, item);
        }

        Choose(item);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    // A connection that connects behind another keeps its choice until it comes to the front.
    private void Choose(TabViewItem item)
    {
        if (_owner.Host?.Shows(_owner) == true)
        {
            _strip.SelectedItem = item;
        }
        else
        {
            _owner.RememberTab(item);
        }
    }

    internal void Release(TabViewItem item) => Release(item, closed: false);

    private void Release(TabViewItem item, bool closed)
    {
        if (ReferenceEquals(_renaming?.Item, item))
        {
            FinishRename(commit: !closed, focus: false);
        }

        if (ReferenceEquals(_pressedTab, item))
        {
            _pressedTab = null;
        }

        item.ContextRequested -= OnTabContextRequested;
        item.KeyDown -= OnTabKeyDown;
        item.DoubleTapped -= OnTabDoubleTapped;
        if (ContentOf(item) is { } content)
        {
            content.StateChanged -= OnTabStateChanged;
            if (content.Editor is { } editor)
            {
                editor.TextChanged -= OnEditorTextChanged;
                editor.FoldsChanged -= OnEditorFoldsChanged;
            }
        }

        TabDetaching?.Invoke(item, closed);

        _owner.Host?.RemoveTabs([item]);
        _contents.Remove(item);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    internal int IndexOf(TabViewItem item)
    {
        var index = 0;
        foreach (var own in OwnItems())
        {
            if (ReferenceEquals(own, item))
            {
                return index;
            }

            index++;
        }

        return -1;
    }

    internal void ClearAll()
    {
        var items = OwnItems().ToList();
        _owner.Host?.RemoveTabs(items);
        foreach (var item in items)
        {
            _contents.Remove(item);
        }
    }

    // The strip shows every connection's tabs, and a close keeps to this one's, so the menu names it among others.
    private string BulkCloseText(string key) =>
        _strip.TabItems.OfType<TabViewItem>().All(IsOwn)
            ? Strings.Get(key)
            : Strings.Format(key + "In", _owner.ConnectionTitle);

    private bool IsOwn(TabViewItem item) => ReferenceEquals(item.Tag, _owner);

    private IEnumerable<TabViewItem> OwnItems() =>
        _strip.TabItems.OfType<TabViewItem>().Where(IsOwn);

    private int FindInsertionPoint()
    {
        var last = OwnItems().LastOrDefault();
        if (last is null)
        {
            return _strip.TabItems.Count;
        }

        return _strip.TabItems.IndexOf(last) + 1;
    }

    internal Task CloseAsync(TabViewItem item)
    {
        if (ReferenceEquals(_renaming?.Item, item))
        {
            FinishRename(commit: false, focus: false);
        }

        return _tabs.CloseAsync(item);
    }

    internal Task DiscardAsync(TabViewItem item) => _tabs.DiscardAsync(item);

    internal ClosedTab? TakeClosed() => _tabs.TakeClosed();

    internal void KeepClosed(IReadOnlyList<SessionTab> tabs) => _tabs.KeepClosed(tabs);

    internal bool HasUnconfirmed(ISet<IWorkspaceTab> confirmed) => _tabs.HasUnconfirmed(confirmed);

    internal PendingWork Pending() => _tabs.Pending();

    internal bool HasDatabaseChanges => _tabs.HasDatabaseChanges;

    internal Task RestoreAsync(Func<Task> restore, PendingCatalogChanges pending) => _tabs.RestoreAsync(restore, pending);

    internal IReadOnlyList<IWorkspaceTab> RunningQueries() => _tabs.RunningQueries();

    internal Task<bool> ConfirmCloseAsync(ISet<IWorkspaceTab> confirmed, bool offerSave = true) =>
        _tabs.ConfirmCloseAsync(confirmed, offerSave);

    internal Task CloseAllAsync(bool keepClosed) => _tabs.CloseAllAsync(keepClosed);

    internal TabViewItem? FindByContent(object content) =>
        OwnItems().FirstOrDefault(item => ReferenceEquals(ContentOf(item), content));

    internal TabViewItem? FindByContent<T>(Func<T, bool> predicate) where T : class =>
        OwnItems().FirstOrDefault(item => ContentOf(item) is T typed && predicate(typed));

    internal void ShowHeader(TabViewItem item)
    {
        if (ContentOf(item) is not ITabContent content)
        {
            return;
        }

        var dirty = content is QueryTabView { IsDirty: true };
        if (!ReferenceEquals(_renaming?.Item, item))
        {
            item.Header = dirty ? Strings.Format("TabTitleUnsaved", content.Title) : content.Title;
        }

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(item, content.Title);
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetItemStatus(
            item, dirty ? Strings.Get("TabUnsavedStatus") : string.Empty);
    }

    internal void UpdateIconColors(ElementTheme theme, Func<IPaneContent, SolidColorBrush?> brushOf)
    {
        foreach (var item in OwnItems())
        {
            if (ContentOf(item) is not IPaneContent pane)
            {
                continue;
            }

            var brush = brushOf(pane);
            switch (item.IconSource)
            {
                case SymbolIconSource symbol:
                    if (brush is not null)
                    {
                        symbol.Foreground = brush;
                    }
                    else
                    {
                        symbol.ClearValue(SymbolIconSource.ForegroundProperty);
                    }

                    break;
                case FontIconSource font:
                    if (brush is not null)
                    {
                        font.Foreground = brush;
                    }
                    else
                    {
                        font.ClearValue(FontIconSource.ForegroundProperty);
                    }

                    break;
            }
        }
    }

    internal void Leave()
    {
        FinishRename(commit: true, focus: false);
        _strip.CanTearOutTabs = false;
    }

    // One switch for every connection's tabs: WinUI ends the app when a pressed tab's workspace gives it no window.
    internal void UpdateTearOut()
    {
        _strip.CanTearOutTabs = false;
        if (_strip.IsLoaded
            && _owner.Host is { CanMoveTabs: true }
            && _strip.TabItems.OfType<TabViewItem>().All(item => HolderOf(item) is { GivesUpTabs: true }))
        {
            _strip.CanTearOutTabs = true;
            _stripOrigin = _strip.TransformToVisual(null).TransformPoint(default);
        }
    }

    internal void OnLayoutUpdated()
    {
        if (!_strip.CanTearOutTabs || !_strip.IsLoaded)
        {
            return;
        }

        var origin = _strip.TransformToVisual(null).TransformPoint(default);
        if (!origin.Equals(_stripOrigin))
        {
            _stripOrigin = origin;
            _strip.CanTearOutTabs = false;
            _strip.CanTearOutTabs = true;
        }
    }

    internal static WorkspaceView? HolderOf(TabViewItem tab) => tab.Tag as WorkspaceView;

    internal bool ShowTabContextMenu(
        Windows.Graphics.PointInt32 screenPoint,
        Action<TabViewItem> showMenu)
    {
        if (TabAt(screenPoint, out _) is not { } item)
        {
            return false;
        }

        var point = _strip.XamlRoot.CoordinateConverter.ConvertScreenToLocal(screenPoint);
        showMenu(item);
        return true;
    }

    internal void TabPressed(Windows.Graphics.PointInt32 screenPoint) => _pressedTab = TabAt(screenPoint, out _);

    internal bool RenameTabAt(Windows.Graphics.PointInt32 screenPoint)
    {
        var pressed = _pressedTab;
        _pressedTab = null;
        if (TabAt(screenPoint, out var onClose) is not { } item
            || ContentOf(item) is not QueryTabView { CanRename: true }
            || onClose
            || !ReferenceEquals(item, pressed))
        {
            return false;
        }

        StartRenameSoon(item);
        return true;
    }

    internal TabViewItem? TabAt(Windows.Graphics.PointInt32 screenPoint, out bool onClose)
    {
        onClose = false;
        if (_strip.XamlRoot is not { } root)
        {
            return null;
        }

        var point = root.CoordinateConverter.ConvertScreenToLocal(screenPoint);
        foreach (var item in _strip.TabItems.OfType<TabViewItem>().Where(item => item.IsLoaded))
        {
            if (BoundsOf(item).Contains(point))
            {
                onClose = Part(item, "CloseButton") is { Visibility: Visibility.Visible } close
                    && BoundsOf(close).Contains(point);
                return item;
            }
        }

        return null;
    }

    internal MenuFlyout? OpenMenu { get; private set; }

    internal void ShowContextMenuFor(
        TabViewItem item,
        Windows.Foundation.Point? position,
        Func<TabViewItem, bool> canMove,
        Action<TabViewItem> onMove,
        Func<TabViewItem, Task>? onClose)
    {
        // The menu takes the focus, which ends another tab's rename anyway; ended first, it no longer holds Move back.
        if (_renaming is { } renaming && !ReferenceEquals(renaming.Item, item))
        {
            FinishRename(commit: true, focus: false);
        }

        _strip.SelectedItem = item;
        var menu = new MenuFlyout();
        if (ContentOf(item) is QueryTabView { CanRename: true })
        {
            var rename = new MenuFlyoutItem
            {
                Text = Strings.Get("MenuRenameTab"),
                Icon = new SymbolIcon(Symbol.Rename),
                KeyboardAcceleratorTextOverride = Strings.Get("MenuRenameTabKeys"),
            };
            var chosen = false;
            rename.Click += (_, _) => chosen = true;
            menu.Closed += (_, _) =>
            {
                if (chosen)
                {
                    StartRenameSoon(item);
                }
            };
            menu.Items.Add(rename);
        }

        var move = new MenuFlyoutItem
        {
            Text = Strings.Get("MenuMoveToNewWindow"),
            Icon = new SymbolIcon(Symbol.NewWindow),
            IsEnabled = canMove(item),
        };
        move.Click += (_, _) =>
        {
            if (canMove(item))
            {
                onMove(item);
            }
        };
        var duplicate = new MenuFlyoutItem
        {
            Text = Strings.Get("MenuDuplicateTab"),
            Icon = new SymbolIcon(Symbol.Copy),
            IsEnabled = _owner.CanDuplicate(item),
        };
        duplicate.Click += (_, _) =>
        {
            if (_owner.CanDuplicate(item))
            {
                _owner.DuplicateTab(item);
            }
        };
        // Another window's menu opens over a question this workspace waits on, which holds its tabs as they are.
        bool CanCloseOthers() => !_owner.EditingHeld && _tabs.HasOthers(item);
        bool CanCloseRight() => !_owner.EditingHeld && _tabs.HasToTheRight(item);
        var closeOthers = new MenuFlyoutItem
        {
            Text = BulkCloseText("MenuCloseOtherTabs"),
            IsEnabled = CanCloseOthers(),
        };
        closeOthers.Click += async (_, _) =>
        {
            if (CanCloseOthers())
            {
                await _tabs.CloseOthersAsync(item).ConfigureAwait(true);
            }
        };
        var closeRight = new MenuFlyoutItem
        {
            Text = BulkCloseText("MenuCloseTabsToTheRight"),
            IsEnabled = CanCloseRight(),
        };
        closeRight.Click += async (_, _) =>
        {
            if (CanCloseRight())
            {
                await _tabs.CloseToTheRightAsync(item).ConfigureAwait(true);
            }
        };
        // A read that ends, or a close, while the menu is open changes what the tab and its neighbours can do.
        void Refresh(object? sender, EventArgs e)
        {
            move.IsEnabled = canMove(item);
            duplicate.IsEnabled = _owner.CanDuplicate(item);
            closeOthers.IsEnabled = CanCloseOthers();
            closeRight.IsEnabled = CanCloseRight();
        }

        var content = ContentOf(item);
        ClosingChanged += Refresh;
        if (content is not null)
        {
            content.StateChanged += Refresh;
        }

        menu.Closed += (_, _) =>
        {
            ClosingChanged -= Refresh;
            if (content is not null)
            {
                content.StateChanged -= Refresh;
            }

            if (ReferenceEquals(OpenMenu, menu))
            {
                OpenMenu = null;
            }
        };
        var close = new MenuFlyoutItem { Text = Strings.Get("MenuCloseThisTab"), Icon = new SymbolIcon(Symbol.Cancel) };
        close.Click += async (_, _) =>
        {
            if (onClose is not null)
            {
                await onClose(item).ConfigureAwait(true);
            }
        };
        menu.Items.Add(duplicate);
        menu.Items.Add(move);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(close);
        menu.Items.Add(closeOthers);
        menu.Items.Add(closeRight);
        if (position is { } point)
        {
            menu.ShowAt(item, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(item);
        }

        OpenMenu = menu;
    }

    internal void StartRenameSoon(TabViewItem item) =>
        _ = _strip.DispatcherQueue.TryEnqueueUi(
            Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => StartRename(item));

    internal void StartRename(TabViewItem item)
    {
        if (ContentOf(item) is not QueryTabView { CanRename: true } tab || !_strip.TabItems.Contains(item))
        {
            return;
        }

        FinishRename(commit: true, focus: false);
        _strip.SelectedItem = item;
        var box = new TextBox
        {
            Text = tab.Title,
            PlaceholderText = tab.AutomaticTitle,
            FontSize = 12,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(6, 2, 6, 2),
            VerticalAlignment = VerticalAlignment.Center,
            IsSpellCheckEnabled = false,
            IsTextPredictionEnabled = false,
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(box, "TabRenameBox");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(box, Strings.Get("TabRenameBoxName"));
        _renaming = new TabRename(item, tab, box, item.HorizontalContentAlignment, _strip.CanReorderTabs);
        UpdateTearOut();
        _strip.CanReorderTabs = false;
        item.HorizontalContentAlignment = HorizontalAlignment.Stretch;
        item.Header = box;
        box.KeyDown += OnRenameKeyDown;
        box.KeyUp += OnRenameKeyUp;
        box.LostFocus += OnRenameLostFocus;
        item.UpdateLayout();
        if (box.IsLoaded)
        {
            ReadyRenameBox(box);
        }
        else
        {
            box.Loaded += OnRenameBoxLoaded;
        }
    }

    internal void FinishRename(bool commit, bool focus)
    {
        if (_renaming is not { } renaming)
        {
            return;
        }

        _renaming = null;
        var box = renaming.Box;
        box.KeyDown -= OnRenameKeyDown;
        box.KeyUp -= OnRenameKeyUp;
        box.LostFocus -= OnRenameLostFocus;
        box.TextChanging -= OnRenameTextChanging;
        box.Loaded -= OnRenameBoxLoaded;
        if (focus)
        {
            renaming.Tab.FocusContent();
        }

        renaming.Item.HorizontalContentAlignment = renaming.Alignment;
        _strip.CanReorderTabs = renaming.Reorders;
        if (commit && renaming.Edited)
        {
            renaming.Tab.Rename(box.Text);
        }

        ShowHeader(renaming.Item);
        RenameFinished?.Invoke(this, EventArgs.Empty);
    }

    internal bool IsRenaming => _renaming is not null;

    internal bool IsRenamingTab(ITabContent tab) =>
        _renaming is { } renaming && ReferenceEquals(renaming.Tab, tab);

    private void OnTabStateChanged(object? sender, EventArgs e)
    {
        if (_renaming is { } renaming && ReferenceEquals(renaming.Tab, sender) && !renaming.Tab.CanRename)
        {
            FinishRename(commit: false, focus: false);
        }

        if (OwnItems().FirstOrDefault(item => ReferenceEquals(ContentOf(item), sender)) is { } changed)
        {
            ShowHeader(changed);
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnEditorFoldsChanged(object? sender, EventArgs e) =>
        SessionChanged?.Invoke(this, EventArgs.Empty);

    private void OnEditorTextChanged(object? sender, EventArgs e) =>
        NoteContentChanged(sender);

    internal void NoteContentChanged(object? sender)
    {
        if (OwnItems()
            .FirstOrDefault(item => ReferenceEquals(ContentOf(item), sender)
                || (ContentOf(item) is QueryTabView query && ReferenceEquals(query.Editor, sender))) is { } changed)
        {
            ShowHeader(changed);
        }

        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnTabContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        if (sender is not TabViewItem item || ReferenceEquals(_renaming?.Item, item))
        {
            return;
        }

        args.Handled = true;
        ContextMenuRequested?.Invoke(item, args.TryGetPosition(item, out var point) ? point : null);
    }

    internal event Action<TabViewItem, Windows.Foundation.Point?>? ContextMenuRequested;

    private void OnTabKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.F2
            && _renaming is null
            && sender is TabViewItem item
            && ContentOf(item) is QueryTabView { CanRename: true }
            && ReferenceEquals(e.OriginalSource, item))
        {
            e.Handled = true;
            StartRename(item);
        }
    }

    private void OnTabDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (_renaming is null
            && sender is TabViewItem item
            && ContentOf(item) is QueryTabView { CanRename: true }
            && !InButton(e.OriginalSource as DependencyObject, item))
        {
            e.Handled = true;
            StartRenameSoon(item);
        }
    }

    private void OnRenameBoxLoaded(object sender, RoutedEventArgs e)
    {
        var box = (TextBox)sender;
        box.Loaded -= OnRenameBoxLoaded;
        ReadyRenameBox(box);
    }

    private void ReadyRenameBox(TextBox box)
    {
        if (!ReferenceEquals(_renaming?.Box, box))
        {
            return;
        }

        box.TextChanging += OnRenameTextChanging;
        box.Focus(FocusState.Keyboard);
        box.SelectAll();
    }

    private void OnRenameTextChanging(TextBox sender, TextBoxTextChangingEventArgs args)
    {
        if (args.IsContentChanging
            && _renaming is { } renaming
            && ReferenceEquals(renaming.Box, sender)
            && (sender.FocusState != FocusState.Unfocused || sender.Text != renaming.OpenedWith))
        {
            renaming.Edited = true;
        }
    }

    private void OnRenameKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (_renaming is not { } renaming || !ReferenceEquals(renaming.Box, sender))
        {
            return;
        }

        switch (e.Key)
        {
            case VirtualKey.Enter or VirtualKey.Escape:
                renaming.Pressed = e.Key;
                e.Handled = true;
                break;
            case VirtualKey.Left or VirtualKey.Right or VirtualKey.Up or VirtualKey.Down or VirtualKey.Home
                or VirtualKey.End:
                e.Handled = true;
                break;
            default:
                break;
        }
    }

    private void OnRenameKeyUp(object sender, KeyRoutedEventArgs e)
    {
        if (_renaming is { Pressed: { } pressed } renaming && ReferenceEquals(renaming.Box, sender) && e.Key == pressed)
        {
            e.Handled = true;
            FinishRename(commit: pressed == VirtualKey.Enter, focus: true);
        }
    }

    private void OnRenameLostFocus(object sender, RoutedEventArgs e)
    {
        if (_renaming is { } renaming
            && ReferenceEquals(renaming.Box, sender)
            && renaming.Box.FocusState == FocusState.Unfocused
            && renaming.Box.ContextFlyout is not { IsOpen: true }
            && renaming.Box.SelectionFlyout is not { IsOpen: true })
        {
            FinishRename(commit: true, focus: false);
        }
    }

    private static Windows.Foundation.Rect BoundsOf(FrameworkElement element) =>
        element.TransformToVisual(null).TransformBounds(
            new Windows.Foundation.Rect(0, 0, element.ActualWidth, element.ActualHeight));

    private static FrameworkElement? Part(DependencyObject root, string name)
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if (child is FrameworkElement element && element.Name == name)
            {
                return element;
            }

            if (Part(child, name) is { } found)
            {
                return found;
            }
        }

        return null;
    }

    private static bool InButton(DependencyObject? element, DependencyObject within)
    {
        for (; element is not null && !ReferenceEquals(element, within); element = VisualTreeHelper.GetParent(element))
        {
            if (element is ButtonBase)
            {
                return true;
            }
        }

        return false;
    }

    IReadOnlyList<TabViewItem> IWorkspaceTabsView<TabViewItem>.Items =>
        [.. OwnItems()];

    IWorkspaceTab? IWorkspaceTabsView<TabViewItem>.ContentOf(TabViewItem item) =>
        ContentOf(item) as IWorkspaceTab;

    void IWorkspaceTabsView<TabViewItem>.SelectTab(TabViewItem item) =>
        _strip.SelectedItem = item;

    Task<bool> IWorkspaceTabsView<TabViewItem>.ConfirmCloseHeldAsync(IWorkspaceTab tab) =>
        ConfirmCloseHeldRequested?.Invoke(tab) ?? Task.FromResult(false);

    void IWorkspaceTabsView<TabViewItem>.Remove(TabViewItem item) =>
        Release(item, closed: true);

    internal Func<IWorkspaceTab, Task<bool>>? ConfirmCloseHeldRequested { get; set; }

    private sealed class TabRename(
        TabViewItem item, QueryTabView tab, TextBox box, HorizontalAlignment alignment, bool reorders)
    {
        public TabViewItem Item { get; } = item;

        public QueryTabView Tab { get; } = tab;

        public TextBox Box { get; } = box;

        public HorizontalAlignment Alignment { get; } = alignment;

        public bool Reorders { get; } = reorders;

        public string OpenedWith { get; } = box.Text;

        public bool Edited { get; set; }

        public VirtualKey? Pressed { get; set; }
    }
}
