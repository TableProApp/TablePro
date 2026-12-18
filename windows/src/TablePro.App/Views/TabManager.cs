using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

internal sealed class TabManager : IWorkspaceTabsView<TabViewItem>
{
    private readonly TabView _strip;
    private readonly WorkspaceTabs<TabViewItem> _tabs;
    private readonly WorkspaceView _owner;

    private TabRename? _renaming;
    private TabViewItem? _pressedTab;
    private Windows.Foundation.Point _stripOrigin;

    internal TabManager(TabView strip, WorkspaceView owner)
    {
        _strip = strip;
        _owner = owner;
        _tabs = new WorkspaceTabs<TabViewItem>(this);
        _tabs.Emptied += (_, _) => Emptied?.Invoke(this, EventArgs.Empty);
    }

    internal event EventHandler? Emptied;

    internal event EventHandler? CommandsChanged;

    internal event EventHandler? SessionChanged;

    internal event Action<TabViewItem>? TabAttaching;

    internal event Action<TabViewItem, bool>? TabDetaching;

    internal event EventHandler? RenameFinished;

    internal int Count => _strip.TabItems.Count;

    internal int ClosedCount => _tabs.ClosedCount;

    internal bool AnyRunning => _tabs.AnyRunning;

    internal TabViewItem? SelectedItem
    {
        get => _strip.SelectedItem as TabViewItem;
        set => _strip.SelectedItem = value;
    }

    internal int SelectedIndex
    {
        get => _strip.SelectedIndex;
        set => _strip.SelectedIndex = value;
    }

    internal ITabContent? ActiveContent => SelectedItem?.Content as ITabContent;

    internal IEnumerable<TabViewItem> TabItems => _strip.TabItems.OfType<TabViewItem>();

    internal TabViewItem AddTab(ITabContent content, IconSource icon, int? index = null)
    {
        var item = new TabViewItem
        {
            Header = content.Title,
            IconSource = icon,
            Content = content,
        };
        Take(item, index);
        return item;
    }

    internal void Take(TabViewItem item, int? index = null)
    {
        item.Tag = _owner;
        item.ContextRequested += OnTabContextRequested;
        item.KeyDown += OnTabKeyDown;
        item.DoubleTapped += OnTabDoubleTapped;
        if (item.Content is ITabContent content)
        {
            content.StateChanged += OnTabStateChanged;
            if (content.Editor is { } editor)
            {
                editor.TextChanged += OnEditorTextChanged;
                editor.FoldsChanged += OnEditorFoldsChanged;
            }
        }

        TabAttaching?.Invoke(item);

        ShowHeader(item);
        if (index is { } at && at >= 0 && at <= _strip.TabItems.Count)
        {
            _strip.TabItems.Insert(at, item);
        }
        else
        {
            _strip.TabItems.Add(item);
        }

        _strip.SelectedItem = item;
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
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
        if (item.Content is ITabContent content)
        {
            content.StateChanged -= OnTabStateChanged;
            if (content.Editor is { } editor)
            {
                editor.TextChanged -= OnEditorTextChanged;
                editor.FoldsChanged -= OnEditorFoldsChanged;
            }
        }

        TabDetaching?.Invoke(item, closed);

        _strip.TabItems.Remove(item);
        CommandsChanged?.Invoke(this, EventArgs.Empty);
        SessionChanged?.Invoke(this, EventArgs.Empty);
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

    internal IReadOnlyList<IWorkspaceTab> RunningQueries() => _tabs.RunningQueries();

    internal Task<bool> ConfirmCloseAsync(ISet<IWorkspaceTab> confirmed, bool offerSave = true) =>
        _tabs.ConfirmCloseAsync(confirmed, offerSave);

    internal Task CloseAllAsync(bool keepClosed) => _tabs.CloseAllAsync(keepClosed);

    internal TabViewItem? FindByContent(object content) =>
        _strip.TabItems.OfType<TabViewItem>().FirstOrDefault(item => ReferenceEquals(item.Content, content));

    internal TabViewItem? FindByContent<T>(Func<T, bool> predicate) where T : class =>
        _strip.TabItems.OfType<TabViewItem>().FirstOrDefault(item => item.Content is T typed && predicate(typed));

    internal void ShowHeader(TabViewItem item)
    {
        if (item.Content is not ITabContent content)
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
        foreach (var item in _strip.TabItems.OfType<TabViewItem>())
        {
            if (item.Content is not IPaneContent pane)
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

    internal void UpdateTearOut(bool canMove, bool isConnected)
    {
        _strip.CanTearOutTabs = false;
        if (_renaming is null && _strip.IsLoaded && isConnected && canMove)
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
        if (TabAt(screenPoint, out var onClose) is not { Content: QueryTabView { CanRename: true } } item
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

    internal void ShowContextMenuFor(
        TabViewItem item,
        Windows.Foundation.Point? position,
        bool canMove,
        Action<TabViewItem>? onMove,
        Func<TabViewItem, Task>? onClose)
    {
        _strip.SelectedItem = item;
        var menu = new MenuFlyout();
        if (item.Content is QueryTabView { CanRename: true })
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
            IsEnabled = canMove,
        };
        move.Click += (_, _) => onMove?.Invoke(item);
        var close = new MenuFlyoutItem { Text = Strings.Get("MenuCloseThisTab"), Icon = new SymbolIcon(Symbol.Cancel) };
        close.Click += async (_, _) =>
        {
            if (onClose is not null)
            {
                await onClose(item).ConfigureAwait(true);
            }
        };
        menu.Items.Add(move);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(close);
        if (position is { } point)
        {
            menu.ShowAt(item, new FlyoutShowOptions { Position = point });
        }
        else
        {
            menu.ShowAt(item);
        }
    }

    internal void StartRenameSoon(TabViewItem item) =>
        _ = _strip.DispatcherQueue.TryEnqueue(
            Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => StartRename(item));

    internal void StartRename(TabViewItem item)
    {
        if (item.Content is not QueryTabView { CanRename: true } tab || !_strip.TabItems.Contains(item))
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
        UpdateTearOut(false, false);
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

        if (_strip.TabItems.OfType<TabViewItem>().FirstOrDefault(item => ReferenceEquals(item.Content, sender)) is { } changed)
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
        if (_strip.TabItems.OfType<TabViewItem>()
            .FirstOrDefault(item => ReferenceEquals(item.Content, sender)
                || (item.Content is QueryTabView query && ReferenceEquals(query.Editor, sender))) is { } changed)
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
            && sender is TabViewItem { Content: QueryTabView { CanRename: true } } item
            && ReferenceEquals(e.OriginalSource, item))
        {
            e.Handled = true;
            StartRename(item);
        }
    }

    private void OnTabDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (_renaming is null
            && sender is TabViewItem { Content: QueryTabView { CanRename: true } } item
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
        [.. _strip.TabItems.OfType<TabViewItem>()];

    IWorkspaceTab? IWorkspaceTabsView<TabViewItem>.ContentOf(TabViewItem item) =>
        item.Content as ITabContent;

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
