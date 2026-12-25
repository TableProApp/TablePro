using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using TablePro.App.Model;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Services;

// Usage data (docs/decisions/0062-usage-data.md): null in a build without a project key, which sends nothing.
internal sealed partial class Workbench
{
    // The build property the release workflow sets (TablePro.App.csproj).
    private const string KeyMetadata = "PostHogProjectKey";

    public UsageData? UsageData { get; private set; }

    // After the policy is read and before the account opens, so neither an event nor an identity gets ahead of them.
    public void StartUsageData()
    {
        UsageData = UsageData.Create(new UsageDataSetup(
            typeof(Workbench).Assembly
                .GetCustomAttributes<AssemblyMetadataAttribute>()
                .FirstOrDefault(attribute => attribute.Key == KeyMetadata)?.Value,
            Path.Combine(Folder, "telemetry.json"),
            new UsagePerson(
                AppStorage.Version,
                "Windows " + Environment.OSVersion.Version.ToString(3),
                RuntimeInformation.ProcessArchitecture == Architecture.Arm64 ? "arm64" : "x86_64",
                CultureInfo.CurrentUICulture.Name)));
        ShareUsageData();
        SettingsChanged += (_, _) => ShareUsageData();
        PolicyChanged += (_, _) => ShareUsageData();
    }

    // Counted as a click on Upgrade, wherever it was.
    public async Task OpenPurchaseAsync(SupportReferrer referrer)
    {
        UsageData?.UpgradeClicked(referrer.Code);
        await Launcher.LaunchUriAsync(Purchase(referrer).Url);
    }

    // The core's answer for a gate that shows; nothing while the account is not open.
    public void NoteGateShown(string feature)
    {
        if (_readAccount?.Access(feature) is { } access)
        {
            UsageData?.FeatureGateShown(feature, access);
        }
    }

    // Before the windows close, so what was just captured has the time they take.
    public Task CloseUsageDataAsync() => UsageData?.DisposeAsync().AsTask() ?? Task.CompletedTask;

    private void ShareUsageData() => UsageData?.SetSharing(Settings.ShareUsageData && Policy.AllowsUsageData);

    // Until the account has restored, its status is only the core's first SignedOut.
    private void FollowAccountInUsageData(AccountStatus status)
    {
        if (_readAccount is { } account)
        {
            UsageData?.FollowAccount(status, account.Server.IsProduction);
        }
    }
}
