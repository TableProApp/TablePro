using FlaUI.Core.AutomationElements;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheHomePagePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("NewConnectionCard");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheSettingsPagePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        app.Find("SettingsPage");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheSetupGuidePassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme, setupGuideSeen: false);
        app.Find("SetupTitle");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheConnectionFormPassesAnAxeScan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("NewConnectionCard").AsButton().Invoke();
        app.Find("ConnectionForm");
        var errors = app.ScanAccessibility();
        Assert.Empty(errors);
    }
}
