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
        var later = new DateTimeOffset(2026, 10, 1, 0, 0, 0, TimeSpan.Zero);

        Assert.Equal("crash-20260930T235959Z-42.txt", CrashReports.Name(earlier, 42));
        Assert.True(string.CompareOrdinal(
            CrashReports.Name(earlier, 99_999),
            CrashReports.Name(later, 1)) < 0);
    }

    [Fact]
    public void TheNewestReportIsAnnouncedOnce()
    {
        Report("crash-20261001T000000Z-1.txt");
        Report("crash-20261002T000000Z-2.txt");

        Assert.Equal(
            Path.Combine(_folder, "crash-20261002T000000Z-2.txt"),
            CrashReports.TakeUnannounced(_folder));
        Assert.Null(CrashReports.TakeUnannounced(_folder));

        Report("crash-20261003T000000Z-3.txt");
        Assert.Equal(
            Path.Combine(_folder, "crash-20261003T000000Z-3.txt"),
            CrashReports.TakeUnannounced(_folder));
    }

    [Fact]
    public void NoReportIsNoAnnouncement()
    {
        Assert.Null(CrashReports.TakeUnannounced(Path.Combine(_folder, "missing")));
        Assert.Null(CrashReports.TakeUnannounced(_folder));
        Assert.Null(CrashReports.Newest(Path.Combine(_folder, "missing")));
    }

    [Fact]
    public void OnlyTheNewestReportsAreKept()
    {
        for (var day = 1; day <= CrashReports.Kept + 3; day++)
        {
            Report($"crash-202610{day:00}T000000Z-1.txt");
        }

        var newest = CrashReports.TakeUnannounced(_folder);

        Assert.Equal(Path.Combine(_folder, $"crash-202610{CrashReports.Kept + 3:00}T000000Z-1.txt"), newest);
        var left = Directory.GetFiles(_folder, "crash-*.txt");
        Assert.Equal(CrashReports.Kept, left.Length);
        Assert.DoesNotContain(Path.Combine(_folder, "crash-20261001T000000Z-1.txt"), left);
    }

    [Fact]
    public void OtherFilesAreNoReports()
    {
        File.WriteAllText(Path.Combine(_folder, "crash.log"), "a log");
        File.WriteAllText(Path.Combine(_folder, "notes.txt"), "notes");
        File.WriteAllText(Path.Combine(_folder, "crash-notes.md"), "notes");
        Report("crash-20261001T000000Z-1.txt");

        Assert.Equal(
            Path.Combine(_folder, "crash-20261001T000000Z-1.txt"),
            CrashReports.TakeUnannounced(_folder));
    }

    [Fact]
    public void AReportOlderThanTheAnnouncedOneIsNotAnnounced()
    {
        Report("crash-20261002T000000Z-2.txt");
        File.WriteAllText(Path.Combine(_folder, CrashReports.Announced), "crash-20261002T000000Z-2.txt");
        Report("crash-20261001T000000Z-1.txt");

        Assert.Null(CrashReports.TakeUnannounced(_folder));
    }

    [Fact]
    public void AReportIsAppendedToItsFile()
    {
        var name = CrashReports.Name(DateTimeOffset.UtcNow, 1);
        CrashReports.Write(_folder, name, "first");
        CrashReports.Write(_folder, name, "second");

        Assert.Equal("firstsecond", File.ReadAllText(Path.Combine(_folder, name)));
    }

    [Fact]
    public void WritesKeepOnlyTheNewestReports()
    {
        for (var day = 1; day <= CrashReports.Kept + 3; day++)
        {
            var name = CrashReports.Name(new DateTimeOffset(2026, 10, day, 0, 0, 0, TimeSpan.Zero), 1);
            CrashReports.Write(_folder, name, "report");
        }

        var files = Directory.GetFiles(_folder, "crash-*.txt");
        Assert.Equal(CrashReports.Kept, files.Length);
        Assert.DoesNotContain(Path.Combine(_folder, "crash-20261001T000000Z-1.txt"), files);
        Assert.Contains(Path.Combine(_folder, $"crash-202610{CrashReports.Kept + 3:00}T000000Z-1.txt"), files);
    }

    [Fact]
    public void NewestFindsTheLastReportWithoutMarkingIt()
    {
        Report("crash-20261001T000000Z-1.txt");
        Report("crash-20261002T000000Z-2.txt");

        Assert.Equal(Path.Combine(_folder, "crash-20261002T000000Z-2.txt"), CrashReports.Newest(_folder));
        Assert.False(File.Exists(Path.Combine(_folder, CrashReports.Announced)));
    }
}
