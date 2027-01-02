namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ATableOfTheDiagramOpensOnItsStructure(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));

        app.Click(app.Find("DatabaseMenu"), () => app.TryFindMenuItem("ER diagram") is { IsEnabled: true });
        app.FindMenuItem("ER diagram").Patterns.Invoke.Pattern.Invoke();

        app.RightClick(
            () => app.Find("DiagramTable_Album"),
            () => app.TryFindMenuItem("Show structure") is { IsOffscreen: false });
        app.FindMenuItem("Show structure").Patterns.Invoke.Pattern.Invoke();

        Assert.False(app.Find("StructureSections").IsOffscreen);
        app.Screenshot("451-structure-from-diagram");
    }
}
