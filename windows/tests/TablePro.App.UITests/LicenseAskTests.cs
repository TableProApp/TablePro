using System.Text.Json;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // The seeded 6 days and 9 queries become the 7th day at launch and the 10th query here; no wait after launch.
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheLicenseAskComesAfterAQueryOnTheSeventhDayAndNotNowKeepsItAway(string theme)
    {
        var folder = AppSession.NewDataFolder(theme);
        var settings = Path.Combine(folder, "settings.json");
        File.WriteAllText(
            settings,
            JsonSerializer.Serialize(new Dictionary<string, object>
            {
                ["theme"] = theme,
                ["setupGuideSeen"] = true,
                ["usageDays"] = 6,
                ["lastUsageDay"] = "2000-01-01",
                ["completedQueries"] = 9,
            }));
        var environment = new Dictionary<string, string> { ["TABLEPRO_LICENSE_ASK_QUIET_SECONDS"] = "0" };

        using var app = AppSession.LaunchWithEnvironment(folder, theme, environment);
        app.Front();
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        // Nothing asks before a query has finished, however long the app has been open.
        Assert.Null(OpenLicenseAsk(app));

        RunQuery(app);
        // The ask waits for two seconds without input after the run, which the test then keeps.
        var tip = Retry.WhileNull(() => OpenLicenseAsk(app), AppSession.Wait, throwOnTimeout: false).Result;
        Assert.NotNull(tip);
        app.FindByName("If TablePro saves you time, please buy a license. Licenses pay for every new release.", tip);
        Assert.Equal("Buy a license", Part(tip, "ActionButton").Name);
        Assert.Equal("Already bought one? Sign in", Part(tip, "LicenseAskSignIn").Name);
        Assert.Null(app.TryFind("LicenseAskPersonal"));
        app.Screenshot("62-license-ask");

        var close = Part(tip, "CloseButton");
        Assert.Equal("Not now", close.Name);
        close.AsButton().Invoke();
        Assert.True(
            Retry.WhileFalse(() => OpenLicenseAsk(app) is null, AppSession.Wait, throwOnTimeout: false).Success);
        // Asked as it showed, so quitting with it open counts too; the previous release reads licenseAskDay.
        var written = File.ReadAllText(settings);
        Assert.Contains("\"licenseAskDay\": ", written, StringComparison.Ordinal);
        Assert.Contains("\"licenseAskDays\": [", written, StringComparison.Ordinal);

        // Asked today, so the next ask is two weeks away whatever runs meanwhile.
        RunQuery(app);
        Assert.False(Retry.WhileFalse(
            () => OpenLicenseAsk(app) is not null,
            TimeSpan.FromSeconds(8),
            throwOnTimeout: false).Success);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void SupportTableProAsksSomeoneWhoHasNotPaidToBuyOrSponsor(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Click(app.Find("HelpMenu"), () => app.TryFind("MenuSupportTablePro") is { IsEnabled: true });
        app.Click(app.Find("MenuSupportTablePro"), () => app.TryFind("SecondaryButton") is not null);

        // Signed out, as every UI test is: nobody here has paid.
        app.FindByNamePrefix("The app stays free, all of it, at work too.", app.Window);
        app.FindByNamePrefix("TablePro takes no funding, sells no data", app.Window);
        Assert.Equal("Buy a license", app.Find("PrimaryButton").Name);
        Assert.Equal("Sponsor on GitHub", app.Find("SecondaryButton").Name);
        app.Screenshot("64-support-tablepro");

        app.CloseDialog();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("SecondaryButton") is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    // Signed out, the restored account has not paid, so the Connections page and the workspace's toolbar each show it.
    [Theory]
    [MemberData(nameof(Themes))]
    public void SomeoneWhoHasNotPaidSeesSupportTableProOnTheConnectionsPageAndInTheToolbar(string theme)
    {
        using var app = AppSession.Launch(theme);

        var home = app.Find("HomeSupportLink");
        Assert.Equal("Support TablePro", home.Name);
        Assert.Null(app.TryFind("WorkspaceSupportButton"));
        app.Screenshot("66-support-link-home");
        OpenAndCloseSupport(app, home);

        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        var toolbar = app.Find("WorkspaceSupportButton");
        Assert.Equal("Support TablePro", toolbar.Name);
        app.Screenshot("67-support-button-toolbar");
        // A real click, since the title bar keeps a click for itself outside the areas it lets through.
        OpenAndCloseSupport(app, toolbar);
    }

    private static void OpenAndCloseSupport(AppSession app, AutomationElement opener)
    {
        app.Click(opener, () => app.TryFind("SecondaryButton") is not null);
        Assert.Equal("Buy a license", app.Find("PrimaryButton").Name);
        Assert.Equal("Sponsor on GitHub", app.Find("SecondaryButton").Name);
        app.CloseDialog();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("SecondaryButton") is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    private static void RunQuery(AppSession app)
    {
        app.TypeInto("Query 1", "SELECT GenreId, Name FROM Genre");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
    }

    // The tip's own element stays in the tree; its popup, which carries the same id, holds the title only while open.
    private static AutomationElement? OpenLicenseAsk(AppSession app) =>
        app.Window.FindAllDescendants(condition => condition.ByAutomationId("LicenseAskTip"))
            .FirstOrDefault(tip => AppSession.Holds(() => tip.FindFirstDescendant(condition =>
                condition.ByName("You've used TablePro on 7 different days")) is not null));

    // The tip's buttons are its template's parts, which UI Automation names by their x:Name.
    private static AutomationElement Part(AutomationElement tip, string name) =>
        tip.FindFirstDescendant(condition => condition.ByAutomationId(name))
            ?? throw new InvalidOperationException($"The license ask has no {name}.");
}
