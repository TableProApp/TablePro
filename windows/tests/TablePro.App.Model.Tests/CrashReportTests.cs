using TablePro.App.Model;

namespace TablePro.App.Model.Tests;

public sealed class CrashReportTests : IDisposable
{
    private readonly string _folder = Directory.CreateTempSubdirectory("tablepro-crashes-").FullName;

    public void Dispose() => Directory.Delete(_folder, recursive: true);

    private string Report(string name)
    {
        var path = Path.Combine(_folder, name);
        File.WriteAllText(path, "a report");
        return path;
    }

    [Fact]
    public void ReportNamesSortByTime()
    {
        var earlier = new DateTimeOffset(2026, 9, 30, 23, 59, 59, TimeSpan.Zero);
        var later = new DateTimeOffset(2026, 10, 1, 7, 0, 0, TimeSpan.FromHours(7));

        Assert.Equal("crash-20260930T235959Z-42.txt", CrashReports.Name(earlier, 42));
        Assert.Equal("crash-20261001T000000Z-1.txt", CrashReports.Name(later, 1));
        Assert.True(string.CompareOrdinal(CrashReports.Name(earlier, 99_999), CrashReports.Name(later, 1)) < 0);
    }

    [Fact]
    public void AReportNamesTheBuildTheTimeAndTheException()
    {
        var time = new DateTimeOffset(2026, 12, 17, 8, 30, 0, TimeSpan.FromHours(7));
        // A Windows checkout can give the source, and so the template, CRLF line ends.
        var text = CrashReports.Text("1.2.3", "release", time, 42, new InvalidOperationException("a test crash"))
            .ReplaceLineEndings("\n");

        Assert.StartsWith("TablePro 1.2.3\nBuild: release\n", text, StringComparison.Ordinal);
        Assert.Contains("\nTime: 2026-12-17T01:30:00Z\nProcess: 42\n", text, StringComparison.Ordinal);
        Assert.Contains("System.InvalidOperationException: a test crash", text, StringComparison.Ordinal);
    }

    [Fact]
    public void ACrashAppendsToItsReport()
    {
        var name = CrashReports.Name(DateTimeOffset.UtcNow, 1);
        CrashReports.Append(Path.Combine(_folder, "new"), name, "first");
        CrashReports.Append(Path.Combine(_folder, "new"), name, "second");

        Assert.Equal("firstsecond", File.ReadAllText(Path.Combine(_folder, "new", name)));
    }

    [Fact]
    public void TheNewestReportIsAnnouncedOnce()
    {
        Report("crash-20261001T000000Z-1.txt");
        Report("crash-20261002T000000Z-2.txt");

        Assert.Equal(Path.Combine(_folder, "crash-20261002T000000Z-2.txt"), CrashReports.TakeUnannounced(_folder));
        Assert.Null(CrashReports.TakeUnannounced(_folder));

        Report("crash-20261003T000000Z-3.txt");
        Assert.Equal(Path.Combine(_folder, "crash-20261003T000000Z-3.txt"), CrashReports.TakeUnannounced(_folder));
    }

    [Fact]
    public void AReportOlderThanTheAnnouncedOneIsNotAnnounced()
    {
        Report("crash-20261002T000000Z-2.txt");
        File.WriteAllText(Path.Combine(_folder, CrashReports.Marker), "crash-20261002T000000Z-2.txt");
        Report("crash-20261001T000000Z-1.txt");

        Assert.Null(CrashReports.TakeUnannounced(_folder));
    }

    [Fact]
    public void NoReportIsNoAnnouncement()
    {
        Assert.Null(CrashReports.TakeUnannounced(Path.Combine(_folder, "missing")));
        Assert.Null(CrashReports.TakeUnannounced(_folder));
        Assert.False(File.Exists(Path.Combine(_folder, CrashReports.Marker)));
    }

    [Theory]
    [InlineData("crash-notes.txt")]
    [InlineData("crash-20261001T000000Z-.txt")]
    [InlineData("crash-20261001T000000-1.txt")]
    [InlineData("crash-20261001T000000Z-1.txt.bak")]
    [InlineData("crash-2026100xT000000Z-1.txt")]
    [InlineData("crash-99999999T999999Z-1.txt")]
    [InlineData("crash-20261301T000000Z-1.txt")]
    [InlineData("crash-20261001T000000Z-01.txt")]
    public void AnotherFileIsNeverOfferedOrPruned(string name)
    {
        var other = Report(name);
        var report = Report("crash-20261001T000000Z-1.txt");

        Assert.Equal(report, CrashReports.TakeUnannounced(_folder));
        Assert.Equal("crash-20261001T000000Z-1.txt", File.ReadAllText(Path.Combine(_folder, CrashReports.Marker)));

        for (var day = 2; day <= CrashReports.Kept + 1; day++)
        {
            Report($"crash-202610{day:00}T000000Z-1.txt");
        }

        CrashReports.Prune(_folder);
        Assert.True(File.Exists(other));
    }

    [Fact]
    public void PruneKeepsTheNewestReports()
    {
        for (var day = 1; day <= CrashReports.Kept + 3; day++)
        {
            Report($"crash-202610{day:00}T000000Z-1.txt");
        }

        CrashReports.Prune(_folder);

        var left = Directory.GetFiles(_folder, "crash-*.txt").Select(Path.GetFileName).Order(StringComparer.Ordinal).ToList();
        Assert.Equal(CrashReports.Kept, left.Count);
        Assert.Equal("crash-20261004T000000Z-1.txt", left[0]);
        Assert.Equal($"crash-202610{CrashReports.Kept + 3:00}T000000Z-1.txt", left[^1]);
        Assert.False(File.Exists(Path.Combine(_folder, CrashReports.Marker)));
    }

    [Fact]
    public void PruneLeavesAMissingOrSmallFolderAlone()
    {
        CrashReports.Prune(Path.Combine(_folder, "missing"));
        Report("crash-20261001T000000Z-1.txt");

        CrashReports.Prune(_folder);

        Assert.Single(Directory.GetFiles(_folder));
    }
}
