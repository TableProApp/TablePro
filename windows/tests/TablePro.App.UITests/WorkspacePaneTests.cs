using System.Drawing;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

// The object pane and the pane beside the tabs at each window width.
public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void InANarrowWindowTheObjectPaneOpensOverTheTabsAndClosesOnAPick(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Album", app.Find("ObjectTree"));

        Resize(app.Window, NarrowWidth, 760);
        AssertPaneShows(app, false);

        TogglePane(app);
        AssertPaneShows(app, true);
        Assert.True(app.TryFind("ObjectsSplitter") is null or { IsOffscreen: true });
        app.Screenshot("430-object-pane-over");

        app.Click(app.FindByName("Album", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        AssertPaneShows(app, false);
        app.Screenshot("431-object-pane-closed");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheObjectPaneComesBackInAWideWindowUnlessItWasHidden(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Album", app.Find("ObjectTree"));

        Resize(app.Window, NarrowWidth, 760);
        AssertPaneShows(app, false);
        Resize(app.Window, 1100, 760);
        AssertPaneShows(app, true);

        TogglePane(app);
        AssertPaneShows(app, false);
        Resize(app.Window, 800, 760);
        Resize(app.Window, 1100, 760);
        AssertPaneShows(app, false);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AMediumWindowDoesNotChangeTheWidthGivenToTheObjectPane(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.FindByName("Album", tree);
        Resize(app.Window, 1200, 760);
        var splitter = app.Find("ObjectsSplitter").BoundingRectangle;
        var start = new Point(splitter.Left + (splitter.Width / 2), splitter.Top + (splitter.Height / 2));
        var before = tree.BoundingRectangle.Width;
        app.Front();
        AppSession.Drag(start, new Point(start.X + 160, start.Y));
        Assert.True(Retry.WhileFalse(
            () => tree.BoundingRectangle.Width > before + 100, AppSession.Wait, throwOnTimeout: false).Success);
        var widened = tree.BoundingRectangle.Width;

        Resize(app.Window, 800, 760);
        Assert.True(Retry.WhileFalse(
            () => tree.BoundingRectangle.Width < widened, AppSession.Wait, throwOnTimeout: false).Success);
        Resize(app.Window, 1200, 760);

        Assert.InRange(AppSession.WaitForWidth(() => app.Find("ObjectTree"), widened), widened - 4, widened + 4);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheHistoryOpensOverTheTabsInANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Album", app.Find("ObjectTree"));
        Resize(app.Window, NarrowWidth, 760);

        app.Click(app.Find("ViewMenu"), () => app.TryFindMenuItem("Query history") is not null);
        app.Click(app.FindMenuItem("Query history"), () => app.TryFind("HistorySearch") is { IsOffscreen: false });

        app.Screenshot("432-history-over");
        AssertInside(app.Window, app.Find("HistorySearch"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheObjectTreeAndItsPathFollowTheTabInFront(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        // Query 1 is the first tab.
        app.Click(app.FindByName("Album", tree), () => IsSelected(app, "Album"));
        app.Click(app.FindByName("Artist", tree), () => IsSelected(app, "Artist"));
        app.Screenshot("433-tree-follows-tab");

        app.Chord(() => IsSelected(app, "Album"), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_2);

        app.FindByName("Album", app.Find("ObjectBreadcrumb"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void F6MovesBetweenThePanesAndShiftF6GoesBack(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Album", app.Find("ObjectTree"));
        var editor = app.FindEditor("Query 1");
        app.Click(editor, () => editor.Properties.HasKeyboardFocus.ValueOrDefault);

        app.Chord(() => HoldsKeyboard(app, "ObjectTree"), VirtualKeyShort.SHIFT, VirtualKeyShort.F6);
        app.Screenshot("434-f6-object-pane");
        app.Chord(() => editor.Properties.HasKeyboardFocus.ValueOrDefault, VirtualKeyShort.F6);
    }

    // The pane would take it along.
    [Theory]
    [MemberData(nameof(Themes))]
    public void HidingTheObjectPaneFromTheMenuLeavesTheKeyboardOutOfIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Album", app.Find("ObjectTree"));
        app.Click(app.Find("ObjectFilter"), () => HoldsKeyboard(app, "ObjectFilter"));

        app.Chord(() => app.TryFindMenuItem("Objects") is { IsEnabled: true }, VirtualKeyShort.ALT, VirtualKeyShort.KEY_V);
        app.Chord(() => app.TryFindMenuItem("Objects") is null, VirtualKeyShort.KEY_O);

        AssertPaneShows(app, false);
        Assert.True(Retry.WhileFalse(
            () => AppSession.Holds(() => app.Find("ViewMenu").Properties.HasKeyboardFocus.ValueOrDefault),
            AppSession.Wait).Success);
    }

    // By letter and by mouse: the menu may close before or after its command runs.
    [Theory]
    [MemberData(nameof(Themes))]
    public void HidingTheFilterBarFromTheMenuGivesTheKeyboardToTheRows(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        bool IsOpen() => app.TryFindMenuItem("Filter rows") is { IsEnabled: true };
        bool IsHidden() => app.TryFindMenuItem("Filter rows") is null
            && app.TryFind("FilterValue0") is null or { IsOffscreen: true };
        void ShowTheBar()
        {
            app.Find("FilterButton").Patterns.Toggle.Pattern.Toggle();
            app.Click(
                app.Find("FilterValue0"),
                () => AppSession.Holds(() => app.Find("FilterValue0").Properties.HasKeyboardFocus.ValueOrDefault));
        }

        void AssertTheRowsHaveIt() => Assert.True(Retry.WhileFalse(
            () => AppSession.Holds(() => app.Find("ResultsGrid").Properties.HasKeyboardFocus.ValueOrDefault),
            AppSession.Wait).Success);

        ShowTheBar();
        app.Chord(IsOpen, VirtualKeyShort.ALT, VirtualKeyShort.KEY_Q);
        app.Chord(IsHidden, VirtualKeyShort.KEY_F);
        AssertTheRowsHaveIt();

        ShowTheBar();
        app.Click(app.Find("QueryMenu"), IsOpen);
        app.Click(app.FindMenuItem("Filter rows"), IsHidden);
        AssertTheRowsHaveIt();
    }

    // Settings hides the tab strip, and what sits in it still looks able to take the keyboard.
    [Theory]
    [MemberData(nameof(Themes))]
    public void ACommandThatHidesTheTabStripLeavesTheKeyboardSomewhere(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Album", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var tab = app.Window.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("Album")));
        Assert.NotNull(tab);
        tab.Focus();
        Assert.True(Retry.WhileFalse(() => tab.Properties.HasKeyboardFocus.ValueOrDefault, AppSession.Wait).Success);

        app.Chord(
            () => app.TryFindMenuItem("Settings") is { IsEnabled: true }, VirtualKeyShort.ALT, VirtualKeyShort.KEY_F);
        app.Chord(
            () => app.TryFindMenuItem("Settings") is null && app.TryFind("SettingsPage") is not null,
            VirtualKeyShort.KEY_S);

        Assert.True(Retry.WhileFalse(
            () => AppSession.Holds(() => app.Find("FileMenu").Properties.HasKeyboardFocus.ValueOrDefault)
                || HoldsKeyboard(app, "SettingsPage"),
            AppSession.Wait).Success);
    }

    private static bool HoldsKeyboard(AppSession app, string automationId) =>
        AppSession.Holds(() => app.Find(automationId).FindAllDescendants()
            .Any(element => element.Properties.HasKeyboardFocus.ValueOrDefault));

    private static bool IsSelected(AppSession app, string table) =>
        AppSession.Holds(() => app.FindByName(table, app.Find("ObjectTree"))
            .Patterns.SelectionItem.Pattern.IsSelected.Value);

    private static void TogglePane(AppSession app) =>
        app.Find("SidebarToggleButton").Patterns.Toggle.Pattern.Toggle();

    // A closing pane is on screen for a moment more, and the button follows the layout, so both have to agree before
    // the test goes on.
    private static void AssertPaneShows(AppSession app, bool shows)
    {
        bool? pane = null;
        bool? button = null;
        Retry.WhileFalse(
            () => AppSession.Holds(() =>
            {
                pane = app.TryFind("ObjectFilter") is { IsOffscreen: false };
                button = app.Find("SidebarToggleButton").Patterns.Toggle.Pattern.ToggleState.Value == ToggleState.On;
                return pane == shows && button == shows;
            }),
            AppSession.Wait,
            throwOnTimeout: false);
        Assert.True(
            pane == shows,
            $"The object pane {(shows ? "does not show" : "still shows")}; its button is on: {button}.");
        Assert.True(button == shows, $"The object pane's button is {(shows ? "off" : "on")}.");
    }
}
