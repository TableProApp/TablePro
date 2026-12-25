using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App;

// The license ask, Support TablePro and the paid-feature gate (docs/decisions/0032-support-ask-from-the-core.md). The
// primary counts the days of use and keeps the window in use; the ask shows on that window.
public sealed partial class MainWindow
{
    // The UI tests set it so the ask does not wait out the core's minutes after launch.
    private const string AskQuietVariable = "TABLEPRO_LICENSE_ASK_QUIET_SECONDS";

    // Someone still typing after a run is looked at again a few times, then the ask waits for the next run.
    private const int AskLooks = 3;

    private long? _launchedAt;
    private TimeSpan _askLaunchWait;
    private MainWindow? _windowInUse;
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? _askTimer;
    private int _askLooksLeft;

    private static DateOnly Today => DateOnly.FromDateTime(DateTime.Now);

    // The primary's alone, once its window is up.
    internal void StartLicenseAsk()
    {
        _launchedAt = Stopwatch.GetTimestamp();
        _askLaunchWait = LicenseAsk.LaunchWait(Environment.GetEnvironmentVariable(AskQuietVariable));
        RecordUse();
        var askTimer = DispatcherQueue.CreateTimer();
        askTimer.IsRepeating = false;
        askTimer.Interval = Support.Timing.InputIdle;
        askTimer.Tick += OnAskTimer;
        _askTimer = askTimer;
        var dayTimer = DispatcherQueue.CreateTimer();
        dayTimer.IsRepeating = false;
        dayTimer.Interval = UntilTomorrow();
        dayTimer.Tick += OnDayTimer;
        dayTimer.Start();
        _workbench.AccountChanged += OnAccountKnown;
        Closed += (_, _) =>
        {
            askTimer.Stop();
            dayTimer.Stop();
            _workbench.AccountChanged -= OnAccountKnown;
        };
    }

    // A query that finished without an error is the one moment the ask may come, once the person pauses after it.
    private void NoteQueryFinished()
    {
        _workbench.UpdateSettings(LicenseAsk.RecordQuery);
        if (_askTimer is not { } timer)
        {
            return;
        }

        _askLooksLeft = AskLooks;
        timer.Stop();
        timer.Start();
    }

    void Views.IWorkspaceHost.NoteQueryFinished() => _primary.NoteQueryFinished();

    private void OnAskTimer(Microsoft.UI.Dispatching.DispatcherQueueTimer timer, object args)
    {
        if (AskIfDue() && --_askLooksLeft > 0)
        {
            timer.Start();
        }
    }

    // A day that turns while a window stays in front still counts.
    private void OnDayTimer(Microsoft.UI.Dispatching.DispatcherQueueTimer timer, object args)
    {
        if (_windowInUse is not null)
        {
            RecordUse();
        }

        timer.Interval = UntilTomorrow();
        timer.Start();
    }

    // A second into the next local day; a clock change at worst makes it look once more.
    private static TimeSpan UntilTomorrow()
    {
        var wait = DateTime.Today.AddDays(1).AddSeconds(1) - DateTime.Now;
        return wait > TimeSpan.FromSeconds(1) ? wait : TimeSpan.FromSeconds(1);
    }

    // Whether this person has paid is known only once the account has read its file; a license found later ends it.
    private void OnAccountKnown(object? sender, EventArgs e)
    {
        if (_workbench.HasPaid is true)
        {
            CloseLicenseAsk();
        }
    }

    private void CloseLicenseAsk()
    {
        foreach (var window in AllWindows)
        {
            window.LicenseAskTip.IsOpen = false;
        }
    }

    private void NoteActivation(MainWindow window, bool active)
    {
        if (!active)
        {
            if (ReferenceEquals(_windowInUse, window))
            {
                _windowInUse = null;
            }

            return;
        }

        // The app came to the front: TablePro Sync looks for what changed elsewhere meanwhile.
        var cameToFront = _windowInUse is null;
        if (cameToFront)
        {
            _workbench.Sync.Wake(Interop.SyncPassReason.Foreground);
        }

        _windowInUse = window;
        // A request held while notifications were off shows its bar now.
        if (cameToFront)
        {
            ReadApprovals();
        }

        if (_launchedAt is not null)
        {
            RecordUse();
        }
    }

    private void RecordUse() => _workbench.UpdateSettings(settings => LicenseAsk.RecordUse(settings, Today));

    private bool IsBusy => _open.Any(open => open.View.IsBusy);

    // Each check is cheap, and the first that fails ends the look; true only when the moment was not quiet yet.
    private bool AskIfDue()
    {
        if (_launchedAt is not { } launched || _closing || _checkingClose)
        {
            return false;
        }

        if (WindowInterop.SinceLastInput() is not { } sinceInput
            || !LicenseAsk.IsQuietMoment(
                Stopwatch.GetElapsedTime(launched), _askLaunchWait, sinceInput, AllWindows.Any(each => each.IsBusy)))
        {
            return true;
        }

        if (_workbench.HasPaid is not false
            || !LicenseAsk.IsDue(_workbench.Settings, hasPaid: false, Today)
            || _windowInUse is not { _isSpare: false } window
            || !window.AppWindow.IsVisible
            || AllWindows.Any(each => WindowDialogs.IsOpen(each.Content.XamlRoot)))
        {
            return false;
        }

        _workbench.UpdateSettings(settings => LicenseAsk.Asked(settings, Today));
        window.ShowLicenseAsk(_workbench.Settings.UsageDays);
        return false;
    }

    // Its close button is Not now, which keeps nothing: the day it showed already holds off the next ask.
    private void ShowLicenseAsk(int days)
    {
        LicenseAskTip.Title = Strings.Plural("LicenseAskTitle", days, days);
        // Someone who bought a license on another computer only has to sign in here.
        LicenseAskSignIn.Visibility =
            _workbench.AccountStatus.State == AccountState.SignedIn ? Visibility.Collapsed : Visibility.Visible;
        LicenseAskTip.IsOpen = true;
        _workbench.UsageData?.SupportAskShown();
    }

    private async void OnLicenseAskBuy(TeachingTip sender, object args)
    {
        LicenseAskTip.IsOpen = false;
        NoteAskAnswer(SupportAskAnswer.Buy);
        await _workbench.OpenPurchaseAsync(SupportReferrer.Ask);
    }

    private void OnLicenseAskNotNow(TeachingTip sender, object args) => NoteAskAnswer(SupportAskAnswer.NotNow);

    private void NoteAskAnswer(SupportAskAnswer answer) =>
        _workbench.UsageData?.SupportAskAnswered(Support.AnswerCode(answer));

    private async void OnLicenseAskSignIn(object sender, RoutedEventArgs e)
    {
        LicenseAskTip.IsOpen = false;
        NoteAskAnswer(SupportAskAnswer.SignIn);
        await PerformLicenseActionAsync(LicenseAction.SignIn, SupportReferrer.Ask);
    }

    private async void OnSupportTablePro(object sender, RoutedEventArgs e) =>
        await ShowSupportAsync(SupportReferrer.Support);

    private void OnAccountChanged(object? sender, EventArgs e) => ShowTitleBarEnd();

    // Sidebar is the core's code for the workspace's standing link, named before the link left the object tree.
    private async void OnSupportButton(object sender, RoutedEventArgs e) =>
        await ShowSupportAsync(SupportReferrer.Sidebar);

    // The macOS Support window's words; someone who has paid is thanked.
    public async Task ShowSupportAsync(SupportReferrer referrer)
    {
        ArgumentNullException.ThrowIfNull(referrer);
        // Only the primary knows every window, one of which may show the ask.
        _primary.CloseLicenseAsk();
        var paid = _workbench.HasPaid is true;
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = paid ? Strings.Get("SupportPaidThanks") : Strings.Get("SupportBusinessModel"),
            TextWrapping = TextWrapping.Wrap,
        });
        content.Children.Add(new TextBlock
        {
            Text = paid ? Strings.Get("SupportPaidSponsor") : Strings.Get("SupportRequest"),
            TextWrapping = TextWrapping.Wrap,
        });
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = Strings.Get("SupportTitle"),
            Content = content,
            PrimaryButtonText = paid ? string.Empty : Strings.Get("LicenseBuy"),
            SecondaryButtonText = Strings.Get("SupportSponsor"),
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = paid ? ContentDialogButton.None : ContentDialogButton.Primary,
        };
        AutomationProperties.SetAutomationId(dialog, "SupportDialog");
        switch (await WindowDialogs.ShowAsync(dialog, Root))
        {
            case ContentDialogResult.Primary:
                await _workbench.OpenPurchaseAsync(referrer);
                break;
            case ContentDialogResult.Secondary:
                await Launcher.LaunchUriAsync(Support.Page(SupportPage.Sponsors, referrer));
                break;
        }
    }

    // The gate a paid command asks before it runs: false once it showed what the feature needs, as the macOS app's
    // license alert does. A pane shows Workbench.Gate's notice in place instead.
    internal async Task<bool> RequirePlanAsync(string feature)
    {
        if (_workbench.Gate(feature) is not { } notice)
        {
            return true;
        }

        _workbench.NoteGateShown(feature);
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = LicenseText.Title(notice, feature),
            Content = new TextBlock { Text = LicenseText.Message(notice, feature), TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = LicenseText.Action(notice, notice.Action),
            SecondaryButtonText = notice.Alternative is { } alternative ? LicenseText.Action(notice, alternative) : string.Empty,
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        AutomationProperties.SetAutomationId(dialog, "LicenseGateDialog");
        LicenseAction? chosen = await WindowDialogs.ShowAsync(dialog, Root) switch
        {
            ContentDialogResult.Primary => notice.Action,
            ContentDialogResult.Secondary => notice.Alternative,
            _ => null,
        };
        if (chosen is { } action)
        {
            await PerformLicenseActionAsync(action, SupportReferrer.Gate(feature));
        }

        return false;
    }

    Task<bool> Views.IShell.RequirePlanAsync(string feature) => RequirePlanAsync(feature);

    // As the macOS app's notice actions: the account's own steps run in Settings, where their outcome shows.
    private async Task PerformLicenseActionAsync(LicenseAction action, SupportReferrer referrer)
    {
        if (action is LicenseAction.Purchase)
        {
            await _workbench.OpenPurchaseAsync(referrer);
            return;
        }

        ShowSettings();
        var settings = _primary.Settings();
        switch (action)
        {
            case LicenseAction.SignIn:
                await settings.SignInAsync();
                break;
            case LicenseAction.TryAgain:
                await settings.RefreshAccountAsync();
                break;
            default:
                settings.ShowAccountSection();
                break;
        }
    }
}
