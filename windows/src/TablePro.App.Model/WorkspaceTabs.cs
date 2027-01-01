using TablePro.Interop;

namespace TablePro.App.Model;

// What a workspace and its window read of a tab before they close it.
public interface IWorkspaceTab
{
    string Title { get; }

    TabKind Kind { get; }

    bool IsRunning { get; }

    // The transaction the tab's own connection holds; the workspace names a held one over the other tabs.
    TransactionState Transaction { get; }

    bool HasUnsavedChanges { get; }

    // Asks about unsaved changes before a close and may save them, unless offerSave is off; false keeps the tab.
    Task<bool> ConfirmCloseAsync(bool offerSave);

    // Unsaved changes to what the database holds: rows, a result's rows, a table's structure. Not a query's text or a
    // new table's draft.
    bool HasDatabaseChanges => false;

    // Without asking: the database they were made to is gone.
    Task DropDatabaseChangesAsync() => Task.CompletedTask;

    SessionTab Snapshot();

    // For the session's own writes alone: what an end without a close would lose, which a relaunch brings back.
    SessionTab WithPendingWork(SessionTab snapshot);

    // Some of its pending changes are too large for the session file.
    bool OutgrowsSession => false;

    // Once only, however often it is asked for: the tab lets go of its session exactly once.
    Task CloseAsync();
}

// The tab strip in its order. TItem is the strip's own item, which can move to another window's strip.
public interface IWorkspaceTabsView<TItem>
{
    IReadOnlyList<TItem> Items { get; }

    IWorkspaceTab? ContentOf(TItem item);

    void SelectTab(TItem item);

    // Closing a tab ends its own connection, and its transaction with it.
    Task<bool> ConfirmCloseHeldAsync(IWorkspaceTab tab);

    // The workspace lets go of the item; its content is closed or moves to another strip.
    void Remove(TItem item);
}

public sealed class WorkspaceTabs<TItem>
    where TItem : class
{
    private readonly IWorkspaceTabsView<TItem> _view;
    private readonly ClosedTabs _closed = new();
    private bool _closingEach;
    private readonly HashSet<TItem> _closing = [];

    public WorkspaceTabs(IWorkspaceTabsView<TItem> view)
    {
        ArgumentNullException.ThrowIfNull(view);
        _view = view;
    }

    // The user closed the last tab; a window a tab was moved into closes with it.
    public event EventHandler? Emptied;

    // Raised as a close or discard starts and once it ended, a closed tab already out of the strip.
    public event EventHandler? ClosingChanged;

    public int ClosedCount => _closed.Count;

    // A tab leaving the window meanwhile could leave it empty with no replacement, or take content the close disposes.
    public bool IsClosing => _closing.Count > 0;

    // A second request while the first is closing the tab, or asking about its transaction, does nothing.
    public async Task CloseAsync(TItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (!_closing.Add(item))
        {
            return;
        }

        var removed = false;
        try
        {
            ClosingChanged?.Invoke(this, EventArgs.Empty);
            if (_view.ContentOf(item) is { } content)
            {
                // The question names the tab, so it shows first; a connection not in front has no window to ask in.
                if (WorkspaceNotices.Holds(content.Transaction) || content.HasUnsavedChanges)
                {
                    _view.SelectTab(item);
                }

                if (WorkspaceNotices.Holds(content.Transaction)
                    && !await _view.ConfirmCloseHeldAsync(content).ConfigureAwait(true))
                {
                    return;
                }

                if (content.HasUnsavedChanges && !await content.ConfirmCloseAsync(offerSave: true).ConfigureAwait(true))
                {
                    return;
                }

                // A terminal's program ended with it, so there is nothing to reopen.
                if (content.Kind != TabKind.Terminal)
                {
                    _closed.Push(content.Snapshot(), IndexOf(item));
                }

                await content.CloseAsync().ConfigureAwait(true);
            }

            _view.Remove(item);
            removed = true;
        }
        finally
        {
            _closing.Remove(item);
            EndClosing(removed);
        }
    }

    public bool HasOthers(TItem item) => OthersOf(item).Count > 0;

    public bool HasToTheRight(TItem item) => ToTheRightOf(item).Count > 0;

    public Task CloseOthersAsync(TItem item) => CloseEachAsync(OthersOf(item), item);

    public Task CloseToTheRightAsync(TItem item) => CloseEachAsync(ToTheRightOf(item), item);

    // The table the tab shows was dropped: nothing is asked, since its changes have nowhere to go, and the tab is not
    // kept to reopen.
    public async Task DiscardAsync(TItem item)
    {
        ArgumentNullException.ThrowIfNull(item);
        if (!_closing.Add(item))
        {
            return;
        }

        var removed = false;
        try
        {
            ClosingChanged?.Invoke(this, EventArgs.Empty);
            if (_view.ContentOf(item) is { } content)
            {
                await content.CloseAsync().ConfigureAwait(true);
            }

            _view.Remove(item);
            removed = true;
        }
        finally
        {
            _closing.Remove(item);
            EndClosing(removed);
        }
    }

    public bool HasDatabaseChanges =>
        _view.Items.Select(_view.ContentOf).OfType<IWorkspaceTab>().Any(tab => tab.HasDatabaseChanges);

    // What waited for the old database must never reach the restored one. A restore that stopped or failed throws, and
    // left the old data, so its changes stay.
    public async Task RestoreAsync(Func<Task> restore, PendingCatalogChanges pending)
    {
        ArgumentNullException.ThrowIfNull(restore);
        ArgumentNullException.ThrowIfNull(pending);
        await restore().ConfigureAwait(true);
        pending.Clear();
        _closed.DropEdits();
        // All at once, so that no tab can still save while another waits for a save of its own to end.
        await Task.WhenAll(
                _view.Items.Select(_view.ContentOf).OfType<IWorkspaceTab>().Select(tab => tab.DropDatabaseChangesAsync()).ToList())
            .ConfigureAwait(true);
    }

    // A held transaction or unsaved changes not answered for yet.
    public bool HasUnconfirmed(ISet<IWorkspaceTab> confirmed)
    {
        ArgumentNullException.ThrowIfNull(confirmed);
        return _view.Items.Any(item => _view.ContentOf(item) is { } content && Asks(content, confirmed));
    }

    public PendingWork Pending()
    {
        var tabs = _view.Items.Select(_view.ContentOf).OfType<IWorkspaceTab>().ToList();
        return new PendingWork(
            tabs.Any(tab => tab.HasUnsavedChanges),
            tabs.Any(tab => WorkspaceNotices.Holds(tab.Transaction)),
            tabs.Any(tab => tab.OutgrowsSession));
    }

    // Each tab shows before its question, since the question names it.
    public async Task<bool> ConfirmCloseAsync(ISet<IWorkspaceTab> confirmed, bool offerSave = true)
    {
        ArgumentNullException.ThrowIfNull(confirmed);
        foreach (var item in _view.Items.ToList())
        {
            if (_view.ContentOf(item) is not { } content || !Asks(content, confirmed))
            {
                continue;
            }

            _view.SelectTab(item);
            if (WorkspaceNotices.Holds(content.Transaction)
                && !await _view.ConfirmCloseHeldAsync(content).ConfigureAwait(true))
            {
                return false;
            }

            if (content.HasUnsavedChanges && !await content.ConfirmCloseAsync(offerSave).ConfigureAwait(true))
            {
                return false;
            }

            confirmed.Add(content);
        }

        return true;
    }

    // A table tab loading a page is not work the user started, so only a query tab's run is asked about.
    public IReadOnlyList<IWorkspaceTab> RunningQueries() =>
    [
        .. _view.Items
            .Select(_view.ContentOf)
            .OfType<IWorkspaceTab>()
            .Where(tab => tab is { Kind: TabKind.Query, IsRunning: true }),
    ];

    // A query running or a page loading: someone is waiting on it, so the license ask waits too.
    public bool AnyRunning => _view.Items.Select(_view.ContentOf).OfType<IWorkspaceTab>().Any(tab => tab.IsRunning);

    // The tabs of a window that closed, so Reopen closed tab brings them back here in their order.
    public void KeepClosed(IReadOnlyList<SessionTab> tabs)
    {
        ArgumentNullException.ThrowIfNull(tabs);
        for (var index = tabs.Count - 1; index >= 0; index--)
        {
            if (tabs[index].Kind != TabKind.Terminal)
            {
                _closed.Push(tabs[index], int.MaxValue);
            }
        }
    }

    public ClosedTab? TakeClosed() => _closed.Pop();

    // A reconnect keeps the closed tabs, which hold only their text or table, to reopen on the next session.
    public async Task CloseAllAsync(bool keepClosed)
    {
        if (!keepClosed)
        {
            _closed.Clear();
        }

        foreach (var tab in _view.Items.Select(_view.ContentOf).OfType<IWorkspaceTab>().ToList())
        {
            await tab.CloseAsync().ConfigureAwait(true);
        }
    }

    // One at a time, since each may ask; a tab that stays ends the rest. One already closing, or gone meanwhile, is passed.
    private async Task CloseEachAsync(List<TItem> items, TItem kept)
    {
        if (items.Count == 0)
        {
            return;
        }

        _closingEach = true;
        _closed.KeepRoomFor(items.Count);
        try
        {
            foreach (var item in items)
            {
                // The tab this command keeps was closed meanwhile, so the rest stay.
                if (!Stays(kept))
                {
                    return;
                }

                if (_closing.Contains(item) || IndexOf(item) < 0)
                {
                    continue;
                }

                await CloseAsync(item).ConfigureAwait(true);
                if (IndexOf(item) >= 0)
                {
                    return;
                }
            }
        }
        finally
        {
            _closed.KeepUsualRoom();
            _closingEach = false;
            ClosingChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    // None while another such command runs, whose tabs these are too, nor once the tab they are counted from is closing,
    // or the close would leave no tab at all.
    private List<TItem> OthersOf(TItem item) =>
        !_closingEach && Stays(item) ? [.. _view.Items.Where(other => !ReferenceEquals(other, item))] : [];

    private bool Stays(TItem item) => !_closing.Contains(item) && IndexOf(item) >= 0;

    private List<TItem> ToTheRightOf(TItem item) =>
        !_closingEach && Stays(item) && IndexOf(item) is var at ? [.. _view.Items.Skip(at + 1)] : [];

    // A window a tab was moved into still closes with its last tab when a listener to the end throws.
    private void EndClosing(bool removed)
    {
        try
        {
            ClosingChanged?.Invoke(this, EventArgs.Empty);
        }
        finally
        {
            if (removed && _view.Items.Count == 0)
            {
                Emptied?.Invoke(this, EventArgs.Empty);
            }
        }
    }

    private static bool Asks(IWorkspaceTab tab, ISet<IWorkspaceTab> confirmed) =>
        (WorkspaceNotices.Holds(tab.Transaction) || tab.HasUnsavedChanges) && !confirmed.Contains(tab);

    private int IndexOf(TItem item)
    {
        var items = _view.Items;
        for (var index = 0; index < items.Count; index++)
        {
            if (ReferenceEquals(items[index], item))
            {
                return index;
            }
        }

        return -1;
    }
}
