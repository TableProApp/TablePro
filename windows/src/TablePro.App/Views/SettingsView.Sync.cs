using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// Settings' Sync section (docs/decisions/0029-tablepro-sync.md): Off or TablePro Sync, its status, the server's
// switches and the categories, laid out as SyncPane decides.
public sealed partial class SettingsView
{
    private bool _syncChoosing;
    private object? _teamKeysDescription;
    private bool _syncingNow;

    // The dialogs close while a choice is saved, so a second Resolve would show the conflict being settled.
    private bool _syncResolving;
    private bool _identityChoosing;
    private bool _syncKeysRunning;
    private CoreError? _syncProblem;
    private CoreError? _identityProblem;

    private void LoadSync()
    {
        var sync = _workbench.Settings.Sync;
        SyncConnectionsSwitch.IsOn = sync.Connections;
        SyncGroupsSwitch.IsOn = sync.GroupsAndTags;
        SyncSavedQueriesSwitch.IsOn = sync.SavedQueries;
        SyncTableFavoritesSwitch.IsOn = sync.TableFavorites;
        SyncDatabaseFavoritesSwitch.IsOn = sync.DatabaseFavorites;
        SyncSettingsSwitch.IsOn = sync.Settings;
        SyncProviderBox.SelectedIndex = sync.Provider == SyncProvider.TableProSync ? 1 : 0;
    }

    private void OnSyncChanged(object? sender, EventArgs e) => ShowSync();

    private void ShowSync()
    {
        var sync = _workbench.Settings.Sync;
        var host = _workbench.Sync;
        var pane = SyncPane.For(new SyncPaneInputs(
            sync.Provider,
            _workbench.SyncAccess,
            host.Status,
            host.Scopes,
            host.Keys,
            host.OpenFailure,
            host.AccountChoice is not null,
            _workbench.SyncChoices,
            _workbench.ServerLicense,
            _workbench.TeamLibrary.Conflicts.Count)) with { InVaults = _workbench.TeamLibrary.HasVaults };
        _loading = true;
        LoadSync();
        SyncPasswordsSwitch.IsOn = pane.PasswordsSwitch(sync);
        _loading = false;
        SyncProviderTableProSyncItem.IsEnabled = pane.OffersTableProSync;
        SyncProviderBox.IsEnabled = !_syncChoosing && !host.IsMoving && !pane.ProviderLocked;
        SyncProviderCard.Description = pane.ProviderLocked
            ? Strings.Get(_workbench.Policy.IsRefused ? "SyncPolicyUnreadable" : "SyncProviderManaged")
            : SyncText.ProviderSummary(sync.Provider);
        ShowSyncNotice(pane);
        ShowSyncGate(pane.ShowsGate);
        ShowSyncPolicies(pane.ServerPolicies);
        ShowSyncStatus(pane);
        ShowSyncWaiting(pane);
        SyncCategoriesExpander.Visibility = pane.ShowsCategories ? Visibility.Visible : Visibility.Collapsed;
        SyncKeysCard.Visibility = _workbench.SignInSession is null ? Visibility.Collapsed : Visibility.Visible;
        SyncKeysCard.Description = KeysSummary(host.Keys);
        // Every team member compares words here, not only those who manage the team's keys.
        SyncTeamKeysCard.Visibility = _workbench.TeamLibraryAvailable
            && (_workbench.TeamLibrary.NeedsTeamKeysPage || _workbench.TeamVaults.Offered.Count > 0)
            ? Visibility.Visible
            : Visibility.Collapsed;
        _teamKeysDescription ??= SyncTeamKeysCard.Description;
        SyncTeamKeysCard.Description = _workbench.TeamVaults.Offered.Count > 0
            ? Strings.Get("SyncTeamKeysWithVaults")
            : _teamKeysDescription;

        SyncPasswordsCard.IsEnabled = sync.Connections && !pane.PasswordsOffOnServer;
        SyncPasswordsCard.Description = Strings.Get(pane.PasswordsOffOnServer
            ? "SyncPasswordsOffOnServer"
            : "SyncPasswordsEncrypted");
    }

    private void ShowSyncStatus(SyncPane pane)
    {
        if (pane.Status is not { } kind)
        {
            SyncStatusCard.Visibility = Visibility.Collapsed;
            return;
        }

        var busy = _syncingNow || kind is SyncStatusKind.Syncing or SyncStatusKind.Starting;
        SyncStatusCard.Visibility = Visibility.Visible;
        SyncStatusCard.Header = SyncText.Header(pane);
        SyncStatusCard.Description = _syncProblem is { } problem ? Strings.Error(problem) : SyncText.Detail(pane);
        SyncStatusIcon.Glyph = pane.WaitsInStatus ? SyncText.WaitingGlyph : SyncText.Glyph(kind);
        SyncProgress.IsActive = busy;
        SyncProgress.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        SyncNowButton.Visibility = pane.OffersSyncNow ? Visibility.Visible : Visibility.Collapsed;
        SyncNowButton.IsEnabled = !busy;
        SyncReviewButton.Visibility = pane.OffersReview ? Visibility.Visible : Visibility.Collapsed;
        SyncResolveButton.Visibility = pane.OffersResolve ? Visibility.Visible : Visibility.Collapsed;
        SyncResolveButton.IsEnabled = !_syncResolving;
        ShowKeyAction(SyncRecoverButton, "KeysUseRecoveryKeyButton", pane.OffersRecovery);
        ShowKeyAction(SyncSetUpKeyButton, "KeysSetUpButton", pane.OffersRecoveryKeySetup);
        ShowKeyAction(SyncApproveButton, "SyncUploadKeysAction_ApproveThisPc", pane.OffersApproval);
    }

    private void ShowKeyAction(Button button, string name, bool shows)
    {
        button.Content = Strings.Get(name);
        button.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        button.IsEnabled = !_syncKeysRunning;
    }

    // One key dialog at a time.
    private async Task RunKeyActionAsync(Func<Task> action)
    {
        if (_syncKeysRunning)
        {
            return;
        }

        _syncKeysRunning = true;
        ShowSync();
        try
        {
            await action().ConfigureAwait(true);
        }
        finally
        {
            _syncKeysRunning = false;
            ShowSync();
        }
    }

    private async void OnSyncApprove(object sender, RoutedEventArgs e) =>
        await RunKeyActionAsync(() => ApproveThisComputerAsync(
            _workbench.Sync.Keys is KeyState.NeedsApproval waiting ? waiting.Request : null)).ConfigureAwait(true);

    private async void OnSyncRecover(object sender, RoutedEventArgs e) =>
        await RunKeyActionAsync(() => KeyDialogs.RecoverAsync(this, _workbench)).ConfigureAwait(true);

    private async void OnSyncSetUpKey(object sender, RoutedEventArgs e) =>
        await RunKeyActionAsync(async () =>
        {
            var made = await KeyDialogs.RecoveryKeyAsync(this, _workbench, RecoveryKeyPurpose.SetUp).ConfigureAwait(true);
            if (made == KeyDialogResult.AskForApproval)
            {
                await ApproveThisComputerAsync(null).ConfigureAwait(true);
            }
        }).ConfigureAwait(true);

    private void ShowSyncWaiting(SyncPane pane)
    {
        SyncWaitingCard.Visibility = pane.ShowsWaitingCard ? Visibility.Visible : Visibility.Collapsed;
        SyncWaitingCard.Header = pane.ShowsWaitingCard ? SyncText.Waiting(pane, pane.Waits[0]) : string.Empty;
        SyncWaitingCard.Description = pane.ShowsWaitingCard ? SyncText.WaitingLines(pane, pane.WaitsUnderTitle) : string.Empty;
        SyncWaitingReviewButton.Visibility = pane.OffersReview ? Visibility.Visible : Visibility.Collapsed;
        SyncWaitingResolveButton.Visibility = pane.OffersResolve ? Visibility.Visible : Visibility.Collapsed;
        SyncWaitingResolveButton.IsEnabled = !_syncResolving;
    }

    private void OnSyncReview(object sender, RoutedEventArgs e) => _shell.ShowSyncApprovals();

    private async void OnSyncResolve(object sender, RoutedEventArgs e)
    {
        if (_syncResolving)
        {
            return;
        }

        _syncResolving = true;
        ShowSync();
        try
        {
            await TeamDialogs.ResolveConflictsAsync(this, _workbench).ConfigureAwait(true);
        }
        finally
        {
            _syncResolving = false;
            ShowSync();
        }
    }

    // A server's switch is stated where the choice of provider is, as the macOS pane states it.
    private void ShowSyncPolicies(IReadOnlyList<SyncServerPolicy> policies)
    {
        SyncPoliciesHost.Children.Clear();
        foreach (var policy in policies)
        {
            var bar = new InfoBar
            {
                Message = SyncText.Policy(policy),
                Severity = policy == SyncServerPolicy.PersonalSyncOff
                    ? InfoBarSeverity.Warning
                    : InfoBarSeverity.Informational,
                IsClosable = false,
                IsOpen = true,
            };
            AutomationProperties.SetAutomationId(bar, "SyncPolicy_" + policy);
            SyncPoliciesHost.Children.Add(bar);
        }

        SyncPoliciesHost.Visibility = policies.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    private void ShowSyncNotice(SyncPane pane)
    {
        if (pane.Notice != SyncNotice.NewIdentity)
        {
            _identityProblem = null;
        }

        switch (pane.Notice)
        {
            case SyncNotice.NewIdentity:
                ShowNewIdentity();
                break;
            case SyncNotice.UploadsPaused:
                ShowSyncBar(
                    Strings.Get("SyncUploadsPausedTitle"),
                    Strings.Get(pane.SelfHosted ? "SyncUploadsPausedServerMessage" : "SyncUploadsPausedMessage"),
                    InfoBarSeverity.Warning,
                    null);
                break;
            case SyncNotice.AwaitsUpload:
                var review = new Button { Content = Strings.Get("SyncReviewUpload"), IsEnabled = !_syncChoosing };
                AutomationProperties.SetAutomationId(review, "SyncReviewUpload");
                review.Click += (_, _) => StartSyncChoice(SyncProvider.TableProSync);
                ShowSyncBar(
                    Strings.Get("SyncOrganizationUsesTitle"),
                    Strings.Get("SyncOrganizationUsesMessage"),
                    InfoBarSeverity.Informational,
                    review);
                break;
            case SyncNotice.Grace:
                ShowSyncBar(
                    Strings.Get("SyncServerGraceTitle"),
                    pane.GraceEndsAt is { } ends
                        ? Strings.Format("SyncServerGraceUntil", ends.LocalDateTime)
                        : Strings.Get("SyncServerGraceMessage"),
                    InfoBarSeverity.Informational,
                    null);
                break;
            default:
                SyncBar.IsOpen = false;
                SyncBar.Visibility = Visibility.Collapsed;
                break;
        }
    }

    // Nothing goes up to another account or server until the person picks (core ADR 0054, Another account or server).
    private void ShowNewIdentity()
    {
        var plan = _workbench.Sync.AccountChoice;
        var message = _identityProblem is { } problem
            ? Strings.Error(problem)
            : plan is { Unsent: > 0 }
                ? Strings.Sentences(
                    Strings.Get("SyncNewIdentityMessage"),
                    Strings.Plural("SyncNewIdentityUnsent", plan.Unsent, plan.Unsent))
                : Strings.Get("SyncNewIdentityMessage");
        var choices = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Margin = new Thickness(0, 0, 0, 12) };
        choices.Children.Add(IdentityButton("SyncStartEmpty", NewIdentityChoice.StartEmpty, plan));
        choices.Children.Add(IdentityButton("SyncMoveMyData", NewIdentityChoice.MoveMyData, plan));
        ShowSyncBar(Strings.Get("SyncNewIdentityTitle"), message, InfoBarSeverity.Warning, null);
        SyncBar.Content = choices;
    }

    private Button IdentityButton(string name, NewIdentityChoice choice, NewIdentityPlan? plan)
    {
        var button = new Button
        {
            Content = Strings.Get(name),
            IsEnabled = plan is not null && !_identityChoosing,
        };
        AutomationProperties.SetAutomationId(button, name);
        if (plan is not null)
        {
            button.Click += async (_, _) => await ChooseIdentityAsync(choice, plan).ConfigureAwait(true);
        }

        return button;
    }

    // An answer for an account that changed meanwhile is refused, and the host reads the choice again.
    private async Task ChooseIdentityAsync(NewIdentityChoice choice, NewIdentityPlan plan)
    {
        _identityChoosing = true;
        _identityProblem = null;
        ShowSync();
        try
        {
            await _workbench.Sync.ChooseForNewIdentityAsync(choice, plan).ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            CrashLog.Note("sync new identity", exception.Code);
            _identityProblem = exception.Error;
        }
        finally
        {
            _identityChoosing = false;
        }

        ShowSync();
    }

    // The plan's gate stands in place of the status, with the action it offers (docs/decisions/0023).
    private void ShowSyncGate(bool shows)
    {
        if (!shows || _workbench.Gate(PlanFeatures.ServiceSync) is not { } notice)
        {
            SyncGateBar.IsOpen = false;
            SyncGateBar.Visibility = Visibility.Collapsed;
            return;
        }

        var action = new Button { Content = LicenseText.Action(notice, notice.Action) };
        AutomationProperties.SetAutomationId(action, "SyncGateAction");
        if (notice.Action == LicenseAction.Purchase)
        {
            ShowPurchaseHint(action, _workbench.Purchase(SupportReferrer.Gate(PlanFeatures.ServiceSync)).Page);
        }

        action.Click += async (_, _) => await PerformGateActionAsync(notice.Action).ConfigureAwait(true);
        SyncGateBar.Title = LicenseText.Title(notice, PlanFeatures.ServiceSync);
        SyncGateBar.Message = LicenseText.Message(notice, PlanFeatures.ServiceSync);
        SyncGateBar.Severity = InfoBarSeverity.Warning;
        SyncGateBar.ActionButton = action;
        SyncGateBar.Visibility = Visibility.Visible;
        SyncGateBar.IsOpen = true;
    }

    private async Task PerformGateActionAsync(LicenseAction action)
    {
        switch (action)
        {
            case LicenseAction.SignIn:
                await SignInAsync().ConfigureAwait(true);
                break;
            case LicenseAction.TryAgain:
                await RefreshAccountAsync().ConfigureAwait(true);
                break;
            case LicenseAction.Purchase:
                await _workbench.OpenPurchaseAsync(SupportReferrer.Gate(PlanFeatures.ServiceSync));
                break;
            default:
                ShowAccountSection();
                break;
        }
    }

    private void ShowSyncBar(string title, string message, InfoBarSeverity severity, Button? action)
    {
        SyncBar.Title = title;
        SyncBar.Message = message;
        SyncBar.Severity = severity;
        SyncBar.ActionButton = action;
        SyncBar.Content = null;
        SyncBar.Visibility = Visibility.Visible;
        SyncBar.IsOpen = true;
    }

    // Disabling the box inside its own SelectionChanged fails the UI Automation Select that chose it, so it runs after.
    private void OnSyncProviderChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || SyncProviderBox.SelectedItem is not ComboBoxItem { Tag: string tag })
        {
            return;
        }

        StartSyncChoice(Enum.Parse<SyncProvider>(tag));
    }

    // From the box, or from the organization's notice when its policy chose TablePro Sync and the box is locked.
    private void StartSyncChoice(SyncProvider chosen)
    {
        if (chosen == _workbench.Settings.Sync.Provider || _syncChoosing)
        {
            return;
        }

        _syncChoosing = DispatcherQueue.TryEnqueueUi(
            async () => await ChooseSyncProviderAsync(chosen).ConfigureAwait(true));
    }

    // The stored provider changes only once the core side of the choice returned, so the box goes back to it after.
    private async Task ChooseSyncProviderAsync(SyncProvider chosen)
    {
        ShowSync();
        try
        {
            if (chosen == SyncProvider.Off)
            {
                await _workbench.Sync.TurnOffAsync().ConfigureAwait(true);
            }
            else if (await _shell.RequirePlanAsync(PlanFeatures.ServiceSync).ConfigureAwait(true))
            {
                await UploadAsync().ConfigureAwait(true);
            }
        }
        finally
        {
            _syncChoosing = false;
            ShowSync();
        }
    }

    // The keys come before the upload: the key dialogs run between two openings of the upload dialog.
    private async Task UploadAsync()
    {
        while (true)
        {
            var (result, request) = await SyncUploadDialog.ShowAsync(this, _workbench).ConfigureAwait(true);
            switch (result)
            {
                case UploadDialogResult.SetUpRecoveryKey:
                    var made = await KeyDialogs.RecoveryKeyAsync(this, _workbench, RecoveryKeyPurpose.SetUp)
                        .ConfigureAwait(true);
                    if (made == KeyDialogResult.Done
                        || (made == KeyDialogResult.AskForApproval && await ApproveThisComputerAsync(null).ConfigureAwait(true)))
                    {
                        continue;
                    }

                    return;
                case UploadDialogResult.ApproveThisComputer:
                    if (await ApproveThisComputerAsync(request).ConfigureAwait(true))
                    {
                        continue;
                    }

                    return;
                case UploadDialogResult.OpenEncryptionSettings:
                    _shell.ShowAccountKeys();
                    return;
                default:
                    return;
            }
        }
    }

    // A request that ended asks again with a new one; true once this computer is approved.
    private async Task<bool> ApproveThisComputerAsync(string? open)
    {
        var request = open;
        while (true)
        {
            var result = await KeyDialogs.ApprovalAsync(this, _workbench, null, request).ConfigureAwait(true);
            if (result != KeyDialogResult.AskForApproval)
            {
                return result == KeyDialogResult.Done;
            }

            request = null;
        }
    }

    private void OnSyncKeysCard(object sender, RoutedEventArgs e) => _shell.ShowAccountKeys();

    private void OnSyncTeamKeysCard(object sender, RoutedEventArgs e) => _shell.ShowTeamKeys();

    private static string KeysSummary(KeyState? keys) => keys switch
    {
        KeyState.Approved => Strings.Get("SyncKeysOn"),
        KeyState.NeedsApproval => Strings.Get("SyncStatusNeedsApproval"),
        KeyState.NoKeys => Strings.Get("SyncKeysNotSetUp"),
        KeyState.Locked locked => SyncText.LockTitle(locked.Cause),
        _ => Strings.Get("SyncKeysDescription"),
    };

    private void OnSyncCategoryToggled(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }

        var connections = SyncConnectionsSwitch.IsOn;
        var groups = SyncGroupsSwitch.IsOn;
        var savedQueries = SyncSavedQueriesSwitch.IsOn;
        var tableFavorites = SyncTableFavoritesSwitch.IsOn;
        var databaseFavorites = SyncDatabaseFavoritesSwitch.IsOn;
        var appSettings = SyncSettingsSwitch.IsOn;
        _workbench.UpdateSettings(settings => settings with
        {
            Sync = (settings.Sync with
            {
                GroupsAndTags = groups,
                SavedQueries = savedQueries,
                TableFavorites = tableFavorites,
                DatabaseFavorites = databaseFavorites,
                Settings = appSettings,
            }).WithConnections(connections),
        });
        ShowSync();
    }

    // Its own handler: while the server holds passwords the switch shows off, and that is never the person's choice.
    private void OnSyncPasswordsToggled(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }

        var passwords = SyncPasswordsSwitch.IsOn;
        _workbench.UpdateSettings(settings => settings with { Sync = settings.Sync with { Passwords = passwords } });
        ShowSync();
    }

    private async void OnSyncNow(object sender, RoutedEventArgs e)
    {
        _syncingNow = true;
        _syncProblem = null;
        ShowSync();
        _syncProblem = await _workbench.Sync.SyncNowAsync().ConfigureAwait(true);
        _syncingNow = false;
        ShowSync();
    }
}
