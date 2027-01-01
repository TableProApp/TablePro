using System.Text.Json.Nodes;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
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
        // A section shows before its rows: one is under Recent, one under All connections.
        Assert.True(Settles(() => Samples().Length == 2));

        // Under All connections, below both changes: Favorites comes, and Recent goes, since it leaves favorites out.
        app.Click(Samples()[^1], OnSample);
        FromMenu(() => Samples()[^1], "Add to Favorites");
        app.FindByName("Favorites", tree);
        Assert.True(Settles(() => IsGone(tree, "Recent")));
        Assert.True(Settles(OnSample), FocusedName(app));
        app.Screenshot("29-home-focus-kept");
        app.Chord(() => FocusedName(app) == "All connections", VirtualKeyShort.UP);

        // With its last row the section goes, and the next one that stays takes the focus.
        app.Click(Samples()[0], OnSample);
        FromMenu(() => Samples()[0], "Remove from Favorites");
        Assert.True(Settles(() => IsGone(tree, "Favorites")));
        Assert.True(Settles(() => FocusedName(app) == "All connections"), FocusedName(app));

        void FromMenu(Func<AutomationElement> row, string item)
        {
            app.RightClick(row, () => app.TryFindMenuItem(item) is not null);
            app.FindMenuItem(item).Patterns.Invoke.Pattern.Invoke();
        }

        AutomationElement[] Samples() =>
            [.. tree.FindAllDescendants(condition => condition.ByControlType(ControlType.TreeItem))
                .Where(row => row.Name.StartsWith("Chinook (Sample),", StringComparison.Ordinal))];

        bool OnSample() => FocusedName(app).StartsWith("Chinook (Sample),", StringComparison.Ordinal);
    }

    // Another computer's change comes through the library file, which the form's save reads again.
    [Theory]
    [InlineData("Alpha", true)]
    [InlineData("Golf", false)]
    public void AConnectionChangeMovesNeitherTheFocusNorTheSelection(string selected, bool open)
    {
        // Echo holds the sample.
        using var app = AppSession.Launch("Light");
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");
        var file = AppSession.LibraryFile(app.DataFolder);
        WhileEditing(() => ChangeGroups("Alpha", "Bravo", "Charlie", "Delta", "Echo", "Golf"));
        if (!open)
        {
            app.FindByName("Echo", tree).Patterns.ExpandCollapse.Pattern.Collapse();
        }

        // The focused group goes, then rows come above it, then one that is neither focused nor selected goes.
        AfterChange("Delta", "Echo", "Alpha", "Bravo", "Charlie", "Echo", "Golf");
        AfterChange("Echo", "Echo", "Above", "Alpha", "Bravo", "Charlie", "Echo", "Golf");
        AfterChange("Echo", "Echo", "Above", "Alpha", "Charlie", "Echo", "Golf");
        AfterChange("Charlie", "Echo", "Above", "Alpha", "Echo", "Golf");

        void AfterChange(string focused, string expected, params string[] groups)
        {
            WhileEditing(() =>
            {
                app.FindByName(selected, tree).Patterns.SelectionItem.Pattern.Select();
                app.FindByName(focused, tree).Focus();
                Assert.True(Settles(() => FocusedName(app) == focused), FocusedName(app));
                ChangeGroups(groups);
            });
            AssertPlace(app, tree, expected, selected);
        }

        void ChangeGroups(params string[] names)
        {
            var library = JsonNode.Parse(File.ReadAllText(file))!;
            var known = library["groups"]?.AsArray().ToDictionary(group => (string)group!["name"]!, group => (string)group!["id"]!) ?? [];
            var groups = new JsonArray();
            foreach (var name in names)
            {
                var id = known.TryGetValue(name, out var kept) ? kept : Guid.NewGuid().ToString();
                groups.Add(new JsonObject { ["id"] = id, ["name"] = name, ["order"] = groups.Count });
                if (name == "Echo")
                {
                    library["connections"]![0]!["group_id"] = id;
                }
            }

            library["groups"] = groups;
            File.WriteAllText(file, library.ToJsonString());
        }

        void WhileEditing(Action change)
        {
            app.RightClick(
                () => app.FindByNamePrefix("Chinook (Sample),", tree), () => app.TryFindMenuItem("Edit...") is not null);
            app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
            var save = app.Find("SaveButton", app.WaitForWindow("Edit connection")).AsButton();
            change();
            save.Invoke();
            app.WaitForClose("Edit connection");
            app.Front();
        }
    }

    [Theory]
    [InlineData("Alpha")]
    [InlineData("Echo")]
    public void ASavedQueryChangeMovesNeitherTheFocusNorTheSelection(string selected)
    {
        using var app = AppSession.Launch("Light");
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Saved queries") is not null);
        app.Click(app.FindMenuItem("Saved queries"), () => app.TryFind("SavedQueriesTree") is { IsOffscreen: false });
        var tree = app.Find("SavedQueriesTree");
        foreach (var name in new[] { "Alpha", "Bravo", "Charlie", "Delta", "Echo" })
        {
            AddFolder(name);
        }

        app.Click(app.FindByName(selected, tree), () => FocusedName(app) == selected);
        Menu("Charlie", "Rename...");
        app.Chord(() => app.TryFindMenuItem("Rename...") is null, VirtualKeyShort.ESCAPE);
        AssertPlace(app, tree, "Charlie", selected);

        Menu("Charlie", "New subfolder...");
        app.FindMenuItem("New subfolder...").Patterns.Invoke.Pattern.Invoke();
        NameFolder("Inside");
        AssertPlace(app, tree, "Charlie", selected);

        Menu("Charlie", "Delete folder");
        app.FindMenuItem("Delete folder").Patterns.Invoke.Pattern.Invoke();
        app.PressDialogButton();
        Assert.True(Settles(() => IsGone(tree, "Charlie")));
        AssertPlace(app, tree, "Delta", selected);

        void Menu(string row, string item) =>
            app.RightClick(() => app.FindByName(row, tree), () => app.TryFindMenuItem(item) is not null);

        void AddFolder(string name)
        {
            app.Find("NewSavedFolderButton").AsButton().Invoke();
            NameFolder(name);
        }

        void NameFolder(string name)
        {
            app.Find("NameDialogBox").AsTextBox().Text = name;
            app.PressDialogButton();
            app.FindByName(name, tree);
            Assert.True(Settles(() => app.TryFind("NameDialogBox") is null));
        }
    }

    [Fact]
    public void AHistoryChangeMovesNeitherTheFocusNorTheSelection()
    {
        const string Oldest = "SELECT 1;";
        const string Newer = "SELECT 2;";
        using var app = AppSession.Launch("Light");
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Query history") is not null);
        app.Click(app.FindMenuItem("Query history"), () => app.TryFind("HistoryList") is { IsOffscreen: false });
        var runs = app.Find("HistoryList");
        foreach (var sql in new[] { Oldest, Newer })
        {
            app.TypeInto("Query 1", sql);
            app.Find("RunButton").AsButton().Invoke();
            app.FindByNamePrefix(sql, runs);
        }

        // Its run is listed once it is cancelled, which a shortcut does from any pane.
        app.TypeInto("Query 1", Endless);
        app.Find("RunButton").AsButton().Invoke();
        app.Click(app.FindByNamePrefix(Oldest, runs), () => FocusedName(app).StartsWith(Oldest, StringComparison.Ordinal));
        // Ctrl moves the focus and leaves the selection.
        app.Chord(
            () => FocusedName(app).StartsWith(Newer, StringComparison.Ordinal), VirtualKeyShort.CONTROL, VirtualKeyShort.UP);
        AssertPlace(app, runs, Newer, Oldest);

        app.Chord(
            () => runs.FindAllDescendants(condition => condition.ByControlType(ControlType.ListItem))
                .Any(run => run.Name.StartsWith(Endless, StringComparison.Ordinal)),
            VirtualKeyShort.SHIFT,
            VirtualKeyShort.F5);
        AssertPlace(app, runs, Newer, Oldest);
    }

    // Read twice, since a late pass over the rows can still move either.
    private static void AssertPlace(AppSession app, AutomationElement list, string focused, string selected)
    {
        for (var read = 0; read < 2; read++)
        {
            Assert.True(
                Settles(() => FocusedInFront().StartsWith(focused, StringComparison.Ordinal)
                    && app.FindByNamePrefix(selected, list).Patterns.SelectionItem.Pattern.IsSelected.Value),
                $"{FocusedName(app)} has the focus, not {focused}, or {selected} isn't selected.");
            Thread.Sleep(1_000);
        }

        string FocusedInFront()
        {
            app.Front();
            return FocusedName(app);
        }
    }

    private static bool IsGone(AutomationElement list, string name) =>
        list.FindFirstDescendant(condition => condition.ByName(name)) is null;

    private static string FocusedName(AppSession app)
    {
        var name = string.Empty;
        AppSession.Holds(() =>
            (name = app.Window.Automation.FocusedElement()?.Properties.Name.ValueOrDefault ?? string.Empty).Length > 0);
        return name;
    }

    private static bool Settles(Func<bool> check) =>
        Retry.WhileFalse(() => AppSession.Holds(check), AppSession.Wait, throwOnTimeout: false).Success;
}
