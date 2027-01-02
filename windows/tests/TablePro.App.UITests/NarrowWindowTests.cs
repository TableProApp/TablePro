using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

// The narrowest window the app allows, where every control still has to be on screen.
public sealed partial class ShellTests
{
    private const int NarrowWidth = 500;

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheRowDetailsMoveBelowTheRowsInANarrowWindowAndKeepTheEdit(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Artist", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 1, value => value == "AC/DC");
        app.Click(CellOf(grid, 0, 1));
        app.Click(app.Find("DetailsButton"), () => app.TryFind("DetailsField_1") is not null);
        var field = app.Find("DetailsField_1");
        Assert.True(field.BoundingRectangle.Left >= grid.BoundingRectangle.Right);
        app.Click(field, () => field.Properties.HasKeyboardFocus.ValueOrDefault);
        Keyboard.Type("Draft ");
        var draft = string.Empty;
        Retry.WhileFalse(
            () => (draft = field.AsTextBox().Text).Contains("Draft", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false);
        Assert.Contains("Draft", draft, StringComparison.Ordinal);

        Resize(app.Window, NarrowWidth, 760);

        var below = Retry.WhileFalse(
            () => app.Find("DetailsRowView").BoundingRectangle.Top >= grid.BoundingRectangle.Bottom
                && !field.IsOffscreen,
            AppSession.Wait,
            throwOnTimeout: false).Success;
        app.Screenshot("420-narrow-row-details");
        Assert.True(below, $"Details at {app.Find("DetailsRowView").BoundingRectangle}, rows at {grid.BoundingRectangle}.");
        Assert.Equal(draft, field.AsTextBox().Text);
        Assert.True(field.Properties.HasKeyboardFocus.ValueOrDefault);
        AssertInside(app.Window, grid, field, app.Find("DetailsFieldMenu_1"));
        // The strip keeps the whole of the tab in front.
        var front = app.Find("Tabs").FindFirstDescendant(
            condition => condition.ByControlType(ControlType.TabItem).And(condition.ByName("Artist")));
        Assert.NotNull(front);
        Assert.True(front.BoundingRectangle.Width >= 90, $"The tab is {front.BoundingRectangle.Width} wide.");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AFilterRuleTakesTwoLinesInANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Artist", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        app.WaitForCell(app.Find("ResultsGrid"), 0, 1, value => value == "AC/DC");
        app.Find("FilterButton").Patterns.Toggle.Pattern.Toggle();
        var value = app.Find("FilterValue0");
        var column = app.Find("FilterColumn0");

        Resize(app.Window, NarrowWidth, 760);

        Retry.WhileFalse(
            () => value.BoundingRectangle.Top >= column.BoundingRectangle.Bottom, AppSession.Wait, throwOnTimeout: false);
        app.Screenshot("421-narrow-filter");
        Assert.True(value.BoundingRectangle.Top >= column.BoundingRectangle.Bottom);
        AssertInside(
            app.Window,
            column,
            app.Find("FilterOperator0"),
            value,
            app.Find("AddFilter0"),
            app.Find("RemoveFilter0"),
            app.Find("FilterPresetsButton"),
            app.Find("ClearFilterButton"),
            app.Find("ApplyFilterButton"));
        Assert.InRange(app.Find("FilterPresetsButton").BoundingRectangle.Left - column.BoundingRectangle.Left, -1, 1);
        var edge = app.Find("RemoveFilter0").BoundingRectangle.Right;
        Assert.InRange(app.Find("AddFilterRaw").BoundingRectangle.Right - edge, -1, 1);
        Assert.InRange(app.Find("ClearFilterButton").BoundingRectangle.Right - edge, -1, 1);

        for (var rule = 1; rule < 5; rule++)
        {
            app.Find("AddFilter0").AsButton().Invoke();
            app.Find($"FilterColumn{rule}");
        }

        app.Screenshot("427-narrow-filter-rules");
        AssertInside(
            app.Window,
            app.Find("FilterMatch"),
            app.Find("FilterPresetsButton"),
            app.Find("ClearFilterButton"),
            app.Find("ApplyFilterButton"),
            app.Find("ResultsGrid"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ThePaletteStaysInsideANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        Resize(app.Window, NarrowWidth, 560);

        app.Chord(
            () => app.TryFind("PaletteSearch") is not null,
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.SHIFT,
            VirtualKeyShort.KEY_O);
        app.Find("PaletteSearch").AsTextBox().Text = "Album";
        app.FindByName("Album", app.Find("PaletteResults"));

        app.Screenshot("422-narrow-palette", screen: true);
        AssertInside(app.Window, app.Find("PaletteSearch"), app.Find("PaletteResults"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheConnectionsPageFitsANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Find("HomeItem").AsListBoxItem().Select();
        app.FindByNamePrefix("Chinook (Sample),", app.Find("ConnectionTree"));

        Resize(app.Window, NarrowWidth, 760);

        var search = app.Find("LibrarySearch");
        var add = app.Find("NewConnectionButton");
        Retry.WhileFalse(
            () => search.BoundingRectangle.Top >= add.BoundingRectangle.Bottom, AppSession.Wait, throwOnTimeout: false);
        app.Screenshot("423-narrow-home");
        Assert.True(search.BoundingRectangle.Top >= add.BoundingRectangle.Bottom);
        AssertInside(app.Window, search, add, app.Find("ConnectionTree"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheSettingsListSitsOverThePageInANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Find("SettingsButton").AsButton().Invoke();
        app.ShowSettingsPage("Appearance");
        var title = app.Find("SettingsPageTitle");
        Assert.True(title.BoundingRectangle.Left >= app.Find("SettingsPage_Appearance").BoundingRectangle.Right);

        Resize(app.Window, NarrowWidth, 760);

        var over = Retry.WhileFalse(
            () => AppSession.Holds(() => app.Find("SettingsPageTitle").BoundingRectangle.Top
                >= app.Find("SettingsPage_Appearance").BoundingRectangle.Bottom),
            AppSession.Wait,
            throwOnTimeout: false).Success;
        app.Screenshot("439-narrow-settings");
        Assert.True(over);
        AssertInside(app.Window, app.Find("SettingsPageTitle"), app.Find("ThemeBox"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheConnectionFormFitsItsNarrowestWidth(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_postgres", form), () => app.TryFind("HostBox", form) is not null, form);
        Resize(form, 560, 760);

        AssertInside(form, app.Find("NameBox", form), app.Find("HostBox", form), app.Find("PortBox", form));
        app.Find("PortBox", form).AsTextBox().Text = "x";
        app.Find("SaveButton", form).AsButton().Invoke();
        var status = app.Find("FormStatus", form);
        AppSession.WaitForText(status, text => text.Length > 0);
        app.Screenshot("424-narrow-form", form);
        var save = app.Find("SaveButton", form);
        Assert.True(status.BoundingRectangle.Bottom <= save.BoundingRectangle.Top);
        AssertInside(
            form, status, app.Find("TestButton", form), app.Find("ConnectButton", form), save, app.Find("CancelButton", form));

        app.Find("AppearanceExpander", form).Patterns.ScrollItem.PatternOrDefault?.ScrollIntoView();
        app.Click(
            app.Find("AppearanceExpander", form), () => app.TryFind("ColorBox", form) is not null, form);
        var color = app.Find("ColorBox", form);
        app.Screenshot("425-narrow-form-card", form);
        // Under its header, the field takes the card's whole width. Beside one, it keeps its own.
        var tls = app.Find("TlsModeBox", form);
        Assert.True(tls.BoundingRectangle.Width > 300, $"The TLS field is {tls.BoundingRectangle.Width} wide.");
        Assert.True(color.BoundingRectangle.Width >= 240, $"The color field is {color.BoundingRectangle.Width} wide.");
        AssertInside(form, tls, color);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheEditorsFindBarFitsANarrowWindow(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", "select 1 as one, 2 as two");

        Resize(app.Window, NarrowWidth, 760);
        app.FindEditor("Query 1").Focus();
        app.Chord(
            () => app.TryFind("ReplaceBox") is { IsOffscreen: false }, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_H);
        app.Find("FindBox").AsTextBox().Text = "as";

        app.Screenshot("428-narrow-editor-find");
        AssertInside(
            app.Window,
            app.Find("FindReplaceToggle"),
            app.Find("FindBox"),
            app.FindByName("Next match (F3)"),
            app.FindByName("Close (Esc)"),
            app.Find("ReplaceBox"),
            app.Find("ReplaceAllButton"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheTerminalsFindBarFitsANarrowWindow(string theme)
    {
        using var app = LaunchWithTerminal(theme);
        OpenSample(app);
        app.Click(app.Find("FileMenu"), () => app.TryFind("MenuNewTerminalTab") is { IsEnabled: true });
        app.Click(app.Find("MenuNewTerminalTab"), () => app.TryFind("TerminalView") is not null);

        Resize(app.Window, NarrowWidth, 760);
        app.Find("TerminalView").Focus();
        app.Chord(
            () => app.TryFind("TerminalFindBox") is { IsOffscreen: false },
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.SHIFT,
            VirtualKeyShort.KEY_F);

        app.Screenshot("429-narrow-terminal-find");
        AssertInside(
            app.Window,
            app.Find("TerminalFindBox"),
            app.Find("TerminalFindOlder"),
            app.Find("TerminalFindNewer"),
            app.Find("TerminalFindClose"));
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ALongRunShowsItsProgressUntilItIsStopped(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", Endless);
        app.Chord(() => app.Find("StopButton").IsEnabled, VirtualKeyShort.CONTROL, VirtualKeyShort.ENTER);

        app.Find("ResultsProgress");
        app.Screenshot("426-run-progress");
        app.Find("StopButton").AsButton().Invoke();

        Assert.True(Retry.WhileTrue(
            () => app.TryFind("ResultsProgress") is not null, AppSession.Wait, throwOnTimeout: false).Success);
    }

    private static void Resize(Window window, int width, int height)
    {
        window.Patterns.Window.Pattern.SetWindowVisualState(WindowVisualState.Normal);
        window.Patterns.Transform.Pattern.Move(40, 20);
        // The sizes are effective pixels, and UI Automation takes physical ones.
        var scale = TopWindows.ScaleOf(window.Properties.NativeWindowHandle.Value);
        width = (int)Math.Round(width * scale);
        window.Patterns.Transform.Pattern.Resize(width, Math.Round(height * scale));
        Assert.True(
            Retry.WhileFalse(
                () => Math.Abs(window.BoundingRectangle.Width - width) <= 2, AppSession.Wait, throwOnTimeout: false).Success,
            $"The window is {window.BoundingRectangle.Width} wide.");
    }

    // The window has its new size before what it holds is laid out again.
    private static void AssertInside(Window window, params AutomationElement[] elements)
    {
        foreach (var element in elements)
        {
            Assert.True(
                Retry.WhileFalse(
                    () => AppSession.Holds(() => element.BoundingRectangle is { Width: > 0, Height: > 0 } rectangle
                        && window.BoundingRectangle.Contains(rectangle)),
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                $"{element.Properties.AutomationId.ValueOrDefault} at "
                    + $"{element.Properties.BoundingRectangle.ValueOrDefault} is outside {window.BoundingRectangle}.");
        }
    }
}
