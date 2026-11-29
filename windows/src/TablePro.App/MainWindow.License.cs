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
    // The UI tests set it so the ask does not wait out its five minutes.
    private const string AskQuietVariable = "TABLEPRO_LICENSE_ASK_QUIET_SECONDS";

    // A day that turns while a window stays in front still counts, within this.
    private static readonly TimeSpan AskLooksEvery = TimeSpan.FromHours(1);

    private long? _launchedAt;
    private TimeSpan _askQuietPeriod;
    private MainWindow? _windowInUse;

    private static DateOnly Today => DateOnly.FromDateTime(DateTime.Now);

    // The primary's alone, once its window is up.
    internal void StartLicenseAsk()
    {
        _launchedAt = Stopwatch.GetTimestamp();
        _askQuietPeriod = LicenseAsk.QuietPeriod(Environment.GetEnvironmentVariable(AskQuietVariable));
        RecordUse();
        var timer = DispatcherQueue.CreateTimer();
        timer.IsRepeating = false;
        timer.Interval = _askQuietPeriod;
        timer.Tick += OnAskTimer;
        timer.Start();
        _workbench.AccountChanged += OnAccountKnown;
        Closed += (_, _) =>
        {
            timer.Stop();
            _workbench.AccountChanged -= OnAccountKnown;
        };
    }

    private void OnAskTimer(Microsoft.UI.Dispatching.DispatcherQueueTimer timer, object args)
    {
        if (_windowInUse is not null)
        {
            RecordUse();
        }

        AskIfDue();
        timer.Interval = AskLooksEvery;
        timer.Start();
    }

    // Whether this person has paid is known only once the account has read its file; a license found later ends it.
    private void OnAccountKnown(object? sender, EventArgs e)
    {
        if (_workbench.HasPaid is true)
        {
            CloseLicenseAsk();
            return;
        }

        AskIfDue();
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
        if (_windowInUse is null)
        {
            _ = _workbench.Sync.NudgeAsync(Interop.SyncPassReason.Foreground);
        }

        _windowInUse = window;
        if (_launchedAt is not null)
        {
            RecordUse();
            AskIfDue();
        }
    }

    private void RecordUse() => _workbench.UpdateSettings(settings => LicenseAsk.RecordUse(settings, Today));

    private bool IsBusy => _open.Any(open => open.View.IsBusy);

    // Each check is cheap, and the first that fails ends the look.
    private void AskIfDue()
    {
        if (_launchedAt is not { } launched
            || _closing
            || _checkingClose
            || _windowInUse is not { _isSpare: false } window
            || !window.AppWindow.IsVisible
            || _workbench.HasPaid is not false
            || !LicenseAsk.IsDue(_workbench.Settings, hasPaid: false, Today)
            || !LicenseAsk.IsQuietMoment(
                Stopwatch.GetElapsedTime(launched), _askQuietPeriod, AllWindows.Any(each => each.IsBusy))
            || AllWindows.Any(each => WindowDialogs.IsOpen(each.Content.XamlRoot)))
        {
            return;
        }

        _workbench.UpdateSettings(settings => LicenseAsk.Asked(settings, Today));
        window.ShowLicenseAsk(_workbench.Settings.UsageDays);
    }

    // Its close button is Not now, which keeps nothing: the day it showed already holds off the next ask.
    private void ShowLicenseAsk(int days)
    {
        LicenseAskTip.Title = Strings.Plural("LicenseAskTitle", days, days);
        // Someone who bought a license on another computer only has to sign in here.
        LicenseAskSignIn.Visibility =
            _workbench.AccountStatus.State == AccountState.SignedIn ? Visibility.Collapsed : Visibility.Visible;
        LicenseAskTip.IsOpen = true;
    }

    private async void OnLicenseAskBuy(TeachingTip sender, object args)
    {
        sender.IsOpen = false;
        await Launcher.LaunchUriAsync(Support.Page(SupportPage.Pricing, SupportReferrer.Ask));
    }

    private async void OnLicenseAskSignIn(object sender, RoutedEventArgs e)
    {
        LicenseAskTip.IsOpen = false;
        await PerformLicenseActionAsync(LicenseAction.SignIn, SupportReferrer.Ask);
    }

    // Help > Support TablePro answers the click with the macOS Support window's words; someone who has paid is thanked.
    private async void OnSupportTablePro(object sender, RoutedEventArgs e)
    {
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
        SupportPage? page = await WindowDialogs.ShowAsync(dialog, Root) switch
        {
            ContentDialogResult.Primary => SupportPage.Pricing,
            ContentDialogResult.Secondary => SupportPage.Sponsors,
            _ => null,
        };
        if (page is { } chosen)
        {
            await Launcher.LaunchUriAsync(Support.Page(chosen, SupportReferrer.Support));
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

        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
            Title = LicenseText.Title(notice, feature),
            Content = new TextBlock { Text = LicenseText.Message(notice, feature), TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = LicenseText.Action(notice.Action),
            SecondaryButtonText = notice.Alternative is { } alternative ? LicenseText.Action(alternative) : string.Empty,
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
        if (action is LicenseAction.Purchase or LicenseAction.Upgrade)
        {
            await Launcher.LaunchUriAsync(Support.Page(SupportPage.Pricing, referrer));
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
