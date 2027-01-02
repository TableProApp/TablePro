namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // Nobody is signed in on the runner, so the command says what it needs and opens nothing.
    [Theory]
    [MemberData(nameof(Themes))]
    public void ComparingSchemasNeedsAPlan(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));

        app.Click(app.Find("DatabaseMenu"), () => app.TryFindMenuItem("Compare schemas...") is { IsEnabled: true });
        app.FindMenuItem("Compare schemas...").Patterns.Invoke.Pattern.Invoke();

        app.Find("LicenseGateDialog");
        Assert.Null(app.TryFind("CompareRun"));
        app.Screenshot("450-compare-needs-a-plan");
    }
}
