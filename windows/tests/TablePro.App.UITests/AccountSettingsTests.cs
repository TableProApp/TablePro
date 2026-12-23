using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

// No test signs in: each launch starts signed out, as a new machine does, and nothing reaches tablepro.app.
public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void SettingsShowTheAccountSignedOutWithSignIn(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Account");
        var button = app.Find("AccountButton");

        Assert.Equal("Sign in...", button.Name);
        Assert.True(app.TryFind("DevicesExpander") is null or { IsOffscreen: true });
        app.Screenshot("60-settings-account");
    }

    // Continue runs the core's check and discovery; a server that does not answer keeps the dialog open with why, and
    // nothing is signed in to or kept.
    [Theory]
    [MemberData(nameof(Themes))]
    public void SettingsOfferACompanyServerWhoseAddressContinueChecks(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Account");
        var use = app.Find("UseCompanyServerButton");
        Assert.Equal("Use a company server...", use.Name);
        use.AsButton().Invoke();
        var address = app.Find("CompanyServerAddress").AsTextBox();
        address.Text = "tablepro example.com";
        Assert.True(Retry.WhileTrue(() => app.Find("PrimaryButton").IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
        address.Text = "http://127.0.0.1:1";
        Assert.True(Retry.WhileFalse(() => app.Find("PrimaryButton").IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
        app.Screenshot("64-settings-company-server");

        app.PressDialogButton("Continue");
        app.Find("CompanyServerNotice");
        app.Screenshot("65-settings-company-server-refused");
        app.CloseDialog();

        Assert.True(Retry.WhileFalse(() => app.TryFind("CompanyServerDialog") is null, AppSession.Wait, throwOnTimeout: false).Success);
        Assert.Equal("Sign in...", app.Find("AccountButton").Name);
        Assert.Equal("Use a company server...", app.Find("UseCompanyServerButton").Name);
        Assert.False(File.Exists(Path.Combine(app.DataFolder, "account-server.json")));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void SettingsListThePlansFeaturesThisAppHasWithTheLicensingLinks(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Account");

        // Open from the start, as the plan's features are a section of their own on macOS.
        app.FindByName("Pro options for shared links", app.Find("PlanFeaturesExpander"));
        app.FindByName("Not included", app.Find("PlanFeature_service_sync"));
        app.FindByName("Not included", app.Find("PlanFeature_team_library"));
        app.FindByName("Not included", app.Find("PlanFeature_shared_links"));
        var buy = app.Find("BuyLicenseLink");
        Assert.Equal("Buy a license", buy.Name);
        // Signed out, the link opens the pricing page, and its help text says so.
        Assert.Equal("Opens the pricing page in your browser.", buy.Properties.HelpText.ValueOrDefault);
        Assert.Equal("Learn more about licensing", app.Find("LicensingGuideLink").Name);
        app.Screenshot("61-settings-account-features");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void SettingsShowSyncOffAndTableProSyncAsksForAPlanWhileSignedOut(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Sync");
        var provider = app.Find("SyncProviderBox").AsComboBox();
        Assert.Equal("Off", provider.SelectedItem?.Text);
        Assert.True(app.TryFind("SyncCategoriesExpander") is null or { IsOffscreen: true });
        Assert.True(app.TryFind("SyncStatusCard") is null or { IsOffscreen: true });
        provider.Focus();
        app.Screenshot("250-settings-sync");

        provider.Select("TablePro Sync");
        app.FindByName("TablePro Sync needs a paid plan");
        app.Screenshot("251-settings-sync-plan");
        app.CloseDialog();

        var back = Retry.WhileFalse(
            () => app.Find("SyncProviderBox").AsComboBox().SelectedItem?.Text == "Off",
            AppSession.Wait,
            throwOnTimeout: false).Success;
        Assert.True(back);
        Assert.DoesNotContain(
            "\"provider\": \"TableProSync\"",
            File.ReadAllText(Path.Combine(app.DataFolder, "settings.json")),
            StringComparison.Ordinal);
    }
}
