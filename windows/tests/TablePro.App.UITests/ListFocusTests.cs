using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // A change of the library and a sync pass put their rows in the tree the same way; a test has no server to pull from.
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheKeyboardStaysInTheConnectionsWhileTheirRowsChange(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");
        app.FindByName("Recent", tree);

        // The row under Recent, the first of the two the sample has.
        app.Click(app.FindByNamePrefix("Chinook (Sample),", tree), () => OnSample());
        FromMenu("Add to Favorites");
        app.FindByName("Favorites", tree);
        Assert.True(Holds(OnSample), Focused());
        app.Screenshot("29-home-focus-kept");
        app.Chord(() => Focused() == "All connections", VirtualKeyShort.DOWN);

        // With its last row the section goes, and the next section takes the focus.
        app.Click(app.FindByNamePrefix("Chinook (Sample),", tree), () => OnSample());
        FromMenu("Remove from Favorites");
        Assert.True(Retry.WhileFalse(
            () => tree.FindFirstDescendant(condition => condition.ByName("Favorites")) is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
        Assert.True(Holds(() => Focused() == "Recent"), Focused());

        void FromMenu(string item)
        {
            app.RightClick(
                app.FindByNamePrefix("Chinook (Sample),", tree), () => app.TryFindMenuItem(item) is not null);
            app.FindMenuItem(item).Patterns.Invoke.Pattern.Invoke();
        }

        bool OnSample() => Focused().StartsWith("Chinook (Sample),", StringComparison.Ordinal);

        string Focused()
        {
            var name = string.Empty;
            AppSession.Holds(() =>
                (name = app.Window.Automation.FocusedElement()?.Properties.Name.ValueOrDefault ?? string.Empty).Length > 0);
            return name;
        }

        static bool Holds(Func<bool> check) =>
            Retry.WhileFalse(check, AppSession.Wait, throwOnTimeout: false).Success;
    }
}
