using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void TheDatabaseExportsThroughTheSavePickerAndASqlFileRunsOnIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        var seed = Path.Combine(app.DataFolder, "widgets.sql");
        File.WriteAllText(
            seed,
            "CREATE TABLE TableProWidgets (Id INTEGER PRIMARY KEY, Name TEXT);\r\n"
            + "INSERT INTO TableProWidgets (Name) VALUES ('Sprocket');\r\n"
            + "INSERT INTO TableProWidgets (Name) VALUES ('Gear');\r\n");
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.FindByName("Genre", tree);

        OpenDatabaseMenuItem(app, "MenuExportDatabase", () => app.TryFind("PrimaryButton") is not null);
        Assert.StartsWith("Tables, views, routines and triggers of", app.Find("DumpDescription").Name, StringComparison.Ordinal);
        Assert.True(app.Find("DumpIncludeRows").AsCheckBox().IsChecked);
        app.Screenshot("330-export-database-dialog");
        // The system's Save As dialog is not driven here; the core's and the interop's tests write the file.
        app.PressDialogButton("Export...");
        var save = Retry.WhileNull(() => FileDialog(app), AppSession.Wait, throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The Save As dialog did not appear.");
        save.SetForeground();
        Keyboard.Type(VirtualKeyShort.ESCAPE);
        Assert.True(
            Retry.WhileFalse(() => FileDialog(app) is null, AppSession.Wait, throwOnTimeout: false).Success,
            "The Save As dialog stayed open.");

        OpenDatabaseMenuItem(app, "MenuImportSqlFile", () => FileDialog(app) is not null);
        OpenInFileDialog(app, seed);
        Assert.Equal("widgets.sql", AppSession.WaitForText(app.Find("SqlImportFile"), text => text.Length > 0));
        Assert.True(app.Find("SqlImportStopOnError").AsCheckBox().IsChecked);
        app.Screenshot("331-import-sql-file-dialog");
        app.PressDialogButton("Import");

        var summary = AppSession.WaitForText(
            app.Find("SqlImportSummary"),
            text => text.StartsWith("3 statements run", StringComparison.Ordinal));
        Assert.StartsWith("3 statements run", summary, StringComparison.Ordinal);
        app.Screenshot("332-import-sql-file-done");
        // By its name too: a tab's own close button carries the same automation id.
        var close = Retry.WhileNull(
                () => app.Window.FindFirstDescendant(condition =>
                    condition.ByAutomationId("CloseButton").And(condition.ByName("Close"))),
                AppSession.Wait,
                throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The import dialog has no Close button.");
        close.AsButton().Invoke();
        Assert.True(
            Retry.WhileFalse(() => app.TryFind("SqlImportSummary") is null, AppSession.Wait, throwOnTimeout: false).Success,
            "The import dialog stayed open.");

        var made = Retry.WhileNull(
            () => tree.FindFirstDescendant(condition => condition.ByName("TableProWidgets")),
            AppSession.Wait,
            throwOnTimeout: false).Result;
        app.Screenshot("333-import-sql-file-tree");
        Assert.NotNull(made);
    }

    // Database is a menu bar item; its items are enabled once the window's session says what it can do.
    private static void OpenDatabaseMenuItem(AppSession app, string item, Func<bool> landed)
    {
        app.Click(app.Find("DatabaseMenu"), () => app.TryFind(item) is { IsEnabled: true });
        app.Click(app.Find(item), landed);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASqliteDatabaseIsBackedUpAndRestoredAfterAQuestionThatNamesIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.Click(app.FindByName("Genre", tree), () => app.TryFind("TableStatus") is not null);
        var grid = app.Find("ResultsGrid");
        var stored = app.WaitForCell(grid, 0, 1, value => value.Length > 0);

        OpenDatabaseMenuItem(app, "MenuBackUpDatabase", () => FileDialog(app) is not null);
        var written = Path.Combine(app.DataFolder, "copy.sqlite");
        SaveInFileDialog(app, app.Window, written);
        app.FindByName("Backed up to copy.sqlite", app.Find("ExportBar"));
        // A backup renamed to a suffix that isn't SQLite's is still one.
        var backup = Path.Combine(app.DataFolder, "copy.bak");
        File.Move(written, backup);

        app.Click(CellOf(grid, 0, 1));
        app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.F2);
        Keyboard.Type("Not in the backup");
        app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
        Assert.Equal("edited", ItemStatusOf(grid, 0, 1));

        OpenDatabaseMenuItem(app, "MenuRestoreDatabase", () => FileDialog(app) is not null);
        OpenInFileDialog(app, backup);
        app.FindByName("Restore “Chinook (Sample)”?");
        app.FindByName("Unsaved changes in open tables will be discarded.");
        app.Screenshot("397-restore-database-question");
        app.PressDialogButton("Restore");
        app.FindByName("Restored from copy.bak", app.Find("ExportBar"));
        app.FindByName("Genre", tree);
        app.WaitForCell(app.Find("ResultsGrid"), 0, 1, value => value == stored);
        app.Screenshot("398-database-restored");
    }
}
