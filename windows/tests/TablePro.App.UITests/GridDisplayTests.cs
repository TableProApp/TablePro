using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

// Settings' row height, date format and alternate rows reach a grid already open; DuckDB types its dates, SQLite does not.
public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheGridsRowHeightDateFormatAndStripesApplyToAnOpenGrid(string theme)
    {
        using var app = AppSession.Launch(theme);
        var file = Path.Combine(app.DataFolder, "dates.duckdb");
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.FindInView("Engine_duckdb", form), () => app.TryFind("FileBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = "Dates";
        app.Click(app.Find("NewFileButton", form), () => SaveDialog(app, form) is not null, form);
        SaveInFileDialog(app, form, file);
        var fileBox = app.Find("FileBox", form).AsTextBox();
        Assert.True(
            Retry.WhileFalse(() => Path.GetFileName(fileBox.Text) == Path.GetFileName(file), AppSession.Wait, throwOnTimeout: false).Success,
            "The form shows " + fileBox.Text);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");
        app.Find("ObjectTree");

        app.TypeInto(
            "Query 1",
            "SELECT i AS id, DATE '2024-12-31' + i::INTEGER AS day, TIMESTAMP '2024-12-31 23:59:58' AS stamp, "
            + "'2024-12-31' AS note FROM range(12) AS t(i)");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 2, value => value == "2024-12-31 23:59:58");
        var normal = CellOf(grid, 0, 2).BoundingRectangle.Height;

        OpenSettings();
        Assert.Equal(ToggleState.On, app.Find("GridAlternateRowsSwitch").AsToggleButton().ToggleState);
        app.Find("GridDateFormatBox").AsComboBox().Select("US long (12/31/2024 11:59:59 PM)");
        app.Find("GridRowHeightBox").AsComboBox().Select("Spacious");
        app.Find("GridRowHeightBox").Focus();
        app.Screenshot("370-settings-grid-display");
        var saved = Retry.WhileFalse(
            () => File.ReadAllText(Path.Combine(app.DataFolder, "settings.json")) is var json
                && json.Contains("\"gridDateFormat\": \"UsLong\"", StringComparison.Ordinal)
                && json.Contains("\"gridRowHeight\": \"Spacious\"", StringComparison.Ordinal)
                && json.Contains("\"gridAlternateRows\": true", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false).Success;
        Assert.True(saved);

        app.Find("Rail_Dates").AsListBoxItem().Select();
        grid = app.Find("ResultsGrid");
        Assert.Equal("12/31/2024 11:59:58 PM", app.WaitForCell(grid, 0, 2, value => value.EndsWith(" PM", StringComparison.Ordinal)));
        Assert.Equal("01/01/2025", app.WaitForCell(grid, 1, 1, value => value.Length > 0));
        Assert.Equal("2024-12-31", app.WaitForCell(grid, 0, 3, value => value.Length > 0));
        Assert.True(
            Retry.WhileFalse(() => CellOf(grid, 0, 2).BoundingRectangle.Height > normal, AppSession.Wait, throwOnTimeout: false).Success,
            $"A Spacious row stayed {CellOf(grid, 0, 2).BoundingRectangle.Height} high, as a Normal one at {normal}.");
        app.Screenshot("371-grid-us-dates-spacious-rows");

        OpenSettings();
        app.Find("GridAlternateRowsSwitch").AsToggleButton().Toggle();
        app.Find("GridDateFormatBox").AsComboBox().Select("EU short (31/12/2024)");
        app.Find("Rail_Dates").AsListBoxItem().Select();
        grid = app.Find("ResultsGrid");
        Assert.Equal("31/12/2024", app.WaitForCell(grid, 0, 2, value => !value.EndsWith(" PM", StringComparison.Ordinal)));
        app.Screenshot("372-grid-eu-dates-no-stripes");

        // With a connection open Home hides its Settings button; the File menu reaches Settings from anywhere.
        void OpenSettings()
        {
            app.Click(app.Find("FileMenu"), () => app.TryFindMenuItem("Settings") is not null);
            app.FindMenuItem("Settings").Patterns.Invoke.Pattern.Invoke();
            app.ShowSettingsPage("Data");
        }
    }
}
