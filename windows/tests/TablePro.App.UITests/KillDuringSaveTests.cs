using System.Buffers.Binary;
using System.Diagnostics;
using System.Text.Json;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // The recursive count holds the transaction open after the update spills, so the kill does not race the commit.
    private const string SlowSaveSetup =
        "CREATE TABLE padding (id INTEGER PRIMARY KEY, body BLOB); "
        + "INSERT INTO padding (body) SELECT zeroblob(4000) FROM "
        + "(WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 10000) "
        + "SELECT n FROM numbers); "
        + "CREATE TRIGGER pad_artist_rename AFTER UPDATE OF Name ON Artist "
        + "BEGIN UPDATE padding SET body = zeroblob(4001); "
        + "SELECT COUNT(*) FROM (WITH RECURSIVE slowdown(n) AS "
        + "(SELECT 1 UNION ALL SELECT n + 1 FROM slowdown WHERE n < 5000000) "
        + "SELECT n FROM slowdown); END;";

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASaveKilledWhileItsJournalIsHotRollsBackAndRecoversTheEdits(string theme)
    {
        const string Renamed = "AC/DC (killed during save)";
        const string Added = "Inserted before the kill";
        var folder = AppSession.NewDataFolder(theme);
        var session = Path.Combine(folder, "session.json");
        var database = Path.Combine(folder, "Samples", "Chinook.sqlite");
        var journal = database + "-journal";

        using (var app = AppSession.Relaunch(folder, theme))
        {
            app.OpenSampleFromHelp();

            app.TypeInto("Query 1", "PRAGMA journal_mode;");
            app.Chord(() => CellShows(app, "delete"), VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
            Assert.Equal("delete", app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == "delete"));

            // The trigger rewrites a large table during the save, so SQLite spills the save to a rollback journal
            // and marks the journal hot while the statement and commit are still running.
            app.TypeInto("Query 1", SlowSaveSetup);
            app.Chord(
                () => AppSession.TextOf(app.Find("QueryStatus"))
                    .StartsWith("3 statements ran", StringComparison.Ordinal),
                VirtualKeyShort.CONTROL,
                VirtualKeyShort.RETURN);

            var tree = app.Find("ObjectTree");
            app.Click(app.FindByName("Artist", tree), () => app.TryFind("TableStatus") is not null);
            AppSession.WaitForText(
                app.Find("TableStatus"),
                value => value.StartsWith("Rows: 275", StringComparison.Ordinal));

            var grid = app.Find("ResultsGrid");
            app.Click(CellOf(grid, 0, 1));
            app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.F2);
            Keyboard.Type(Renamed);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal("edited", ItemStatusOf(grid, 0, 1));

            app.Chord(
                () => GridEditor(grid) is not null,
                VirtualKeyShort.CONTROL,
                VirtualKeyShort.SHIFT,
                VirtualKeyShort.KEY_N);
            Keyboard.Type(Added);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal(Added, app.WaitForCell(grid, 275, 1, value => value == Added));
            Assert.Equal("new row", ItemStatusOf(grid, 275, 1));
            app.Screenshot("64-kill-during-save-pending");

            var status = app.Find("TableStatus");
            var beforeSave = File.GetLastWriteTimeUtc(database);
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
                    () => AppSession.TextOf(status) == "Saving changes...",
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                "the save did not reach the engine");
            var hot = Stopwatch.StartNew();
            while (!JournalIsHot(journal) && hot.Elapsed < TimeSpan.FromSeconds(15))
            {
                Thread.Sleep(1);
            }

            Assert.True(JournalIsHot(journal), "the save did not make its rollback journal hot");
            var written = Stopwatch.StartNew();
            while (File.GetLastWriteTimeUtc(database) == beforeSave && written.Elapsed < AppSession.Wait)
            {
                Thread.Sleep(1);
            }

            Assert.True(File.GetLastWriteTimeUtc(database) != beforeSave, "the save wrote no page before the kill");
            Thread.Sleep(20);
            Assert.True(JournalIsHot(journal), "the save committed before the kill");
            app.Kill();
            Assert.True(JournalIsHot(journal), "the killed save left no hot journal to roll back");
        }

        AssertTheKilledSaveIsHeldAsUncertain(session, Renamed, Added);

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
            RunQuery(again, "SELECT COUNT(*) FROM padding WHERE length(body) = 4000;", "10000");
            RunQuery(again, "SELECT COUNT(*) FROM padding WHERE length(body) = 4001;", "0");
            RunQuery(again, "PRAGMA integrity_check;", "ok");
            Assert.False(File.Exists(journal), "the hot journal stayed after rollback");

            again.Click(
                again.FindByName("Artist", again.Find("ObjectTree")),
                () => again.TryFind("RecoveredEditsBar") is not null);
            var table = again.Find("ResultsGrid");

            // Discarding the uncertain save reads the rows as the killed writer left them: all old, none half written.
            again.Click(again.Find("DiscardChangesButton"), () => again.TryFind("PrimaryButton") is not null);
            again.PressDialogButton();
            Assert.Equal("AC/DC", again.WaitForCell(table, 0, 1, value => value == "AC/DC"));
            Assert.True(
                Retry.WhileFalse(
                    () => ItemStatusOf(table, 0, 1).Length == 0,
                    AppSession.Wait,
                    throwOnTimeout: false).Success);
            Assert.Equal(275, table.Patterns.Grid.Pattern.RowCount);
            Assert.False(again.Find("SaveChangesButton").IsEnabled);
            Assert.True(again.TryFind("RecoveredEditsBar") is null or { IsOffscreen: true });
            Assert.True(
                Retry.WhileFalse(() => !FileHolds(session, Renamed), AppSession.Wait, throwOnTimeout: false).Success,
                "the discarded edit stayed in the session file");
        }
    }

    private static readonly byte[] JournalMagic = [0xD9, 0xD5, 0x05, 0xF9];

    private static bool JournalIsHot(string journal)
    {
        try
        {
            using var stream = new FileStream(
                journal, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            var head = new byte[12];
            return stream.Read(head, 0, head.Length) == head.Length
                && head.AsSpan(0, JournalMagic.Length).SequenceEqual(JournalMagic)
                && BinaryPrimitives.ReadUInt32BigEndian(head.AsSpan(8, sizeof(uint))) != 0;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    private static void AssertTheKilledSaveIsHeldAsUncertain(string session, string renamed, string added)
    {
        using var document = JsonDocument.Parse(File.ReadAllText(session));
        var root = document.RootElement;
        var tabs = root.GetProperty("connections").EnumerateArray()
            .SelectMany(connection => connection.GetProperty("tabs").EnumerateArray())
            .Concat(root.GetProperty("tabWindows").EnumerateArray()
                .SelectMany(window => window.GetProperty("connection").GetProperty("tabs").EnumerateArray()));
        var tab = Assert.Single(tabs, tab =>
            tab.TryGetProperty("table", out var table) && table.GetString() == "Artist");
        var rows = tab.GetProperty("edits").GetProperty("rows").EnumerateArray().ToArray();
        Assert.Equal(2, rows.Length);
        var edited = Assert.Single(rows, row => row.TryGetProperty("key", out _));
        var addedRow = Assert.Single(rows, row => !row.TryGetProperty("key", out _));
        Assert.True(edited.GetProperty("uncertain").GetBoolean(), "the changed row is not marked uncertain");
        Assert.Equal("1", edited.GetProperty("key").GetProperty("ArtistId").GetProperty("text").GetString());
        Assert.Equal(renamed, edited.GetProperty("cells").GetProperty("Name").GetProperty("text").GetString());
        Assert.True(addedRow.GetProperty("uncertain").GetBoolean(), "the new row is not marked uncertain");
        Assert.Equal(added, addedRow.GetProperty("cells").GetProperty("Name").GetProperty("text").GetString());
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
