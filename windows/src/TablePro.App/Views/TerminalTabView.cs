using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Editor;
using TablePro.Interop;
using TablePro.Terminal;
using Windows.System;
using LayoutGrid = Microsoft.UI.Xaml.Controls.Grid;

namespace TablePro.App.Views;

// A terminal tab: the account's shell, a connection's own client, or a shell on its SSH server
// (docs/decisions/0048-terminal-tabs.md). Never written to the session file nor kept to reopen; the last two hold their
// connection's session: a client ends when the connection goes offline or fails, an SSH shell with its SSH session.
internal sealed partial class TerminalTabView : UserControl, IPaneContent, IDisposable
{
    internal const string NoticeGroup = "terminal";

    private const int ScrollbackLines = 10_000;

    private readonly TerminalControl _terminal = new();
    private readonly InfoBar _state = new() { IsClosable = false, Severity = InfoBarSeverity.Informational };
    private readonly Button _reopen = new();
    private readonly TerminalFindBar _find;
    private readonly TerminalLife _life;
    private readonly SessionShare<DatabaseSession>? _share;
    private readonly ConnectionContext _connectionContext;
    private readonly string _client;
    private readonly bool _isClient;
    private readonly Task<string?> _folder;
    private ClientLaunch? _launch;
    private SshShellLaunch? _sshShell;
    private TerminalSession? _session;
    private CancellationTokenSource? _opening;
    private readonly CancellationTokenSource _watching = new();
    private string _programTitle = string.Empty;
    private bool _closed;
    private bool _started;

    // A shell; or, with a share, the session's own client as the launch found it, and the connection's health now, or
    // a shell on its SSH server.
    // The folder is where a shell first starts, null for home, where a Reopen starts too.
    public TerminalTabView(
        SessionShare<DatabaseSession>? share,
        ConnectionContext connectionContext,
        ClientLaunch? launch,
        SessionHealth? health = null,
        SshShellLaunch? sshShell = null,
        Task<string?>? folder = null)
    {
        _folder = folder ?? Task.FromResult<string?>(null);
        _share = share?.Hold();
        _connectionContext = connectionContext;
        _launch = launch;
        _sshShell = sshShell;
        _client = launch?.Client ?? sshShell?.Host ?? string.Empty;
        _isClient = launch is not null;
        _life = new TerminalLife(client: _isClient);
        if (health is not null)
        {
            _life.Heard(health);
        }
        _find = new TerminalFindBar(_terminal);
        AutomationProperties.SetAutomationId(_terminal, "TerminalView");
        AutomationProperties.SetAutomationId(_state, "TerminalState");
        AutomationProperties.SetAutomationId(_reopen, "TerminalReopen");
        _reopen.Content = Strings.Get(launch?.Script is null ? "TerminalReopen" : "TerminalRunAgain");
        _reopen.Click += (_, _) => _ = StartAsync(reopen: true);
        _state.ActionButton = _reopen;
        _state.IsOpen = false;

        var root = new LayoutGrid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(_state);
        LayoutGrid.SetRow(_find, 1);
        root.Children.Add(_find);
        LayoutGrid.SetRow(_terminal, 2);
        root.Children.Add(_terminal);
        Content = root;

        DisplaySettings.Follow(_terminal);
        _terminal.EventReceived += OnTerminalEvent;
        _terminal.KeyboardTaken += (_, _) => WithdrawNotice();
        _terminal.FindRequested += (_, _) => _find.Open();
        _terminal.LinkOpened += async (_, uri) => await Launcher.LaunchUriAsync(uri);
        _terminal.ConfirmUnsafePaste = ConfirmPasteAsync;
        _terminal.PasteRefused += async (_, error) => await ShowPasteRefusalAsync(error).ConfigureAwait(true);
        Loaded += OnLoaded;
    }

    public event EventHandler? StateChanged;

    public SessionShare<DatabaseSession>? Share => _share;

    public string ConnectionName => _connectionContext.Name;

    public string EngineId => _connectionContext.EngineId;

    public string? ConnectionColor => _connectionContext.Color;

    public string? ConnectionDatabase => _connectionContext.Database;

    // A program asked to notify; the workspace that holds the tab knows its window.
    public event EventHandler<TerminalEvent.Notification>? NotificationSent;

    // The same for every one, so a newer message replaces the tab's last.
    internal string NoticeKey { get; } = Guid.NewGuid().ToString("N");

    public string Title => TerminalTitles.Of(
        _programTitle,
        _client,
        _sshShell?.Host,
        Strings.Get("TerminalTitle"),
        Strings.Get("TerminalSshShellTitle"));

    public TabKind Kind => TabKind.Terminal;

    public bool IsClient => _isClient;

    // A client's or an SSH shell's, which a reconnect replaces; the account's shell never used it.
    public bool HoldsConnection => _share is not null;

    // A program in a terminal is not a run the app waits on, so Stop and the license ask leave it.
    public bool IsRunning => false;

    public TransactionState Transaction => TransactionState.Idle;

    public bool HasUnsavedChanges => false;

    public SqlEditor? Editor => null;

    public DataGridView? Grid => null;

    public bool? WrapsText => null;

    public bool GridIsTarget => false;

    public bool CanUndoEdit => false;

    public bool CanRedoEdit => false;

    public TextBox? MessagesTarget => null;

    public void SetWrapsText(bool wraps)
    {
    }

    public void UndoEdit()
    {
    }

    public void RedoEdit()
    {
    }

    public void Run()
    {
    }

    public void Stop()
    {
    }

    public void FocusContent() => _terminal.FocusTerminal();

    // Edit's commands reach the find box while it has the keyboard, and the terminal otherwise.
    public bool Copy()
    {
        if (_find.FocusedBox is { } box)
        {
            box.CopySelectionToClipboard();
            return true;
        }

        return _terminal.Copy();
    }

    public Task PasteAsync()
    {
        if (_find.FocusedBox is { } box)
        {
            box.PasteFromClipboard();
            return Task.CompletedTask;
        }

        return _terminal.PasteAsync();
    }

    public void SelectAll()
    {
        if (_find.FocusedBox is { } box)
        {
            box.SelectAll();
            return;
        }

        _terminal.SelectAll();
    }

    public void OpenFind() => _find.Open();

    public void ClearScreen() => _terminal.ClearScreen();

    // Where the program says it is, once the folder is known to be on this PC; null for home.
    public Task<string?> FolderAsync()
    {
        if (_session is not { } session)
        {
            return Task.FromResult<string?>(null);
        }

        return TerminalFolder.WithinAsync(
            () =>
            {
                try
                {
                    return session.LocalWorkingDirectory();
                }
                catch (ObjectDisposedException)
                {
                    return null;
                }
            },
            TerminalFolder.Wait);
    }

    public SessionTab Snapshot() => new() { Kind = TabKind.Terminal, Title = Title, KeepsRunning = !HoldsConnection };

    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    public Task<bool> ConfirmCloseAsync(bool offerSave) => Task.FromResult(true);

    // Once only: the program gets its hangup and the tab lets go of its connection.
    public async Task CloseAsync()
    {
        if (_closed)
        {
            return;
        }

        Dispose();
        if (_share is { } share)
        {
            await share.ReleaseAsync().ConfigureAwait(true);
        }
    }

    // The program's hangup without the connection's release, which only CloseAsync can wait for.
    public void Dispose()
    {
        if (_closed)
        {
            return;
        }

        _closed = true;
        WithdrawNotice();
        _watching.Cancel();
        _watching.Dispose();
        _opening?.Cancel();
        _session?.Close();
        _terminal.DetachSession();
        _session?.Dispose();
        _session = null;
        _terminal.Dispose();
    }

    // The health of the session this client holds, which a tab moved to another window keeps: a client ends once its
    // own connection is offline or failed.
    private async Task WatchHealthAsync(DatabaseSession session)
    {
        var health = session.Health;
        try
        {
            while (!_watching.IsCancellationRequested)
            {
                health = await session.WaitForHealthChangeAsync(health, _watching.Token).ConfigureAwait(true);
                if (!_closed)
                {
                    HearHealth(health);
                }
            }
        }
        catch (Exception exception) when (exception is TableProException or OperationCanceledException or ObjectDisposedException)
        {
            // The tab closed, or the session it held did.
        }
    }

    private void HearHealth(SessionHealth health)
    {
        if (_life.Heard(health))
        {
            _opening?.Cancel();
            _session?.Close();
        }

        ShowState();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (!_started)
        {
            _started = true;
            if (IsClient && _share is { } share)
            {
                _ = WatchHealthAsync(share.Session);
            }

            _ = StartAsync(reopen: false);
        }
    }

    // A terminal that comes back after the tab closed or its open was cancelled is closed at once (core ADR 0133). A
    // client's checks and questions come first, so a Reopen the user cancels leaves the last screen and its state.
    private async Task StartAsync(bool reopen)
    {
        if (_closed)
        {
            return;
        }

        _opening?.Cancel();
        using var opening = new CancellationTokenSource();
        _opening = opening;
        try
        {
            if (IsClient && _share is { } client)
            {
                if (!_life.CanStart(client.Session.Health))
                {
                    ShowState();
                    return;
                }

                if (reopen)
                {
                    if (await TerminalLaunch.PrepareAsync(client.Session, this, _client, _launch?.Script).ConfigureAwait(true)
                            is not { } launch
                        || _closed || !ReferenceEquals(_opening, opening))
                    {
                        return;
                    }

                    // The questions take time, in which the connection can go.
                    if (!_life.CanStart(client.Session.Health))
                    {
                        ShowState();
                        return;
                    }

                    _launch = launch;
                }
            }

            if (reopen && _sshShell is not null && _share is { } tunnelled)
            {
                if (await TerminalLaunch.PrepareSshShellAsync(tunnelled.Session, this).ConfigureAwait(true) is not { } sshShell
                    || _closed || !ReferenceEquals(_opening, opening))
                {
                    return;
                }

                _sshShell = sshShell;
            }

            _life.Reopening();
            WithdrawNotice();
            ShowState();
            _terminal.DetachSession();
            _session?.Dispose();
            _session = null;
            _find.Reset();
            _programTitle = string.Empty;
            StateChanged?.Invoke(this, EventArgs.Empty);
            var folder = reopen ? null : await _folder.ConfigureAwait(true);
            if (_closed || !ReferenceEquals(_opening, opening))
            {
                return;
            }

            var options = new TerminalOptions(_terminal.CurrentSize(), _terminal.CurrentTheme())
            {
                WorkingDirectory = folder,
                ScrollbackLines = ScrollbackLines,
                AppVersion = AppStorage.Version,
            };
            var session = await OpenProgramAsync(options, opening.Token).ConfigureAwait(true);
            if (_closed || opening.IsCancellationRequested || !ReferenceEquals(_opening, opening))
            {
                session.Dispose();
                return;
            }

            _session = session;
            _life.Started();
            _terminal.Attach(session);
            _find.Restart();
            ShowState();
            if (OwnsFocus())
            {
                _terminal.FocusTerminal();
            }
        }
        catch (OperationCanceledException)
        {
            // Closed, or its connection went, while it opened; the pane already says which.
        }
        catch (TableProException exception) when (!_closed && ReferenceEquals(_opening, opening))
        {
            _life.FailedToStart(exception.Error);
            ShowState();
        }
        finally
        {
            if (ReferenceEquals(_opening, opening))
            {
                _opening = null;
            }
        }
    }

    private async Task<TerminalSession> OpenProgramAsync(TerminalOptions options, CancellationToken cancellationToken)
    {
        if (_share is { } owner && _launch is { } prepared)
        {
            var open = new TerminalClientOpen(
                options,
                prepared.ToolPath,
                await TerminalLaunch.PrepareCredentialRootAsync().ConfigureAwait(true),
                prepared.Confirmed)
            {
                Script = prepared.Script,
            };
            return await owner.Session.OpenClientTerminalAsync(open, _terminal.EventsPending, cancellationToken)
                .ConfigureAwait(true);
        }

        if (_share is { } tunnelled && _sshShell is { } sshShell)
        {
            return await tunnelled.Session
                .OpenSshShellAsync(options, sshShell.Confirmed, _terminal.EventsPending, cancellationToken)
                .ConfigureAwait(true);
        }

        return await TerminalSession.OpenShellAsync(options, _terminal.EventsPending, CancellationToken.None)
            .ConfigureAwait(true);
    }

    private async Task HearLossAsync(TerminalSession ended)
    {
        try
        {
            if (await ended.ConnectionLostAsync().ConfigureAwait(true) && !_closed && ReferenceEquals(_session, ended))
            {
                _life.LostConnection();
                ShowState();
            }
        }
        catch (ObjectDisposedException)
        {
            // The tab closed or opened another shell meanwhile.
        }
    }

    // The keyboard is on this tab, its strip item, or nowhere in the window, as when the tab first shows.
    private bool OwnsFocus()
    {
        if (XamlRoot is null || !IsLoaded)
        {
            return false;
        }

        var focused = Microsoft.UI.Xaml.Input.FocusManager.GetFocusedElement(XamlRoot) as DependencyObject;
        if (focused is null || focused is TabViewItem)
        {
            return true;
        }

        for (var node = focused; node is not null; node = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetParent(node))
        {
            if (ReferenceEquals(node, _find))
            {
                return false;
            }

            if (ReferenceEquals(node, this))
            {
                return true;
            }
        }

        return false;
    }

    private void OnTerminalEvent(object? sender, TerminalEvent terminalEvent)
    {
        switch (terminalEvent)
        {
            case TerminalEvent.TitleChanged changed:
                _programTitle = changed.Title.Trim();
                StateChanged?.Invoke(this, EventArgs.Empty);
                break;
            case TerminalEvent.Notification notice:
                NotificationSent?.Invoke(this, notice);
                break;
            case TerminalEvent.Exited exited:
                _life.Exited(exited.Code);
                ShowState();
                if (_sshShell is not null && _session is { } ended)
                {
                    _ = HearLossAsync(ended);
                }

                break;
            default:
                break;
        }
    }

    private void WithdrawNotice() => _ = FinishNotifications.WithdrawAsync(NoticeKey, NoticeGroup);

    // The pane over the last screen says how the program ended and offers Reopen.
    private void ShowState()
    {
        var name = _client.Length > 0 ? _client : Strings.Get("TerminalTitle");
        switch (_life.Phase)
        {
            case TerminalPhase.Exited:
                _state.Severity = _life.ExitCode is null or 0 ? InfoBarSeverity.Informational : InfoBarSeverity.Warning;
                _state.Title = _life.ExitCode is { } code
                    ? Strings.Format("TerminalExitedWithCode", name, code)
                    : Strings.Format("TerminalExited", name);
                _state.Message = string.Empty;
                break;
            case TerminalPhase.ConnectionLost:
                _state.Severity = InfoBarSeverity.Warning;
                _state.Title = Strings.Format("TerminalConnectionLost", name);
                _state.Message = _life.CanReopen ? string.Empty : Strings.Get("TerminalReopenWhenOnline");
                break;
            case TerminalPhase.Failed:
                _state.Severity = InfoBarSeverity.Error;
                _state.Title = Strings.Format(_sshShell is null ? "TerminalCannotOpen" : "TerminalSshShellCannotOpen", name);
                _state.Message = _life.Failure is { } failure ? TerminalLaunch.FailureText(failure) : string.Empty;
                break;
            default:
                if (_state.IsOpen)
                {
                    _state.IsOpen = false;
                }

                return;
        }

        _reopen.IsEnabled = _life.CanReopen;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        _state.IsOpen = false;
        _state.IsOpen = true;
    }

    private async Task ShowPasteRefusalAsync(CoreError error)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Get("TerminalPasteRefusedTitle"),
            Content = new TextBlock { Text = Strings.Error(error), TextWrapping = TextWrapping.Wrap },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true);
    }

    private async Task<bool> ConfirmPasteAsync(string text)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Get("TerminalPasteTitle"),
            Content = new StackPanel
            {
                Spacing = 12,
                Children =
                {
                    new TextBlock { Text = Strings.Get("TerminalPasteMessage"), TextWrapping = TextWrapping.Wrap },
                    // All of it, since all of it is sent.
                    new ScrollViewer
                    {
                        MaxHeight = 320,
                        Content = new TextBlock
                        {
                            Text = text,
                            TextWrapping = TextWrapping.Wrap,
                            IsTextSelectionEnabled = true,
                            FontFamily = new Microsoft.UI.Xaml.Media.FontFamily(_terminal.TerminalFontFamily ?? "Cascadia Mono, Consolas"),
                        },
                    },
                },
            },
            PrimaryButtonText = Strings.Get("TerminalPasteButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true) == ContentDialogResult.Primary;
    }
}
