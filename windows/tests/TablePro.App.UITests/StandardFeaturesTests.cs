using System.Globalization;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    private const string ShopUrl = "postgresql://app@db.example.com:5433/shop";

    [Theory]
    [MemberData(nameof(Themes))]
    public void ALongErrorUnderAFieldWraps(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewFromUrlButton"), () => app.TryFind("HomeUrlBox") is not null);
        var box = app.Find("HomeUrlBox");

        var plain = box.BoundingRectangle.Height;
        var oneLine = HeightWithError("not a url", "This isn't a connection URL.", above: plain);
        // Half of a surrogate pair, which no file name can hold.
        HeightWithError(
            "sqlite:///C:/half\uD83D.db",
            "This connection URL holds text that isn't valid UTF-8, so a file it names can't be read. Fix the URL, then paste it again.",
            above: oneLine);
        app.Screenshot("120-url-error-wraps");

        int HeightWithError(string url, string error, int above)
        {
            box.AsTextBox().Text = url;
            app.Find("HomeUrlContinueButton").AsButton().Invoke();
            Retry.WhileFalse(
                () => box.Properties.FullDescription.ValueOrDefault == error && box.BoundingRectangle.Height > above,
                AppSession.Wait,
                throwOnTimeout: false);
            Assert.Equal(error, box.Properties.FullDescription.ValueOrDefault);
            var height = box.BoundingRectangle.Height;
            Assert.True(height > above, $"The field stayed {height} high.");
            return height;
        }
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AUrlOnTheConnectionsPageStartsAConnectionFromTheButtonAndFromPaste(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.Click(app.Find("NewFromUrlButton"), () => app.TryFind("HomeUrlBox") is not null);
        app.Find("HomeUrlBox").AsTextBox().Text = ShopUrl;
        app.Screenshot("120-new-from-url");
        app.Click(app.Find("HomeUrlContinueButton"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        Assert.Equal("db.example.com", app.Find("HostBox", form).AsTextBox().Text);
        Assert.Equal("5433", app.Find("PortBox", form).AsTextBox().Text);
        Assert.Equal("shop", app.Find("DatabaseBox", form).AsTextBox().Text);
        Assert.Equal("app", app.Find("UserBox", form).AsTextBox().Text);
        app.Screenshot("121-new-from-url-form", form);
        app.Find("CancelButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        // Copied from the page's own search box, so the test needs no clipboard of its own.
        app.OpenSampleFromHelp();
        app.Find("HomeItem").AsListBoxItem().Select();
        var search = app.Find("LibrarySearch").FindFirstDescendant(condition => condition.ByControlType(ControlType.Edit));
        Assert.NotNull(search);
        app.Click(search);
        Keyboard.Type(ShopUrl.Replace("5433", "5434", StringComparison.Ordinal));
        app.Chord(() => true, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
        app.Chord(() => true, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_C);
        // Typed away, as a value set through UI Automation leaves the suggestion box's filter in place.
        app.Chord(() => true, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
        Keyboard.Type(VirtualKeyShort.BACK);
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("ConnectionTree") is { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Click(app.FindByNamePrefix("Chinook (Sample),", app.Find("ConnectionTree")));
        app.Chord(() => app.HasWindow("New connection"), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_V);
        form = app.WaitForWindow("New connection");
        Assert.Equal("5434", app.Find("PortBox", form).AsTextBox().Text);
        app.Find("CancelButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        // With the focus on the rail, outside the page, where a key handler on the page never sees the key.
        app.Click(app.Find("HomeItem"));
        app.Chord(() => app.HasWindow("New connection"), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_V);
        form = app.WaitForWindow("New connection");
        Assert.Equal("5434", app.Find("PortBox", form).AsTextBox().Text);
        app.Find("CancelButton", form).AsButton().Invoke();
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void JumpHostsAreCheckedSavedAndShownAgain(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_postgres", form), () => app.TryFind("HostBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = "Behind bastions";
        app.Find("SshSwitch", form).AsToggleButton().Toggle();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("SshHostBox", form) is { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Find("SshHostBox", form).AsTextBox().Text = "bastion.example.com";
        var jumps = app.Find("SshJumpHostsBox", form).AsTextBox();

        jumps.Text = "jump1,,jump2";
        app.Find("SaveButton", form).AsButton().Invoke();
        Assert.True(Retry.WhileFalse(
            () => app.Find("SshJumpHostsBox", form).Properties.FullDescription.ValueOrDefault is { Length: > 0 },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        // UI Automation cuts a rectangle at the page's edge, so a message that ends above it shows whole.
        var message = app.Find("SshJumpHostsBox", form).Properties.FullDescription.Value;
        var page = app.Find("DetailsPage", form);
        var whole = Retry.WhileFalse(
            () => AppSession.Holds(() => app.FindByName(message, page) is { IsOffscreen: false } text
                && text.BoundingRectangle.Bottom < page.BoundingRectangle.Bottom),
            AppSession.Wait,
            throwOnTimeout: false).Success;
        app.Screenshot("122-jump-hosts-refused", form);
        Assert.True(whole, "The form's footer hides the message under Jump hosts.");

        jumps.Text = "ops@jump1:2200, jump2";
        app.Find("SshJumpHostsBox", form).Focus();
        app.Screenshot("123-jump-hosts", form);
        app.Find("SaveButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        app.RightClick(app.FindByNamePrefix("Behind bastions,", app.Find("ConnectionTree")));
        app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
        var edit = app.WaitForWindow("Edit connection");
        Assert.Equal("ops@jump1:2200, jump2", app.Find("SshJumpHostsBox", edit).AsTextBox().Text);
        app.Find("CancelButton", edit).AsButton().Invoke();
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AGroupTakesAColourFromItsMenu(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");
        app.Find("NewGroupButton").AsButton().Invoke();
        app.Find("NameDialogBox").AsTextBox().Text = "Production";
        app.PressDialogButton();

        app.RightClick(() => app.FindByName("Production", tree), () => app.TryFindMenuItem("Color") is not null);
        var saved = app.LibrarySaves("\"color\"\\s*:\\s*\"red\"");
        // The whole menu, not only its submenu: one still closing would pass for the one opened next.
        app.Click(app.OpenSubmenu("Color", "Red"), () => app.TryFindMenuItem("Color") is null);

        Assert.True(
            Retry.WhileFalse(saved, AppSession.Wait, throwOnTimeout: false).Success,
            "No save gave the group its color.");
        // The menu opened again shows the colour checked, and the folder takes it.
        app.RightClick(() => app.FindByName("Production", tree), () => app.TryFindMenuItem("Color") is not null);
        app.OpenSubmenu("Color", "Red");
        app.Screenshot("124-group-color");
        Keyboard.Type(VirtualKeyShort.ESCAPE, VirtualKeyShort.ESCAPE);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TheDetailsPaneEditsTheFocusedRowAndShowsTheTablesFigures(string theme)
    {
        const string Renamed = "AC/DC (details)";
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Artist", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 1, value => value == "AC/DC");
        app.Click(CellOf(grid, 0, 1));

        app.Click(app.Find("DetailsButton"), () => app.TryFind("DetailsField_1") is not null);
        var name = app.Find("DetailsField_1").AsTextBox();
        Assert.Equal("AC/DC", name.Text);
        Assert.True(app.Find("DetailsField_0").AsTextBox().IsReadOnly);
        app.Screenshot("125-row-details");

        // Kept when the field loses the focus, as a cell's editor keeps what was typed.
        app.Click(name);
        app.Chord(() => true, VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
        Keyboard.Type(Renamed);
        app.Click(CellOf(grid, 1, 1));
        Assert.Equal(Renamed, app.WaitForCell(grid, 0, 1, value => value == Renamed));
        Assert.Equal("edited", ItemStatusOf(grid, 0, 1));
        app.Click(CellOf(grid, 0, 1));
        Assert.Equal(Renamed, Retry.WhileNull(
            () => app.TryFind("DetailsField_1")?.AsTextBox().Text is Renamed ? Renamed : null,
            AppSession.Wait,
            throwOnTimeout: false).Result);
        app.Screenshot("126-row-details-edited");

        app.Click(app.Find("DetailsTableView"), () => app.TryFind("DetailsDataSizeValue") is not null);
        var data = AppSession.WaitForText(app.Find("DetailsDataSizeValue"), text => text.Length > 0);
        Assert.DoesNotContain("Not reported", data, StringComparison.Ordinal);
        Assert.Contains("Not reported", AppSession.TextOf(app.Find("DetailsCommentValue")), StringComparison.Ordinal);
        // The sample is a SQLite file, which runs in the app, so its version is the library's.
        var library = AppSession.TextOf(app.Find("DetailsServerValue"));
        Assert.StartsWith("Library: SQLite 3.", library, StringComparison.Ordinal);
        app.Screenshot("127-table-details");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ColumnsHideMoveAndFreezeAndTheTableOpensAgainWithThem(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.Click(app.FindByName("Track", tree), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 1, value => value.Length > 0);
        Assert.Equal("Name", HeaderOf(grid, 1));

        app.RightClick(HeaderElement(grid, 1), () => app.TryFindMenuItem("Hide column") is not null);
        app.Screenshot("128-column-menu");
        app.Click(app.FindMenuItem("Hide column"));
        Assert.True(Retry.WhileFalse(() => HeaderOf(grid, 1) == "AlbumId", AppSession.Wait, throwOnTimeout: false).Success);

        // Alt+Right moves the focused column one place, as Move column right in its menu does.
        app.Click(CellOf(grid, 0, 1));
        app.Chord(() => HeaderOf(grid, 2) == "AlbumId", VirtualKeyShort.ALT, VirtualKeyShort.RIGHT);
        Assert.Equal("MediaTypeId", HeaderOf(grid, 1));

        app.RightClick(HeaderElement(grid, 0), () => app.TryFindMenuItem("Freeze up to this column") is not null);
        app.Click(app.FindMenuItem("Freeze up to this column"));
        app.Screenshot("129-columns-arranged");

        var tabs = app.Find("Tabs");
        bool Open() => tabs.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("Track"))) is not null;
        app.Chord(() => !Open(), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_W);
        app.Click(app.FindByName("Track", tree), () => app.TryFind("TableStatus") is not null);
        grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 0, value => value.Length > 0);
        Assert.Equal("MediaTypeId", HeaderOf(grid, 1));
        Assert.Equal("AlbumId", HeaderOf(grid, 2));

        app.Click(app.Find("ColumnsButton"), () => app.TryFindMenuItem("Name") is not null);
        app.Screenshot("130-columns-list");
        app.Click(app.FindMenuItem("Reset columns"));
        Assert.True(Retry.WhileFalse(() => HeaderOf(grid, 1) == "Name", AppSession.Wait, throwOnTimeout: false).Success);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void SelectedCellsShowTheirCountSumAndAverage(string theme)
    {
        const int Milliseconds = 6;
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        var values = Enumerable.Range(0, 5)
            .Select(row => long.Parse(
                app.WaitForCell(grid, row, Milliseconds, value => value.Length > 0), NumberStyles.Integer, CultureInfo.InvariantCulture))
            .ToList();

        app.Click(CellOf(grid, 0, Milliseconds));
        using (Keyboard.Pressing(VirtualKeyShort.SHIFT))
        {
            Keyboard.Type(Enumerable.Repeat(VirtualKeyShort.DOWN, 4).ToArray());
        }

        var expected = values.Sum().ToString("N0", CultureInfo.GetCultureInfo("en-US"));
        var summary = AppSession.WaitForText(app.Find("SelectionSummary"), text => text.Contains("Count: 5", StringComparison.Ordinal));
        Assert.StartsWith($"Sum: {expected}", summary, StringComparison.Ordinal);
        app.Screenshot("131-selection-summary");

        app.Click(app.Find("SelectionSummary"), () => app.TryFind("SummaryMaximumValue") is not null);
        Assert.EndsWith(values.Max().ToString("N0", CultureInfo.GetCultureInfo("en-US")),
            AppSession.TextOf(app.Find("SummaryMaximumValue")), StringComparison.Ordinal);
        app.Screenshot("132-selection-summary-figures");
        Keyboard.Type(VirtualKeyShort.ESCAPE);
    }

    private static AutomationElement HeaderElement(AutomationElement grid, int column) =>
        CellOf(grid, 0, column).Patterns.TableItem.Pattern.ColumnHeaderItems.Value.Single();

    // A header rebuilt by a change of layout is gone from UI Automation for a moment.
    private static string HeaderOf(AutomationElement grid, int column)
    {
        var name = string.Empty;
        return AppSession.Holds(() =>
        {
            name = HeaderElement(grid, column).Properties.Name.ValueOrDefault ?? string.Empty;
            return true;
        })
            ? name
            : string.Empty;
    }
}
