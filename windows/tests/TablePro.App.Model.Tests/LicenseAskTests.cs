using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The rules are the core's (core 0098); these pin that the app reads and writes its settings through them.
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
    public void TheThirtiethDayOfUseOpensIt()
    {
        Assert.False(LicenseAsk.IsDue(Used(29), hasPaid: false, Today));
        Assert.True(LicenseAsk.IsDue(Used(30), hasPaid: false, Today));
        Assert.True(LicenseAsk.IsDue(Used(400), hasPaid: false, Today));
    }

    [Fact]
    public void SomeoneWhoHasPaidIsNeverAsked()
    {
        Assert.False(LicenseAsk.IsDue(Used(300), hasPaid: true, Today));
    }

    [Fact]
    public void EachAskWaitsNinetyDays()
    {
        var asked = LicenseAsk.Asked(Used(40), Today);

        Assert.Equal(Today, asked.LicenseAskDay);
        Assert.False(LicenseAsk.IsDue(asked, hasPaid: false, Today.AddDays(89)));
        Assert.True(LicenseAsk.IsDue(asked, hasPaid: false, Today.AddDays(90)));
    }

    [Fact]
    public void AClockSetBackNeverAsksEarly()
    {
        var asked = LicenseAsk.Asked(Used(40), Today);

        Assert.False(LicenseAsk.IsDue(asked, hasPaid: false, Today.AddDays(-30)));
    }

    [Fact]
    public void ItWaitsOutTheLaunchAndAnyBusyWindow()
    {
        var minute = TimeSpan.FromMinutes(1);
        var wait = LicenseAsk.QuietPeriod(null);

        Assert.Equal(5 * minute, wait);
        Assert.False(LicenseAsk.IsQuietMoment(4 * minute, wait, busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(5 * minute, wait, busy: true));
        Assert.True(LicenseAsk.IsQuietMoment(5 * minute, wait, busy: false));
    }

    [Fact]
    public void AShorterWaitForTheUiTestsStillLetsTheCoreDecide()
    {
        var wait = TimeSpan.FromSeconds(3);

        Assert.False(LicenseAsk.IsQuietMoment(TimeSpan.FromSeconds(2), wait, busy: false));
        Assert.True(LicenseAsk.IsQuietMoment(TimeSpan.FromSeconds(3), wait, busy: false));
        Assert.False(LicenseAsk.IsQuietMoment(TimeSpan.FromSeconds(3), wait, busy: true));
        Assert.True(LicenseAsk.IsQuietMoment(TimeSpan.Zero, TimeSpan.Zero, busy: false));
    }

    [Fact]
    public void OnlyWholeSecondsShortenTheQuietPeriod()
    {
        Assert.Equal(TimeSpan.Zero, LicenseAsk.QuietPeriod("0"));
        Assert.Equal(TimeSpan.FromSeconds(3), LicenseAsk.QuietPeriod("3"));
        Assert.Equal(Support.QuietPeriod, LicenseAsk.QuietPeriod(null));
        Assert.Equal(Support.QuietPeriod, LicenseAsk.QuietPeriod("-1"));
        Assert.Equal(Support.QuietPeriod, LicenseAsk.QuietPeriod("soon"));
    }

    [Fact]
    public void TheCountAndTheAskSurviveTheSettingsFile()
    {
        var path = Path.Combine(Directory.CreateTempSubdirectory().FullName, "settings.json");
        var store = new SettingsStore(path);

        store.Save(LicenseAsk.Asked(Used(31), Today));
        var read = store.Load();

        Assert.Equal(31, read.UsageDays);
        Assert.Equal(Today, read.LastUsageDay);
        Assert.Equal(Today, read.LicenseAskDay);
    }

    // The previous release wrote its answer beside the day; this one reads the file and asks again after 90 days.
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
        Assert.True(LicenseAsk.IsDue(read, hasPaid: false, Today.AddDays(90)));
        Assert.DoesNotContain("licenseAskAnswer", File.ReadAllText(path), StringComparison.Ordinal);
    }

    private static AppSettings Used(int days) => new() { UsageDays = days, LastUsageDay = Today };
}
