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
    private const string Added = "Inserted before the kill";

    // Renaming an artist rewrites 10,000 pages, more than SQLite's page cache holds, so the save spills to the database
    // file under a hot rollback journal; the recursive count then holds the transaction open for the kill. It fires only
    // once the new row is in, so a save that ran the update first commits fast and the test fails.
    private const string SlowSaveSetup =
        "CREATE TABLE padding (id INTEGER PRIMARY KEY, body BLOB); "
        + "INSERT INTO padding (body) SELECT zeroblob(4000) FROM "
        + "(WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 10000) "
        + "SELECT n FROM numbers); "
        + "CREATE TRIGGER pad_artist_rename AFTER UPDATE OF Name ON Artist "
        + "WHEN EXISTS (SELECT 1 FROM Artist WHERE Name = '" + Added + "') "
        + "BEGIN UPDATE padding SET body = zeroblob(4001); "
        + "SELECT COUNT(*) FROM (WITH RECURSIVE slowdown(n) AS "
        + "(SELECT 1 UNION ALL SELECT n + 1 FROM slowdown WHERE n < 20000000) "
        + "SELECT n FROM slowdown); END;";

    private static readonly byte[] JournalMagic = [0xD9, 0xD5, 0x05, 0xF9];

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASaveKilledWhileItsJournalIsHotRollsBackAndRecoversTheEdits(string theme)
    {
        const string Renamed = "AC/DC (killed during save)";
        var folder = AppSession.NewDataFolder(theme);
        var session = Path.Combine(folder, "session.json");
        var database = Path.Combine(folder, "Samples", "Chinook.sqlite");
        var journal = database + "-journal";

        using (var app = AppSession.Relaunch(folder, theme))
        {
            app.OpenSampleFromHelp();
            app.TypeInto("Query 1", "PRAGMA journal_mode;");
            app.Chord(() => CellShows(app, "delete"), VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
            app.TypeInto("Query 1", SlowSaveSetup);
            app.Chord(
                () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("3 statements ran", StringComparison.Ordinal),
                VirtualKeyShort.CONTROL,
                VirtualKeyShort.RETURN);

            app.Click(app.FindByName("Artist", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
            AppSession.WaitForText(app.Find("TableStatus"), value => value.StartsWith("Rows: 275", StringComparison.Ordinal));
            var grid = app.Find("ResultsGrid");

            // The core saves rows in the order of their last edit, so the insert runs before the slow update and the
            // kill has to roll back a statement that already ran.
            app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.CONTROL, VirtualKeyShort.SHIFT, VirtualKeyShort.KEY_N);
            Keyboard.Type(Added);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal(Added, app.WaitForCell(grid, 275, 1, value => value == Added));

            // The new row scrolled the grid to its end, and the scroll back lags the grid's own count of what shows.
            app.Chord(() => InView(grid, CellOf(grid, 0, 1)), VirtualKeyShort.CONTROL, VirtualKeyShort.HOME);
            app.Click(CellOf(grid, 0, 1));
            app.Chord(() => GridEditor(grid) is not null, VirtualKeyShort.F2);
            Keyboard.Type(Renamed);
            app.Chord(() => GridEditor(grid) is null, VirtualKeyShort.RETURN);
            Assert.Equal("edited", ItemStatusOf(grid, 0, 1));
            Assert.Equal("new row", ItemStatusOf(grid, 275, 1));
            app.Screenshot("64-kill-during-save-pending");

            var before = ReadShared(database);
            var status = app.Find("TableStatus");
            Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_S);
            Assert.True(
                Retry.WhileFalse(
                    () => app.TryFind("SaveReviewStatements") is not null || AppSession.TextOf(status) == "Saving changes...",
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                "the save did not start");
            if (app.TryFind("SaveReviewStatements") is not null)
            {
                app.PressDialogButton();
            }

            // File times can lag behind writes through a handle that stays open, so the pages themselves are compared.
            Assert.True(
                Poll(() => JournalIsHot(journal) && DatabaseDiffers(database, before), TimeSpan.FromSeconds(30)),
                "the save wrote no page under a hot journal");
            Assert.True(JournalIsHot(journal), "the save committed before the kill");
            app.Kill();
            Assert.True(JournalIsHot(journal), "the kill left no hot journal to roll back");
        }

        var rows = ArtistEditRows(session) ?? throw new InvalidOperationException("the session file holds no Artist tab");
        Assert.Equal(2, rows.Length);
        var edited = Assert.Single(rows, row => row.TryGetProperty("key", out _));
        var added = Assert.Single(rows, row => !row.TryGetProperty("key", out _));
        Assert.Equal("1", edited.GetProperty("key").GetProperty("ArtistId").GetProperty("text").GetString());
        Assert.Equal(Renamed, edited.GetProperty("cells").GetProperty("Name").GetProperty("text").GetString());
        Assert.True(edited.GetProperty("uncertain").GetBoolean(), "the changed row is not marked uncertain");
        Assert.Equal(Added, added.GetProperty("cells").GetProperty("Name").GetProperty("text").GetString());
        Assert.True(added.GetProperty("uncertain").GetBoolean(), "the new row is not marked uncertain");

        using (var again = AppSession.Relaunch(folder, theme))
        {
            var grid = again.Find("ResultsGrid");
            Assert.Equal(Renamed, again.WaitForCell(grid, 0, 1, value => value == Renamed));
            Assert.Equal(Added, again.WaitForCell(grid, 275, 1, value => value == Added));
            Assert.Equal("edited", ItemStatusOf(grid, 0, 1));
            Assert.Equal("new row", ItemStatusOf(grid, 275, 1));
            Assert.NotNull(again.TryFind("RecoveredEditsBar"));
            Assert.False(FileMenuItemEnabled(again, "MenuSaveChanges"));
            again.Screenshot("65-kill-during-save-recovered");

            // A query tab reads the table itself, not the edits laid over it.
            again.Chord(
                () => again.Find("Tabs").FindFirstDescendant(condition => condition.ByName("Query 2")) is not null,
                VirtualKeyShort.CONTROL,
                VirtualKeyShort.KEY_T);
            RunQuery(again, "SELECT Name FROM Artist WHERE ArtistId = 1;", "AC/DC");
            RunQuery(again, $"SELECT COUNT(*) FROM Artist WHERE Name = '{Added}';", "0");
            RunQuery(again, "SELECT COUNT(*) FROM padding WHERE length(body) = 4000;", "10000");
            RunQuery(again, "PRAGMA integrity_check;", "ok");
            Assert.False(File.Exists(journal), "the journal stayed after the rollback");

            again.Click(again.FindByName("Artist", again.Find("ObjectTree")), () => again.TryFind("RecoveredEditsBar") is not null);
            var table = again.Find("ResultsGrid");
            again.Click(again.Find("FileMenu"), () => again.TryFind("MenuDiscardChanges") is { IsEnabled: true });
            again.Click(again.Find("MenuDiscardChanges"), () => again.TryFind("PrimaryButton") is not null);
            again.PressDialogButton();
            Assert.Equal("AC/DC", again.WaitForCell(table, 0, 1, value => value == "AC/DC"));
            Assert.True(Retry.WhileFalse(() => ItemStatusOf(table, 0, 1).Length == 0, AppSession.Wait, throwOnTimeout: false).Success);
            Assert.Equal(275, table.Patterns.Grid.Pattern.RowCount);
            Assert.False(FileMenuItemEnabled(again, "MenuSaveChanges"));
            Assert.True(again.TryFind("RecoveredEditsBar") is null or { IsOffscreen: true });
            Assert.True(
                Retry.WhileFalse(() => ArtistEditRows(session) is { Length: 0 }, AppSession.Wait, throwOnTimeout: false).Success,
                "the session file still holds edits for Artist after Discard");
        }
    }

    // A narrow command bar moves Save and Discard into its overflow first; the File menu always holds them.
    private static bool FileMenuItemEnabled(AppSession app, string automationId)
    {
        app.Click(app.Find("FileMenu"), () => app.TryFind(automationId) is not null);
        var enabled = app.Find(automationId).IsEnabled;
        app.Chord(() => app.TryFind(automationId) is null, VirtualKeyShort.ESCAPE);
        return enabled;
    }

    private static bool InView(AutomationElement grid, AutomationElement cell)
    {
        var bounds = cell.BoundingRectangle;
        return !bounds.IsEmpty && grid.BoundingRectangle.Contains(bounds.X + (bounds.Width / 2), bounds.Y + (bounds.Height / 2));
    }

    private static bool Poll(Func<bool> condition, TimeSpan timeout)
    {
        var waited = Stopwatch.StartNew();
        while (!condition())
        {
            if (waited.Elapsed > timeout)
            {
                return false;
            }

            Thread.Sleep(1);
        }

        return true;
    }

    // Hot: SQLite's magic and a non-zero page count, which it writes before the first page reaches the database file.
    private static bool JournalIsHot(string journal)
    {
        try
        {
            using var stream = new FileStream(journal, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            Span<byte> head = stackalloc byte[12];
            return stream.ReadAtLeast(head, head.Length, throwOnEndOfStream: false) == head.Length
                && head[..JournalMagic.Length].SequenceEqual(JournalMagic)
                && BinaryPrimitives.ReadUInt32BigEndian(head[8..]) != 0;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    // SQLite holds the file open for writing, so a plain File.ReadAllBytes would be refused.
    private static byte[] ReadShared(string path)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        using var copy = new MemoryStream();
        stream.CopyTo(copy);
        return copy.ToArray();
    }

    private static bool DatabaseDiffers(string database, byte[] before)
    {
        try
        {
            using var stream = new FileStream(database, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            var chunk = new byte[1 << 16];
            var offset = 0;
            int read;
            while ((read = stream.Read(chunk)) > 0)
            {
                if (offset + read > before.Length || !chunk.AsSpan(0, read).SequenceEqual(before.AsSpan(offset, read)))
                {
                    return true;
                }

                offset += read;
            }

            return offset != before.Length;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    // The Artist tab's saved edit rows, empty once none are left, or null while the file cannot be read whole.
    private static JsonElement[]? ArtistEditRows(string session)
    {
        try
        {
            using var document = JsonDocument.Parse(File.ReadAllText(session));
            var root = document.RootElement;
            var tabs = root.GetProperty("connections").EnumerateArray()
                .SelectMany(connection => connection.GetProperty("tabs").EnumerateArray())
                .Concat(root.TryGetProperty("tabWindows", out var windows)
                    ? windows.EnumerateArray().SelectMany(window => window.GetProperty("connection").GetProperty("tabs").EnumerateArray())
                    : []);
            var artist = tabs.Where(tab => tab.TryGetProperty("table", out var table) && table.GetString() == "Artist").ToArray();
            if (artist.Length != 1)
            {
                return null;
            }

            return artist[0].TryGetProperty("edits", out var edits) && edits.TryGetProperty("rows", out var rows)
                ? [.. rows.EnumerateArray().Select(row => row.Clone())]
                : [];
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException
            or KeyNotFoundException or InvalidOperationException)
        {
            return null;
        }
    }

    private static bool CellShows(AppSession app, string expected) =>
        AppSession.Holds(() => app.TryFind("ResultsGrid")?.Patterns.Grid.Pattern.GetItem(0, 0)?.Name == expected);

    private static void RunQuery(AppSession app, string sql, string expected)
    {
        app.TypeInto("Query 2", sql);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.RETURN);
        Assert.Equal(expected, app.WaitForCell(app.Find("ResultsGrid"), 0, 0, value => value == expected));

        // The cell shows before the run lets go of the tab, and a run that is still going ignores the next Ctrl+Enter.
        Assert.True(Retry.WhileTrue(() => app.Find("StopButton").IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
    }
}
