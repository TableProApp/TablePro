using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // Each page with a control only it has.
    private static IReadOnlyDictionary<string, string> SettingsPageControls { get; } = new Dictionary<string, string>
    {
        ["General"] = "ReopenSwitch",
        ["Appearance"] = "ThemeBox",
        ["Notifications"] = "NotifySwitch",
        ["Editor"] = "FontSizeBox",
        ["Data"] = "RowLimitBox",
        ["Assistant"] = "AiProviderBox",
        ["Mcp"] = "McpServerSwitch",
        ["Sync"] = "SyncProviderBox",
        ["Account"] = "AccountButton",
        ["Updates"] = "UpdateCard",
    };

    [Theory]
    [MemberData(nameof(Themes))]
    public void EverySettingsPageOpensFromTheListAlone(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        app.Find("SettingsPage");
        app.Find("ReopenSwitch");

        foreach (var (page, control) in SettingsPageControls)
        {
            app.ShowSettingsPage(page);
            app.Find(control);
            Assert.Equal(
                AppSession.TextOf(app.Find("SettingsPage_" + page)), AppSession.TextOf(app.Find("SettingsPageTitle")));
            Assert.All(
                SettingsPageControls.Where(other => other.Key != page),
                other => Assert.True(app.TryFind(other.Value) is null or { IsOffscreen: true }, other.Value));
            app.Screenshot("440-settings-" + page);
        }
    }

    // Only a release build has the PostHog key (docs/decisions/0062-usage-data.md); this one sends nothing to turn off.
    [Theory]
    [MemberData(nameof(Themes))]
    public void ABuildWithoutAKeySaysNothingOfUsageData(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        app.Find("ReopenSwitch");

        Assert.Null(app.TryFind("UsageDataBar"));
        Assert.Null(app.TryFind("ShareUsageDataSwitch"));
        Assert.False(File.Exists(Path.Combine(app.DataFolder, "telemetry.json")));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASettingsLinkOpensThePageItNames(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.HandOver("tablepro://settings/mcp");
        app.Find("McpServerSwitch");

        app.HandOver("tablepro://settings/sync");
        app.Find("SyncProviderBox");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void F6MovesBetweenTheSettingsListAndItsPage(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Data");
        var item = app.Find("SettingsPage_Data");
        item.Focus();

        app.Chord(() => HoldsKeyboard(app, "SettingsPage"), VirtualKeyShort.F6);
        app.Chord(() => item.Properties.HasKeyboardFocus.ValueOrDefault, VirtualKeyShort.SHIFT, VirtualKeyShort.F6);
    }
}
