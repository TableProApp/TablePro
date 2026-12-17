using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ASaveKilledBeforeItsCommitKeepsTheRowsAndRecoversTheEdits(string theme)
    {
        const string Renamed = "AC/DC (killed before commit)";
        const string Added = "Inserted before the kill";
        var folder = AppSession.NewDataFolder(theme);
        var session = Path.Combine(folder, "session.json");
        var database = Path.Combine(folder, "Samples", "Chinook.sqlite");
        var journal = database + "-journal";

        using (var app = AppSession.Relaunch(folder, theme))
        {
            app.OpenSampleFromHelp();

            // A reader in this other tab holds the rollback journal's read lock, so the save writes its
            // transaction but cannot commit it. The journal shows that the write is in flight.
            app.TypeInto("Query 1", "PRAGMA journal_mode;");
            app.Chord(() => CellShows(app, "delete"), VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
            Assert.Equal("delete", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "delete"));

            app.TypeInto("Query 1", "BEGIN; SELECT COUNT(*) FROM Artist;");
            app.Chord(() => CellShows(app, "275"), VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
            Assert.Equal("275", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "275"));

            var tree = app.Find("ObjectTree");
            app.Click(app.FindByName("Artist", tree), () => app.TryFind("TableStatus") is not null);
            AppSession.WaitForText(app.Find("TableStatus"), value => value.StartsWith("Rows: 275", StringComparison.Ordinal));
            Assert.True(
                Retry.WhileFalse(
                    () => app.TryFind("TransactionElsewhereBar") is { IsOffscreen: false },
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                "the query tab did not keep its read transaction");

            var grid = app.Find("ResultsGrid");
            app.Click(CellOf(grid, 0, 1));
            app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.F2);
            Keyboard.Type(Renamed);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal("edited", ItemStatusOf(grid, 0, 1));

            app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.CONTROL, VirtualKeyShort.SHIFT, VirtualKeyShort.KEY_N);
            Keyboard.Type(Added);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal(Added, app.WaitForCell(grid, 275, 1, value => value == Added));
            Assert.Equal("new row", ItemStatusOf(grid, 275, 1));
            app.Screenshot("64-kill-during-save-pending");

            var status = app.Find("TableStatus");
            Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_S);
            Assert.True(
                Retry.WhileFalse(
                    () => app.TryFind("SaveReviewStatements") is not null
                        || AppSession.TextOf(status) == "Saving changes...",
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                "the save did not start");
            if (app.TryFind("SaveReviewStatements") is not null)
            {
                app.PressDialogButton();
            }

            Assert.True(
                Retry.WhileFalse(
                    () => AppSession.TextOf(status) == "Saving changes...", AppSession.Wait, throwOnTimeout: false).Success,
                "the save did not reach the engine");
            Assert.True(
                Retry.WhileFalse(() => File.Exists(journal), AppSession.Wait, throwOnTimeout: false).Success,
                "the save did not write its transaction journal");
            app.Kill();
            Assert.True(File.Exists(journal), "the killed save left no hot journal to roll back");
        }

        Assert.True(FileHolds(session, "\"uncertain\": true"), "the session file did not keep the save as uncertain");

        using (var again = AppSession.Relaunch(folder, theme))
        {
            var grid = again.Find("ResultsGrid");
            Assert.Equal(Renamed, again.WaitForCell(grid, 0, 1, value => value == Renamed));
            Assert.Equal("edited", ItemStatusOf(grid, 0, 1));
            Assert.Equal(Added, again.WaitForCell(grid, 275, 1, value => value == Added));
            Assert.Equal("new row", ItemStatusOf(grid, 275, 1));
            Assert.NotNull(again.TryFind("RecoveredEditsBar"));
            Assert.False(again.Find("SaveChangesButton").IsEnabled);
            again.Screenshot("65-kill-during-save-recovered");

            // A new query tab reads the table itself, not the pending edits laid over it.
            again.Chord(
                () => again.Find("Tabs").FindFirstDescendant(condition => condition.ByName("Query 2")) is not null,
                VirtualKeyShort.CONTROL,
                VirtualKeyShort.KEY_T);
            RunQuery(again, "SELECT Name FROM Artist WHERE ArtistId = 1;", "AC/DC");
            RunQuery(again, "SELECT COUNT(*) FROM Artist WHERE Name = 'Inserted before the kill';", "0");
            RunQuery(again, "PRAGMA integrity_check;", "ok");

            again.Click(again.FindByName("Artist", again.Find("ObjectTree")), () => again.TryFind("RecoveredEditsBar") is not null);
            var table = again.Find("ResultsGrid");

            // Discarding the uncertain save reads the rows as the killed writer left them: all old, none half written.
            again.Click(again.Find("DiscardChangesButton"), () => again.TryFind("PrimaryButton") is not null);
            again.PressDialogButton();
            Assert.Equal("AC/DC", again.WaitForCell(table, 0, 1, value => value == "AC/DC"));
            Assert.True(
                Retry.WhileFalse(() => ItemStatusOf(table, 0, 1).Length == 0, AppSession.Wait, throwOnTimeout: false).Success);
            Assert.Equal(275, table.Patterns.Grid.Pattern.RowCount);
            Assert.False(again.Find("SaveChangesButton").IsEnabled);
            Assert.True(again.TryFind("RecoveredEditsBar") is null or { IsOffscreen: true });
            Assert.True(
                Retry.WhileFalse(() => !FileHolds(session, Renamed), AppSession.Wait, throwOnTimeout: false).Success,
                "the discarded edit stayed in the session file");
        }
    }

    private static bool CellShows(AppSession app, string expected) =>
        AppSession.Holds(() =>
            app.TryFind("ResultsGrid")?.Patterns.Grid.Pattern.GetItem(0, 0)?.Name == expected);

    private static void RunQuery(AppSession app, string sql, string expected)
    {
        app.TypeInto("Query 2", sql);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
        Assert.Equal(expected, app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == expected));
    }
}
