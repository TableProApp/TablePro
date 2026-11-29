namespace TablePro.Interop.Tests;

// The core writes every purchase and support link, so the site counts each app's orders alike (core 0098).
public sealed class SupportTests
{
    [Fact]
    public void ThePricingPageTakesItsReferrerBeforeTheFragment()
    {
        Assert.Equal(
            new Uri("https://tablepro.app/?ref=app-ask#pricing"),
            Support.Page(SupportPage.Pricing, SupportReferrer.Ask));
        Assert.Equal(
            new Uri("https://tablepro.app/?ref=app-gate-service-sync#pricing"),
            Support.Page(SupportPage.Pricing, SupportReferrer.Gate("service_sync")));
    }

    [Fact]
    public void TheSponsorsPageNamesWhereTheClickCameFrom()
    {
        var sponsors = Support.Page(SupportPage.Sponsors, SupportReferrer.Support);

        Assert.Equal("github.com", sponsors.Host);
        Assert.Contains("metadata_campaign=app-support", sponsors.Query, StringComparison.Ordinal);
    }

    [Fact]
    public void EachPlaceKeepsTheCodeTheSiteAlreadyCounts()
    {
        Assert.Equal("app-settings", SupportReferrer.Settings.Code);
        Assert.Equal("app-share", SupportReferrer.Share.Code);
        Assert.Equal(new Uri("https://docs.tablepro.app/features/licensing"), Support.LicensingGuide);
    }

    [Fact]
    public void TheDaysCrossAsLocalCalendarDays()
    {
        var today = new DateOnly(2026, 12, 31);

        var used = Support.RecordUse(new UsageDays(29, today.AddDays(-1)), today);

        Assert.Equal(new UsageDays(30, today), used);
        Assert.True(Support.AskIsDue(used.Count, null, hasPaid: false, today));
        Assert.False(Support.AskIsDue(used.Count, today, hasPaid: false, today.AddDays(89)));
        Assert.True(Support.AskIsDue(used.Count, today, hasPaid: false, today.AddDays(90)));
        Assert.False(Support.AskIsDue(used.Count, null, hasPaid: true, today));
    }
}
