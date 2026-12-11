using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheDatabaseIsExportedToASqlFileAndASqlFileRunsOnIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        var dump = Path.Combine(app.DataFolder, "chinook-export.sql");
        var seed = Path.Combine(app.DataFolder, "widgets.sql");
        File.WriteAllText(
            seed,
            "CREATE TABLE TableProWidgets (Id INTEGER PRIMARY KEY, Name TEXT);\r\n"
            + "INSERT INTO TableProWidgets (Name) VALUES ('Sprocket');\r\n"
            + "INSERT INTO TableProWidgets (Name) VALUES ('Gear');\r\n");
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.FindByName("Genre", tree);

        OpenDatabaseMenuItem(app, "MenuExportDatabase");
        Assert.StartsWith("Tables, views, routines and triggers of", app.Find("DumpDescription").Name, StringComparison.Ordinal);
        Assert.True(app.Find("DumpIncludeRows").AsCheckBox().IsChecked);
        app.Screenshot("330-export-database-dialog");
        app.PressDialogButton("Export...");
        SaveInFileDialog(app, dump);

        var bar = app.Find("ExportBar");
        app.FindByNamePrefix("Exported ", bar);
        app.Screenshot("331-export-database-done");
        Assert.Contains("CREATE TABLE", File.ReadAllText(dump), StringComparison.OrdinalIgnoreCase);

        OpenDatabaseMenuItem(app, "MenuImportSqlFile", () => FileDialog(app) is not null);
        OpenInFileDialog(app, seed);
        Assert.Equal("widgets.sql", AppSession.WaitForText(app.Find("SqlImportFile"), text => text.Length > 0));
        Assert.True(app.Find("SqlImportStopOnError").AsCheckBox().IsChecked);
        app.Screenshot("332-import-sql-file-dialog");
        app.PressDialogButton("Import");

        var summary = AppSession.WaitForText(
            app.Find("SqlImportSummary"),
            text => text.StartsWith("3 statements run", StringComparison.Ordinal));
        Assert.StartsWith("3 statements run", summary, StringComparison.Ordinal);
        app.Screenshot("333-import-sql-file-done");
        app.CloseDialog();

        Assert.True(Retry.WhileNull(
            () => tree.FindFirstDescendant(condition => condition.ByName("TableProWidgets")),
            AppSession.Wait,
            throwOnTimeout: false).Result is not null);
    }

    // Database is a menu bar item; its items are enabled once the window's session says what it can do.
    private static void OpenDatabaseMenuItem(AppSession app, string item, Func<bool>? landed = null)
    {
        app.Click(app.Find("DatabaseMenu"), () => app.TryFind(item) is { IsEnabled: true });
        app.Click(app.Find(item), landed ?? (() => app.TryFind("PrimaryButton") is not null));
    }

    // The system's Save As dialog is Win32: control 1001 is its File name box, and Enter saves to the path typed there.
    private static void SaveInFileDialog(AppSession app, string path)
    {
        var dialog = Retry.WhileNull(() => FileDialog(app), AppSession.Wait, throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The Save As dialog did not appear.");
        dialog.SetForeground();
        var name = Retry.WhileNull(
                () => dialog.FindFirstDescendant(condition =>
                    condition.ByAutomationId("1001").And(condition.ByControlType(ControlType.Edit))),
                AppSession.Wait,
                throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The Save As dialog has no File name box.");
        name.Focus();
        name.AsTextBox().Text = path;
        Keyboard.Type(VirtualKeyShort.RETURN);
        if (!Retry.WhileFalse(() => FileDialog(app) is null, AppSession.Wait, throwOnTimeout: false).Success)
        {
            throw new InvalidOperationException("The Save As dialog did not take the file.");
        }
    }
}
