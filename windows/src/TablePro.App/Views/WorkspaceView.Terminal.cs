using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Terminal tabs, while Settings has them on (docs/decisions/0048-terminal-tabs.md).
public sealed partial class WorkspaceView
{
    private readonly List<(TabViewItem Item, ITabContent Content)> _keptShells = [];

    // Segoe Fluent Icons' CommandPrompt.
    private const string TerminalGlyph = "";

    internal bool CanOpenTerminal => _workbench.Settings.TerminalEnabled && _session is not null;

    // The client this connection's engine has, for the menu's name; null with the terminal off or none.
    internal TerminalClientOffer? TerminalOffer
    {
        get
        {
            if (!_workbench.Settings.TerminalEnabled || _session is not { } session)
            {
                return null;
            }

            try
            {
                return session.TerminalClient;
            }
            catch (TableProException)
            {
                return null;
            }
        }
    }

    // The database a client opens in: the connection's own, which a database picked in the workspace does not change.
    // SQLite's is the file and Redis's a number, neither a name the menu shows.
    internal string? TerminalClientDatabase =>
        TerminalOffer is { Engine: not (TerminalClientEngine.Sqlite or TerminalClientEngine.Redis) }
            ? _session?.Database
            : null;

    // The SSH server a shell would open on, for the menu's name; null with the terminal off or no SSH tunnel.
    internal TerminalSshShellOffer? SshShellOffer
    {
        get
        {
            if (!_workbench.Settings.TerminalEnabled || _session is not { } session)
            {
                return null;
            }

            try
            {
                return session.TerminalSshShell;
            }
            catch (TableProException)
            {
                return null;
            }
        }
    }

    public void NewTerminalTab()
    {
        if (CanOpenTerminal)
        {
            // A shell opened from a terminal starts in its folder, read while the tab opens.
            AddTerminal(new TerminalTabView(null, TabContext, null, folder: (ActiveTab as TerminalTabView)?.FolderAsync()));
        }
    }

    // Only while this workspace's window is not the one in front, which shows what its programs do (core ADR 0139).
    private void OnTerminalNotification(object? sender, TerminalEvent.Notification notice)
    {
        if (sender is TerminalTabView terminal && _workbench.Settings.NotifyLongWork && Host is { IsInFront: false })
        {
            FinishNotifications.Post(
                terminal,
                terminal.NoticeKey,
                TerminalTabView.NoticeGroup,
                TerminalNotice.Heading(terminal.Title),
                null,
                TerminalNotice.Lines(notice.Title, notice.Body));
        }
    }

    // The whole text, never the selection, in the tab's own database.
    public async Task RunFileAsync()
    {
        if (ActiveTab is QueryTabView query && ((IQueryTabView)query).WholeText is var sql && !string.IsNullOrWhiteSpace(sql))
        {
            await OpenClientTerminalAsync(new TerminalScript(sql, query.Database)).ConfigureAwait(true);
        }
    }

    // Every check before the keyring runs here, so a refused client opens no tab. The client runs script and exits, or
    // opens its prompt with none.
    public async Task OpenClientTerminalAsync(TerminalScript? script = null)
    {
        if (!CanOpenTerminal || _share is not { } share)
        {
            return;
        }

        // The questions take time, in which Settings can turn the terminal off or the connection can go.
        var launch = await TerminalLaunch.PrepareAsync(share.Session, this, script: script).ConfigureAwait(true);
        if (launch is not null && CanOpenTerminal && ReferenceEquals(_share, share))
        {
            AddTerminal(new TerminalTabView(share, TabContext, launch, share.Session.Health));
        }
    }

    // As a client: every check runs before a tab opens, and the question takes time in which the connection can go.
    public async Task OpenSshShellAsync()
    {
        if (!CanOpenTerminal || _share is not { } share)
        {
            return;
        }

        var launch = await TerminalLaunch.PrepareSshShellAsync(share.Session, this).ConfigureAwait(true);
        if (launch is not null && CanOpenTerminal && ReferenceEquals(_share, share))
        {
            AddTerminal(new TerminalTabView(share, TabContext, launch: null, sshShell: launch));
        }
    }

    // A reconnect keeps each shell running and puts its tab back once connected: a shell never used the connection
    // (docs/decisions/0048-terminal-tabs.md). The strip lets go of them first, so closing the rest leaves them alone.
    private void KeepShells()
    {
        foreach (var item in _tabManager.TabItems.Where(item => _tabManager.ContentOf(item) is TerminalTabView { HoldsConnection: false }).ToList())
        {
            if (_tabManager.ContentOf(item) is { } content)
            {
                Release(item);
                _keptShells.Add((item, content));
            }
        }
    }

    // Only as many shells as are still kept: one closed while the reconnect waited is left out, as a client is.
    private IReadOnlyList<SessionTab> WithKeptShells(IReadOnlyList<SessionTab> tabs)
    {
        var left = _keptShells.Count;
        return [.. tabs.Select(tab => tab is { Kind: TabKind.Terminal, KeepsRunning: true } && left-- <= 0
            ? tab with { KeepsRunning = false }
            : tab)];
    }

    // In the order the strip had them, which the reconnect's snapshot keeps.
    private void ReturnShell()
    {
        if (_keptShells.Count > 0)
        {
            var (item, content) = _keptShells[0];
            _keptShells.RemoveAt(0);
            Take(item, content);
        }
    }

    private void ReturnShells()
    {
        while (_keptShells.Count > 0)
        {
            ReturnShell();
        }
    }

    // A disconnect, or a reconnect that never came back before the window closed, ends the shells kept for it.
    private async Task CloseKeptShellsAsync()
    {
        var kept = _keptShells.ToList();
        _keptShells.Clear();
        foreach (var (_, content) in kept)
        {
            if (content is TerminalTabView shell)
            {
                await shell.CloseAsync().ConfigureAwait(true);
            }
        }
    }

    // Turning the terminal off in Settings closes every terminal tab.
    internal async Task CloseTerminalTabsAsync()
    {
        await CloseKeptShellsAsync().ConfigureAwait(true);
        foreach (var item in _tabManager.TabItems.Where(item => _tabManager.ContentOf(item) is TerminalTabView).ToList())
        {
            await _tabManager.CloseAsync(item).ConfigureAwait(true);
        }
    }

    private void AddTerminal(TerminalTabView view)
    {
        var source = new FontIconSource { Glyph = TerminalGlyph };
        if (view is IPaneContent pane && ConnectionColorBrush(pane) is { } brush)
        {
            source.Foreground = brush;
        }

        var item = new TabViewItem
        {
            Header = view.Title,
            IconSource = source,
        };
        Take(item, view);
    }
}
