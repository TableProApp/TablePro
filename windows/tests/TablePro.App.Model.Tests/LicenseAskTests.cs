using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The rules are the core's (core 0099); these pin that the app reads and writes its settings through them.
public sealed class LicenseAskTests
{
    private static readonly DateOnly Today = new(2026, 11, 20);

    [Fact]
    public void EachLocalDayOfUseCountsOnce()
    {
        var first = LicenseAsk.RecordUse(new AppSettings(), Today);
        var again = LicenseAsk.RecordUse(first, Today);
        var next = LicenseAsk.RecordUse(again, Today.AddDays(1));

        Assert.Equal(1, first.UsageDays);
        Assert.Same(first, again);
        Assert.Equal(2, next.UsageDays);
        Assert.Equal(Today.AddDays(1), next.LastUsageDay);
    }

    [Fact]
    public void ACountWrittenByHandBelowZeroStartsAgainFromNothing()
    {
        var used = LicenseAsk.RecordUse(new AppSettings { UsageDays = -5, LastUsageDay = Today.AddDays(-1) }, Today);

        Assert.Equal(1, used.UsageDays);
    }

    [Fact]
    public void EachQueryThatFinishedCounts()
    {
        var once = LicenseAsk.RecordQuery(new AppSettings());

        Assert.Equal(1, once.CompletedQueries);
        Assert.Equal(2, LicenseAsk.RecordQuery(once).CompletedQueries);
    }

    [Fact]
    public void TheFirstAskWaitsForAWeekOfUseAndTenQueries()
    {
        Assert.False(LicenseAsk.IsDue(Used(6, queries: 10), hasPaid: false, Today));
        Assert.False(LicenseAsk.IsDue(Used(7, queries: 9), hasPaid: false, Today));
        Assert.True(LicenseAsk.IsDue(Used(7, queries: 10), hasPaid: false, Today));
    }

    [Fact]
    public void SomeoneWhoHasPaidIsNeverAsked()
    {
        Assert.False(LicenseAsk.IsDue(Used(300, queries: 300), hasPaid: true, Today));
    }

    [Fact]
    public void AnAskIsKeptWhereThePreviousReleaseReadsItToo()
    {
        var asked = LicenseAsk.Asked(Used(7, queries: 10), Today);

        Assert.Equal(Today, asked.LicenseAskDay);
        Assert.Equal<DateOnly>([Today], asked.LicenseAskDays);
        Assert.Equal(7, asked.UsageDaysAtLastAsk);
        Assert.False(LicenseAsk.IsDue(asked, hasPaid: false, Today));
    }

    [Fact]
    public void TheSecondAskComesTwoWeeksLaterAfterFiveMoreDaysOfUse()
    {
        var asked = LicenseAsk.Asked(Used(7, queries: 10), Today);

        Assert.False(LicenseAsk.IsDue(asked with { UsageDays = 12 }, hasPaid: false, Today.AddDays(13)));
        Assert.False(LicenseAsk.IsDue(asked with { UsageDays = 11 }, hasPaid: false, Today.AddDays(14)));
        Assert.True(LicenseAsk.IsDue(asked with { UsageDays = 12 }, hasPaid: false, Today.AddDays(14)));
    }

    [Fact]
    public void LaterAsksAreASeasonApartAndAtMostFourAYear()
    {
        var settings = Used(7, queries: 10);
        foreach (var day in new[] { 0, 14, 104, 194 })
        {
            settings = LicenseAsk.Asked(settings with { UsageDays = settings.UsageDays + 5 }, Today.AddDays(day));
        }

        Assert.Equal(Today.AddDays(194), settings.LicenseAskDay);
        Assert.Equal(4, settings.LicenseAskDays.Count);
        Assert.False(LicenseAsk.IsDue(settings, hasPaid: false, Today.AddDays(284)));
        Assert.True(LicenseAsk.IsDue(settings, hasPaid: false, Today.AddDays(366)));
    }

    [Fact]
    public void TheDayThePreviousReleaseAskedReadsAsTheFirstAsk()
    {
        var earlier = Used(40, queries: 0) with { LicenseAskDay = Today };

        Assert.Equal([Today], LicenseAsk.State(earlier).AskedDays);
        Assert.False(LicenseAsk.IsDue(earlier, hasPaid: false, Today.AddDays(13)));
        Assert.True(LicenseAsk.IsDue(earlier, hasPaid: false, Today.AddDays(14)));
        Assert.Equal<DateOnly>([Today, Today.AddDays(14)], LicenseAsk.Asked(earlier, Today.AddDays(14)).LicenseAskDays);
    }

    [Fact]
    public void AClockSetBackNeverAsksEarly()
    {
        var asked = LicenseAsk.Asked(Used(40, queries: 40), Today);

        Assert.False(LicenseAsk.IsDue(asked, hasPaid: false, Today.AddDays(-30)));
    }

    [Fact]
    public void ItWaitsOutTheLaunchAnyBusyViewAndThePersonStillTyping()
    {
        var wait = LicenseAsk.LaunchWait(null);
        var idle = Support.Timing.InputIdle;

        Assert.Equal(TimeSpan.FromMinutes(2), wait);
        Assert.Equal(TimeSpan.FromSeconds(2), idle);
        Assert.False(LicenseAsk.IsQuietMoment(wait - TimeSpan.FromSeconds(1), wait, idle, busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(wait, wait, idle - TimeSpan.FromSeconds(1), busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(wait, wait, idle, busy: true));
        Assert.True(LicenseAsk.IsQuietMoment(wait, wait, idle, busy: false));
    }

    [Fact]
    public void TheUiTestsShorterLaunchWaitStillLeavesTheInputToTheCore()
    {
        var idle = Support.Timing.InputIdle;

        Assert.True(LicenseAsk.IsQuietMoment(TimeSpan.Zero, TimeSpan.Zero, idle, busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(TimeSpan.Zero, TimeSpan.Zero, TimeSpan.Zero, busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(TimeSpan.FromSeconds(2), TimeSpan.FromSeconds(3), idle, busy: false));
    }

    [Fact]
    public void OnlyWholeSecondsShortenTheLaunchWait()
    {
        Assert.Equal(TimeSpan.Zero, LicenseAsk.LaunchWait("0"));
        Assert.Equal(TimeSpan.FromSeconds(3), LicenseAsk.LaunchWait("3"));
        Assert.Equal(Support.Timing.LaunchQuiet, LicenseAsk.LaunchWait(null));
        Assert.Equal(Support.Timing.LaunchQuiet, LicenseAsk.LaunchWait("-1"));
        Assert.Equal(Support.Timing.LaunchQuiet, LicenseAsk.LaunchWait("soon"));
    }

    [Fact]
    public void TheCountsAndTheAsksSurviveTheSettingsFile()
    {
        var path = Path.Combine(Directory.CreateTempSubdirectory().FullName, "settings.json");
        var store = new SettingsStore(path);

        store.Save(LicenseAsk.Asked(LicenseAsk.Asked(Used(8, queries: 12), Today.AddDays(-14)), Today));
        var read = store.Load();

        Assert.Equal(8, read.UsageDays);
        Assert.Equal(Today, read.LastUsageDay);
        Assert.Equal(12, read.CompletedQueries);
        Assert.Equal(Today, read.LicenseAskDay);
        Assert.Equal<DateOnly>([Today.AddDays(-14), Today], read.LicenseAskDays);
        Assert.Equal(8, read.UsageDaysAtLastAsk);
    }

    // The previous release wrote its answer beside the day; this one ignores it and drops it on the next save.
    [Fact]
    public void AnAnswerTheLastReleaseWroteIsIgnored()
    {
        var path = Path.Combine(Directory.CreateTempSubdirectory().FullName, "settings.json");
        File.WriteAllText(
            path,
            """
            {
              "theme": "Dark",
              "usageDays": 40,
              "lastUsageDay": "2026-11-20",
              "licenseAskDay": "2026-11-20",
              "licenseAskAnswer": "Personal"
            }
            """);
        var store = new SettingsStore(path);

        var read = store.Load();
        store.Save(read);

        Assert.Equal(AppTheme.Dark, read.Theme);
        Assert.Equal(40, read.UsageDays);
        Assert.Equal(Today, read.LicenseAskDay);
        Assert.Empty(read.LicenseAskDays);
        Assert.True(LicenseAsk.IsDue(read, hasPaid: false, Today.AddDays(14)));
        Assert.DoesNotContain("licenseAskAnswer", File.ReadAllText(path), StringComparison.Ordinal);
    }

    private static AppSettings Used(int days, int queries) =>
        new() { UsageDays = days, LastUsageDay = Today, CompletedQueries = queries };
}
