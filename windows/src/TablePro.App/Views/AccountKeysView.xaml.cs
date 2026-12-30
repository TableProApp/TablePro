using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Settings > Sync > End-to-end encryption (docs/decisions/0030-end-to-end-encryption.md): this computer's keys, the
// devices holding the account's keys, the requests waiting for approval and the reset, as AccountKeysPage and
// ResetKeys read them. A page swapped into the window, as the keyboard shortcuts page is.
public sealed partial class AccountKeysView : UserControl
{
    // How often an approved computer reads the requests waiting for it while the page is on screen.
    private static readonly TimeSpan RequestsInterval = TimeSpan.FromSeconds(5);

    private readonly Workbench _workbench;
    private readonly AccountKeysPage _page;
    private readonly ResetKeys _resets;
    private readonly Microsoft.UI.Dispatching.DispatcherQueueTimer _requests;
    private string? _session;
    private bool _busy;
    private (string Title, string Message)? _failure;

    internal AccountKeysView(Workbench workbench)
    {
        _workbench = workbench;
        InitializeComponent();
        _page = new AccountKeysPage(workbench.Sync.GetKeyFlowsAsync, workbench.StepUp);
        _resets = new ResetKeys(workbench.Sync.GetKeyFlowsAsync, workbench.StepUp, () => DateTimeOffset.Now);
        _page.Changed += (_, _) => Render();
        _resets.Changed += (_, _) => Render();
        _requests = DispatcherQueue.CreateTimer();
        _requests.Interval = RequestsInterval;
        _requests.Tick += async (_, _) =>
        {
            if (!_busy)
            {
                await _page.ReadRequestsAsync().ConfigureAwait(true);
            }
        };
        _session = workbench.SignInSession;
        Loaded += (_, _) =>
        {
            _workbench.SyncKeysChanged -= OnKeysChanged;
            _workbench.SyncKeysChanged += OnKeysChanged;
            _workbench.AccountChanged -= OnAccountChanged;
            _workbench.AccountChanged += OnAccountChanged;
            _requests.Start();
        };
        Unloaded += (_, _) =>
        {
            _workbench.SyncKeysChanged -= OnKeysChanged;
            _workbench.AccountChanged -= OnAccountChanged;
            _requests.Stop();
        };
        Render();
    }

    // Read again each time the page comes back; another account's keys never show while it reads.
    public void Refresh()
    {
        Scroller.ChangeView(null, 0, null, disableAnimation: true);
        ForgetIfSignInChanged();
        _ = RefreshAsync();
    }

    private async Task ReloadAsync()
    {
        await _page.ReloadAsync().ConfigureAwait(true);
        await _resets.LoadAsync().ConfigureAwait(true);
    }

    // As the page comes back: the reads, then a pass for what other devices changed since.
    private async Task RefreshAsync()
    {
        await _page.RefreshAsync().ConfigureAwait(true);
        await _resets.LoadAsync().ConfigureAwait(true);
    }

    // A notice's Approve: the request's approval once a read lists it; one that ended opens nothing, and the page lists
    // what is still open. One asked for during another flow waits for it to end.
    public void Review(string request)
    {
        _page.Review(request);
        _ = ReviewAsync();
    }

    private async Task ReviewAsync()
    {
        // A dialog that opened while the page read takes its turn first.
        do
        {
            await WindowDialogs.WhenFreeAsync().ConfigureAwait(true);
            await _page.ReloadAsync().ConfigureAwait(true);
        }
        while (!WindowDialogs.IsFree);

        if (_busy)
        {
            return;
        }

        if (_page.TakeReview() is { } request)
        {
            await RunAsync(() => ApproveAsync(request)).ConfigureAwait(true);
        }
    }

    private void OnKeysChanged(object? sender, EventArgs e) => _ = ReloadAsync();

    private void OnAccountChanged(object? sender, EventArgs e)
    {
        if (ForgetIfSignInChanged())
        {
            _ = RefreshAsync();
        }
    }

    // Another account's keys, devices and requests never show under this one.
    private bool ForgetIfSignInChanged()
    {
        if (_workbench.SignInSession == _session)
        {
            return false;
        }

        _session = _workbench.SignInSession;
        _failure = null;
        _page.ForgetAccount();
        _resets.ForgetAccount();
        return true;
    }

    private void Render()
    {
        StateHost.Children.Clear();
        ShowBar();
        ShowNotices();
        switch (_page.State)
        {
            case null when _page.StateFailure is { } failure:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysReadFailedTitle"),
                    Strings.Error(failure),
                    ActionButton("KeysTryAgain", "AccountTryAgain", () => ReloadAsync())));
                break;
            case KeyState.Unknown when _page.Pass is KeysPass.Failed failed:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysReadFailedTitle"),
                    Strings.Error(failed.Error),
                    ActionButton("KeysTryAgain", "AccountTryAgain", RefreshAsync)));
                break;
            case KeyState.Unknown when _page.Pass is KeysPass.Done:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysReadFailedTitle"),
                    Strings.Get("KeysUncheckedMessage"),
                    ActionButton("KeysTryAgain", "AccountTryAgain", RefreshAsync)));
                break;
            case null or KeyState.Unknown:
                StateHost.Children.Add(Card("KeysStateCard", Strings.Get("KeysChecking"), null, Ring()));
                break;
            case KeyState.NotIncluded:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysNotIncludedTitle"),
                    Strings.Get("KeysNotIncludedMessage"),
                    null));
                break;
            case KeyState.NoDeviceStore:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysNoDeviceStoreTitle"),
                    Strings.Get("KeysNoDeviceStoreMessage"),
                    null));
                break;
            case KeyState.NoKeys:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysSetUpCardTitle"),
                    Strings.Get("KeysSetUpCardMessage"),
                    ActionButton("KeysSetUpButton", "KeysSetUpButton", SetUpAsync)));
                break;
            case KeyState.NeedsApproval approval:
                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    Strings.Get("KeysNeedsApprovalTitle"),
                    Strings.Get("KeysNeedsApprovalMessage"),
                    Actions(
                        ActionButton("KeysAskButton", "KeysAskForApproval", () => AskForApprovalAsync(approval.Request)),
                        ActionButton("KeysRecoverButton", "KeysUseRecoveryKeyButton", RecoverAsync))));
                break;
            case KeyState.Locked locked:
                var ways = new List<Button>();
                if (AccountKeysPage.CanAskForApproval(locked.Cause))
                {
                    ways.Add(ActionButton("KeysAskButton", "KeysAskForApproval", () => AskForApprovalAsync(null)));
                }

                if (AccountKeysPage.CanRecover(locked.Cause))
                {
                    ways.Add(ActionButton("KeysRecoverButton", "KeysUseRecoveryKeyButton", RecoverAsync));
                }

                var message = SyncText.LockMessage(locked.Cause);
                if (locked.Cause == SyncLockCause.UpdateNeeded)
                {
                    ways.Add(ActionButton("KeysCheckAgain", "KeysCheckAgain", _page.CheckAgainAsync));
                    if (_page.Pass is KeysPass.Failed offline)
                    {
                        message = Strings.Sentences(message, Strings.Error(offline.Error));
                    }
                    else if (_page.CheckedJustNow)
                    {
                        message = Strings.Sentences(message, Strings.Get("KeysCheckedJustNow"));
                    }
                }

                StateHost.Children.Add(Card(
                    "KeysStateCard",
                    SyncText.LockTitle(locked.Cause),
                    message,
                    ways.Count > 0 ? Actions([.. ways]) : null));
                break;
            case KeyState.Approved:
                ShowApproved();
                break;
        }

        ShowResets();
    }

    // What the last action met, until the next one starts.
    private void ShowBar()
    {
        if (_failure is not { } failure)
        {
            KeysBar.IsOpen = false;
            KeysBar.Visibility = Visibility.Collapsed;
            return;
        }

        KeysBar.Title = failure.Title;
        KeysBar.Message = failure.Message;
        KeysBar.Severity = InfoBarSeverity.Error;
        KeysBar.Visibility = Visibility.Visible;
        KeysBar.IsOpen = true;
    }

    private void ShowNotices()
    {
        foreach (var notice in _page.Notices)
        {
            var bar = Bar(
                KeysText.AccountNoticeText(notice),
                notice.Kind == AccountKeyNoticeKind.Conflict ? InfoBarSeverity.Error : InfoBarSeverity.Informational,
                null,
                "KeysAccountNotice");
            bar.IsClosable = true;
            bar.CloseButtonClick += async (_, _) => await DismissAsync(notice).ConfigureAwait(true);
            StateHost.Children.Add(bar);
        }
    }

    private async Task DismissAsync(AccountKeyNotice notice)
    {
        if (await _page.DismissAsync(notice).ConfigureAwait(true) is { } failure)
        {
            _failure = (Strings.Get("KeysDismissFailedTitle"), Strings.Error(failure));
            Render();
        }
    }

    private void ShowApproved()
    {
        StateHost.Children.Add(Card(
            "KeysRecoveryKeyCard",
            Strings.Get("KeysRecoveryKeyTitle"),
            Strings.Get("KeysRecoveryKeyMessage"),
            ActionButton("KeysReplaceButton", "KeysReplaceButton", ReplaceAsync)));
        if (_page.Requests.Count > 0)
        {
            var requests = new SettingsExpander
            {
                Header = Strings.Get("KeysRequestsHeader"),
                Description = Strings.Get("KeysRequestsDescription"),
                IsExpanded = true,
            };
            AutomationProperties.SetAutomationId(requests, "KeysRequests");
            foreach (var request in _page.Requests)
            {
                var name = KeysText.DeviceName(request.DeviceName);
                var approve = ActionButton("KeysApproveRequest", "KeysApproveButton", () => ApproveAsync(request));
                AutomationProperties.SetName(approve, Strings.Format("KeysApproveName", name));
                requests.Items.Add(new SettingsCard
                {
                    Header = name,
                    Description = Strings.Format(
                        "KeysRequestDetail",
                        KeysText.Platform(request.Platform) ?? string.Empty,
                        request.RequestedAt.LocalDateTime),
                    Content = approve,
                });
            }

            StateHost.Children.Add(requests);
        }

        var devices = new SettingsExpander
        {
            Header = Strings.Get("KeysDevicesHeader"),
            Description = Strings.Get("KeysDevicesDescription"),
            IsExpanded = true,
        };
        AutomationProperties.SetAutomationId(devices, "KeysDevices");
        // A list that did not load says so even over the one read before, whose rows may have changed since.
        if (_page.DevicesFailure is { } failure)
        {
            devices.Items.Add(new SettingsCard
            {
                Header = Strings.Get("KeysDevicesFailedTitle"),
                Description = Strings.Error(failure),
                Content = ActionButton("KeysDevicesTryAgain", "AccountTryAgain", () => _page.ReloadAsync()),
            });
        }

        foreach (var device in _page.Devices)
        {
            var name = KeysText.DeviceName(device.Name);
            var card = new SettingsCard { Header = name, Description = KeysText.DeviceDetail(device) };
            if (!device.IsThisDevice)
            {
                var remove = ActionButton("KeysRemoveDevice", "DeviceRemove", () => RemoveAsync(device));
                remove.IsEnabled = _page.Removing is null && !_busy;
                AutomationProperties.SetName(remove, Strings.Format("DeviceRemoveName", name));
                card.Content = _page.Removing == device.KeyDeviceId ? Ring() : remove;
            }

            devices.Items.Add(card);
        }

        StateHost.Children.Add(devices);
    }

    private void ShowResets()
    {
        ResetHost.Children.Clear();
        var shows = _page.ShowsResets;
        ResetHeader.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        if (!shows)
        {
            return;
        }

        if (_resets.Failure is { } failure)
        {
            ResetHost.Children.Add(Bar(Strings.Error(failure), InfoBarSeverity.Error, null, "KeysResetFailure"));
        }

        foreach (var notice in _resets.Notices)
        {
            var bar = Bar(
                KeysText.ResetNoticeText(notice),
                notice.Ended == ResetState.Active ? InfoBarSeverity.Success
                    : notice.WaitsForStepUp is not null ? InfoBarSeverity.Warning : InfoBarSeverity.Informational,
                notice.WaitsForStepUp is { } reset
                    ? ActionButton("KeysResetAskAgain", "KeysResetAskAgain", () => _resets.ProposeAgainAsync(reset))
                    : null,
                "KeysResetNotice");
            bar.IsClosable = true;
            bar.CloseButtonClick += async (_, _) => await _resets.DismissAsync(notice).ConfigureAwait(true);
            ResetHost.Children.Add(bar);
        }

        if (_resets.TeamsWaiting.Count > 0)
        {
            var waiting = Bar(
                KeysText.TeamsWaitingText(_resets.TeamsWaiting),
                InfoBarSeverity.Informational,
                null,
                "KeysResetTeamsWaiting");
            waiting.IsClosable = true;
            waiting.CloseButtonClick += (_, _) => _resets.DismissTeamsWaiting();
            ResetHost.Children.Add(waiting);
        }

        if (_resets.ReplacesRecoveryKey)
        {
            var replace = Bar(
                Strings.Get("KeysResetReplaceRecoveryKey"),
                InfoBarSeverity.Warning,
                null,
                "KeysResetReplaceRecoveryKey");
            replace.IsClosable = true;
            replace.CloseButtonClick += (_, _) => _resets.DismissReplacesRecoveryKey();
            ResetHost.Children.Add(replace);
        }

        if (_resets.Pending is { } pending)
        {
            var actions = new List<Button>();
            if (_resets.CancelsWithoutRecoveryKey)
            {
                actions.Add(ActionButton("KeysResetCancel", "KeysResetCancelButton", () => CancelResetAsync(pending)));
            }

            if (_resets.CancelsWithRecoveryKey)
            {
                actions.Add(ActionButton(
                    _resets.CancelsWithoutRecoveryKey ? "KeysResetCancelWithKey" : "KeysResetCancel",
                    _resets.CancelsWithoutRecoveryKey ? "KeysResetCancelWithKeyButton" : "KeysResetCancelButton",
                    () => CancelResetWithKeyAsync(pending)));
            }

            if (_resets.CanActivate(pending))
            {
                actions.Add(ActionButton("KeysResetFinish", "KeysResetFinishButton", () => ActivateResetAsync(pending)));
            }

            ResetHost.Children.Add(Card(
                "KeysPendingReset",
                Strings.Get("KeysResetPendingTitle"),
                KeysText.PendingResetText(pending),
                Actions([.. actions])));
        }
        else if (_resets.OfferedKind is { } kind)
        {
            ResetHost.Children.Add(Card(
                "KeysResetCard",
                Strings.Get("KeysResetCardTitle"),
                Strings.Get("KeysResetCard_" + kind),
                ActionButton("KeysResetButton", "KeysResetButton", () => ResetAsync(kind))));
        }
        else if (_resets.ResetsAfterSigningOut)
        {
            ResetHost.Children.Add(Card(
                "KeysResetSignOutFirst",
                Strings.Get("KeysResetCardTitle"),
                Strings.Get("KeysResetSignOutFirst"),
                null));
        }
        else if (_resets.ResetsAfterUpdating)
        {
            ResetHost.Children.Add(Card(
                "KeysResetUpdateFirst",
                Strings.Get("KeysResetCardTitle"),
                Strings.Get("KeysResetUpdateFirst"),
                null));
        }
    }

    private async Task SetUpAsync()
    {
        if (await KeyDialogs.RecoveryKeyAsync(this, _workbench, RecoveryKeyPurpose.SetUp).ConfigureAwait(true)
            == KeyDialogResult.AskForApproval)
        {
            await AskForApprovalAsync(null).ConfigureAwait(true);
        }
    }

    private Task ReplaceAsync() => KeyDialogs.RecoveryKeyAsync(this, _workbench, RecoveryKeyPurpose.Replace);

    // A new request, or the one this computer already has open; one that ended asks again with a new one.
    private async Task AskForApprovalAsync(string? open)
    {
        var request = open;
        var result = await KeyDialogs.ApprovalAsync(this, _workbench, null, request).ConfigureAwait(true);
        while (result == KeyDialogResult.AskForApproval)
        {
            request = null;
            result = await KeyDialogs.ApprovalAsync(this, _workbench, null, request).ConfigureAwait(true);
        }

        if (result == KeyDialogResult.TakenBack)
        {
            _failure = (Strings.Get("KeysTakenBackTitle"), Strings.Get("KeysTakenBackPageMessage"));
        }
    }

    private Task<KeyDialogResult> ApproveAsync(ApprovalRequest request) =>
        KeyDialogs.ApprovalAsync(this, _workbench, request, null);

    private Task RecoverAsync() => KeyDialogs.RecoverAsync(this, _workbench);

    private async Task RemoveAsync(KeyDevice device)
    {
        if (await KeyDialogs.RemoveKeyDeviceAsync(this, _workbench, _page, device).ConfigureAwait(true) is { } failure)
        {
            var title = Strings.Format("KeysRemoveFailedTitle", KeysText.DeviceName(device.Name));
            _failure = (title, Strings.Error(failure));
        }
    }

    private Task<KeyDialogResult> ResetAsync(ResetKind kind) => KeyDialogs.ResetAsync(this, _workbench, kind);

    private async Task CancelResetAsync(PendingReset reset)
    {
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Get("KeysResetCancelTitle"),
                Strings.Get("KeysResetCancelMessage"),
                Strings.Get("KeysResetCancelButton"),
                "KeysResetCancelDialog").ConfigureAwait(true))
        {
            await _resets.CancelAsync(reset, null).ConfigureAwait(true);
        }
    }

    private async Task CancelResetWithKeyAsync(PendingReset reset)
    {
        if (await KeyDialogs.AskRecoveryKeyAsync(
                this,
                Strings.Get("KeysResetCancelTitle"),
                Strings.Get("KeysResetCancelWithKeyMessage"),
                Strings.Get("KeysResetCancelButton")).ConfigureAwait(true) is { } key)
        {
            await _resets.CancelAsync(reset, key).ConfigureAwait(true);
        }
    }

    private async Task ActivateResetAsync(PendingReset reset)
    {
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Get("KeysResetFinishTitle"),
                Strings.Get("KeysResetFinishMessage"),
                Strings.Get("KeysResetFinishButton"),
                "KeysResetFinishDialog").ConfigureAwait(true))
        {
            await _resets.ActivateAsync(reset).ConfigureAwait(true);
        }
    }

    // One flow at a time from this page; the page reads again once it ends.
    private Button ActionButton(string automationId, string text, Func<Task> run)
    {
        var button = new Button { Content = Strings.Get(text), IsEnabled = !_busy };
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += async (_, _) => await RunAsync(run).ConfigureAwait(true);
        return button;
    }

    private async Task RunAsync(Func<Task> run)
    {
        if (_busy)
        {
            return;
        }

        _busy = true;
        _failure = null;
        Render();
        try
        {
            await run().ConfigureAwait(true);
        }
        finally
        {
            _busy = false;
            await ReloadAsync().ConfigureAwait(true);
        }

        if (_page.PendingReview is not null)
        {
            await ReviewAsync().ConfigureAwait(true);
        }
    }

    private static StackPanel Actions(params Button[] buttons)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var button in buttons)
        {
            row.Children.Add(button);
        }

        return row;
    }

    private static SettingsCard Card(string automationId, string header, string? description, object? content)
    {
        var card = new SettingsCard { Header = header };
        if (description is not null)
        {
            card.Description = description;
        }

        if (content is not null)
        {
            card.Content = content;
        }

        AutomationProperties.SetAutomationId(card, automationId);
        return card;
    }

    private static InfoBar Bar(string message, InfoBarSeverity severity, Button? action, string automationId)
    {
        var bar = new InfoBar
        {
            Message = message,
            Severity = severity,
            ActionButton = action,
            IsClosable = false,
            IsOpen = true,
        };
        AutomationProperties.SetAutomationId(bar, automationId);
        return bar;
    }

    private static ProgressRing Ring() => new() { Width = 20, Height = 20, IsActive = true };
}
