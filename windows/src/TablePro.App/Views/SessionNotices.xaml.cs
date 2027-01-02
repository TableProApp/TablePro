using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// What the user should know of the connection while they work: its health, a change that waits for a reconnect, a
// transaction held by a tab that is not shown, and what the core warned of as it opened.
public sealed partial class SessionNotices : UserControl
{
    private Workbench? _workbench;
    private OpenConnection? _connection;
    private Func<CredentialDialogs>? _prompt;
    private DatabaseSession? _session;
    private CancellationTokenSource? _watching;
    private CancellationTokenSource? _recoveringHostKey;
    private HostKeyFailure? _hostKeyFailure;

    public SessionNotices()
    {
        InitializeComponent();
        KeyNotUsedBar.Closed += OnWarningClosed;
        TlsNotUsedBar.Closed += OnWarningClosed;
        PasswordExpiresBar.Closed += OnWarningClosed;
    }

    // The position of the tab that holds the transaction.
    internal event EventHandler<int>? TabRequested;

    internal event EventHandler? CameBack;

    internal void Attach(Workbench workbench, OpenConnection connection, Func<CredentialDialogs> prompt)
    {
        _workbench = workbench;
        _connection = connection;
        _prompt = prompt;
    }

    internal void Stop()
    {
        CancelRecovery();
        _hostKeyFailure = null;
        _session = null;
        _watching?.Cancel();
        _watching = null;
        HealthBar.IsOpen = false;
        ElsewhereBar.IsOpen = false;
        HideChangesOnConnect();
        ShowWarnings([]);
    }

    internal void CancelRecovery() => _recoveringHostKey?.Cancel();

    // The tab shown names its own transaction; this bar names one another tab holds.
    internal void ShowElsewhere(IReadOnlyList<HeldTab> tabs)
    {
        if (WorkspaceNotices.Elsewhere(tabs) is not { } elsewhere)
        {
            ElsewhereBar.IsOpen = false;
            return;
        }

        var message = elsewhere.Count > 1
            ? Strings.Plural("TransactionElsewhereTabs", elsewhere.Count, elsewhere.Count)
            : Strings.Format(
                elsewhere.Transaction == TransactionState.Failed ? "TransactionElsewhereFailed" : "TransactionElsewhere",
                elsewhere.Title);
        ShowTransactionTabButton.Tag = elsewhere.Target;
        if (!ElsewhereBar.IsOpen || ElsewhereBar.Message != message)
        {
            ElsewhereBar.Message = message;
            // Narrator reads an InfoBar when it opens, not when its text changes.
            ElsewhereBar.IsOpen = false;
            ElsewhereBar.IsOpen = true;
        }
    }

    private void OnShowTransactionTab(object sender, RoutedEventArgs e)
    {
        if (ShowTransactionTabButton.Tag is int target)
        {
            TabRequested?.Invoke(this, target);
        }
    }

    internal async void Watch(DatabaseSession session)
    {
        _session = session;
        _watching?.Cancel();
        using var watching = new CancellationTokenSource();
        _watching = watching;
        var health = session.Health;
        ShowHealth(health);
        try
        {
            while (!watching.IsCancellationRequested)
            {
                health = await session.WaitForHealthChangeAsync(health, watching.Token).ConfigureAwait(true);
                if (!ReferenceEquals(_session, session) || watching.IsCancellationRequested)
                {
                    break;
                }

                ShowHealth(health);
                if (health is SessionHealth.Online)
                {
                    CameBack?.Invoke(this, EventArgs.Empty);
                }
            }
        }
        catch (Exception exception) when (exception is TableProException or OperationCanceledException or ObjectDisposedException)
        {
            // The session closed, or the workspace stopped watching it.
        }
        finally
        {
            if (ReferenceEquals(_watching, watching))
            {
                _watching = null;
            }
        }
    }

    // A saved change only a new connection takes, kept back because a held transaction would go with this one.
    internal void ShowChangesOnConnect(bool asksBeforeWrites)
    {
        ChangesBar.Title = Strings.Get("ChangesOnConnectTitle");
        ChangesBar.Message = asksBeforeWrites ? Strings.Get("ChangesOnConnectAsks") : string.Empty;
        // A closed InfoBar keeps its margin, so the bar is collapsed while it is closed.
        ChangesBar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        ChangesBar.IsOpen = false;
        ChangesBar.IsOpen = true;
    }

    internal bool ShowsChangesOnConnect => ChangesBar.IsOpen;

    internal void HideChangesOnConnect()
    {
        ChangesBar.IsOpen = false;
        ChangesBar.Visibility = Visibility.Collapsed;
    }

    internal void ShowWarnings(IReadOnlyList<ConnectionWarning> warnings)
    {
        Show(KeyNotUsedBar, warnings.OfType<ConnectionWarning.EncryptionKeyNotUsed>().Any());
        ShowText(TlsNotUsedBar, warnings.OfType<ConnectionWarning.TlsNotUsed>().FirstOrDefault());
        ShowText(PasswordExpiresBar, warnings.OfType<ConnectionWarning.PasswordExpires>().FirstOrDefault());
    }

    private static void ShowText(InfoBar bar, ConnectionWarning? warning)
    {
        bar.Message = warning is null ? string.Empty : ConnectionWarningText.For(warning);
        Show(bar, warning is not null);
    }

    private static void Show(InfoBar bar, bool shown)
    {
        bar.Visibility = shown ? Visibility.Visible : Visibility.Collapsed;
        bar.IsOpen = shown;
    }

    // A closed InfoBar keeps its margin, as ChangesBar's does.
    private static void OnWarningClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        sender.Visibility = sender.IsOpen ? Visibility.Visible : Visibility.Collapsed;

    private void ShowHealth(SessionHealth health)
    {
        var hostKey = health is SessionHealth.Failed { Reason.HostKey: { TrustAllowed: true } failure }
            ? failure : null;
        if (hostKey != _hostKeyFailure)
        {
            CancelRecovery();
            _hostKeyFailure = hostKey;
        }

        if (WorkspaceNotices.For(health) is not { } notice)
        {
            HealthBar.IsOpen = false;
            return;
        }

        HealthBar.Severity = notice.Kind == HealthNoticeKind.Failed ? InfoBarSeverity.Error : InfoBarSeverity.Warning;
        HealthBar.Title = notice.Kind switch
        {
            HealthNoticeKind.Reconnecting => Strings.Format("HealthReconnecting", notice.Attempt),
            HealthNoticeKind.Offline => Strings.Get("HealthOffline"),
            _ => Strings.Get("HealthFailed"),
        };
        HealthBar.Message = notice.Reason is { } reason ? Strings.Error(reason) : string.Empty;
        ReconnectButton.Visibility = notice.OffersReconnect ? Visibility.Visible : Visibility.Collapsed;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        HealthBar.IsOpen = false;
        HealthBar.IsOpen = true;
    }

    private async void OnReconnect(object sender, RoutedEventArgs e)
    {
        var session = _session;
        if (session is null || _recoveringHostKey is not null || _workbench is not { } workbench || _prompt is not { } prompt)
        {
            return;
        }

        if (_hostKeyFailure is not { } failure || _connection?.ConnectionId is not { } id)
        {
            session.Reconnect();
            return;
        }

        using var recovering = new CancellationTokenSource();
        _recoveringHostKey = recovering;
        ReconnectButton.IsEnabled = false;
        try
        {
            var snapshot = await workbench.Library.GetSnapshotAsync().ConfigureAwait(true);
            recovering.Token.ThrowIfCancellationRequested();
            var saved = snapshot.Connections.FirstOrDefault(connection => connection.Id == id);
            if (saved is null || !await prompt().RecoverHostKeyAsync(
                workbench.Core, saved, failure, recovering.Token).ConfigureAwait(true))
            {
                return;
            }

            recovering.Token.ThrowIfCancellationRequested();
            if (ReferenceEquals(_session, session) && _hostKeyFailure == failure)
            {
                session.Reconnect();
            }
        }
        catch (OperationCanceledException)
        {
            // Closing the workspace or a new health state ends this recovery attempt.
        }
        catch (TableProException exception)
        {
            if (ReferenceEquals(_session, session) && !recovering.IsCancellationRequested)
            {
                HealthBar.Message = Strings.Error(exception.Error);
            }
        }
        finally
        {
            if (ReferenceEquals(_recoveringHostKey, recovering))
            {
                _recoveringHostKey = null;
                ReconnectButton.IsEnabled = true;
            }
        }
    }
}
