using FlaUI.Core.AutomationElements;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // Two steps, since a plan is read line by line and the raw box gives its lines back with other breaks.
    private const string PlanStatement =
        "SELECT Track.Name, Album.Title FROM Track JOIN Album ON Album.AlbumId = Track.AlbumId WHERE Track.Composer = 'AC/DC';";

    [Theory]
    [MemberData(nameof(Themes))]
    public void APlanIsComparedWithTheOneBeforeIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", PlanStatement);

        Explain(app);
        app.Click(app.Find("PlanCompareMode"), () => app.TryFind("PlanCompareNotice") is not null);
        Assert.Equal("No earlier plans", app.Find("PlanCompareNotice").Name);

        // Compare stays chosen, so the next plan shows against the one before it.
        Explain(app);
        const string same = "No measurable change";
        Assert.Equal(same, AppSession.WaitForText(app.Find("PlanCompareVerdict"), text => text == same));
        app.FindByNamePrefix("Node count: baseline ", app.Find("PlanCompareView"));
        app.Screenshot("449-plan-compare");

        app.Click(
            app.Find("PlanComparePin"),
            () => app.Find("PlanCompareBaseline").AsComboBox().SelectedItem?.Name.StartsWith("Pinned: ", StringComparison.Ordinal) == true);
    }

    private static void Explain(AppSession app)
    {
        app.Click(app.Find("QueryMenu"), () => app.TryFindMenuItem("Explain plan") is { IsEnabled: true });
        app.FindMenuItem("Explain plan").Patterns.Invoke.Pattern.Invoke();
        app.Find("PlanModes");
    }
}
