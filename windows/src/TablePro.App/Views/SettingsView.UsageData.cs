using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;

namespace TablePro.App.Views;

// General's Privacy section (docs/decisions/0062-usage-data.md).
public sealed partial class SettingsView
{
    // Where the organization turned usage data off, the switch is off and locked, and the person's own choice stays.
    private void ShowUsageData()
    {
        if (_workbench.UsageData is not { } usage)
        {
            return;
        }

        var allowed = _workbench.Policy.AllowsUsageData;
        var loading = _loading;
        _loading = true;
        ShareUsageDataSwitch.IsOn = usage.IsSharing;
        _loading = loading;
        ShareUsageDataCard.IsEnabled = allowed;
        ShareUsageDataCard.Description =
            Strings.Get(allowed ? "ShareUsageDataCard/Description" : "ShareUsageDataManaged");
        UsageDataLink.NavigateUri = UsageDataUri;
        PrivacyHeader.Visibility = Visibility.Visible;
        ShareUsageDataCard.Visibility = Visibility.Visible;
        UsageDataLink.Visibility = Visibility.Visible;
    }

    // The bar's button goes with the bar, which would leave the keyboard on the File menu.
    internal void GoToUsageData()
    {
        ShowCard(SettingsPage.General, nameof(ShareUsageDataCard));
        if (ShareUsageDataSwitch.IsLoaded)
        {
            ShareUsageDataSwitch.Focus(FocusState.Programmatic);
            return;
        }

        ShareUsageDataSwitch.Loaded += OnLoaded;

        void OnLoaded(object sender, RoutedEventArgs args)
        {
            ShareUsageDataSwitch.Loaded -= OnLoaded;
            DispatcherQueue.TryEnqueueUi(() => ShareUsageDataSwitch.Focus(FocusState.Programmatic));
        }
    }

    private void OnUsageDataPolicyChanged(object? sender, EventArgs e) => ShowUsageData();

    private void OnShareUsageDataToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var share = ShareUsageDataSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { ShareUsageData = share, UsageDataNoticeSeen = true });
        }
    }
}
