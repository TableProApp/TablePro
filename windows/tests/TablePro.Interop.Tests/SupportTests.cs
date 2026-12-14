namespace TablePro.Interop.Tests;

// The core writes every purchase and support link, so the site counts each app's orders alike (core 0099).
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
    public void WithoutAnAccountBuyingOpensThePricingPage()
    {
        Assert.Equal(
            new SupportPurchase(PurchasePage.Pricing, new Uri("https://tablepro.app/?ref=app-settings#pricing")),
            Support.SignedOutPurchase(SupportReferrer.Settings));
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
        Assert.Equal("app-welcome", SupportReferrer.Welcome.Code);
        Assert.Equal("app-sidebar", SupportReferrer.Sidebar.Code);
        Assert.Equal(new Uri("https://docs.tablepro.app/features/licensing"), Support.LicensingGuide);
    }

    [Fact]
    public void TheStateCrossesWholeWithItsLocalCalendarDays()
    {
        var today = new DateOnly(2026, 12, 31);
        var state = new SupportAskState(6, today.AddDays(-1), 9, [], 0);

        var ready = Support.RecordedQuery(Support.RecordedUse(state, today));
        var asked = Support.RecordedAsk(ready, today);

        Assert.Equal((7, today, 10), (ready.UsageDays, ready.LastUsageDay, ready.CompletedQueries));
        Assert.True(Support.AskIsDue(ready, hasPaid: false, today));
        Assert.False(Support.AskIsDue(ready, hasPaid: true, today));
        Assert.Equal([today], asked.AskedDays);
        Assert.Equal(7, asked.UsageDaysAtLastAsk);
        Assert.False(Support.AskIsDue(asked, hasPaid: false, today.AddDays(13)));
    }

    // The core keeps the last four asks, which is all its yearly cap reads.
    [Fact]
    public void OnlyTheAsksTheYearlyCapReadsAreKept()
    {
        var state = new SupportAskState(7, null, 10, [], 0);
        var start = new DateOnly(2026, 1, 1);
        for (var ask = 0; ask < 6; ask++)
        {
            state = Support.RecordedAsk(state, start.AddDays(ask * 100));
        }

        Assert.Equal([start.AddDays(200), start.AddDays(300), start.AddDays(400), start.AddDays(500)], state.AskedDays);
    }

    [Fact]
    public void TheMomentWaitsForTheLaunchAndThePause()
    {
        var timing = Support.Timing;

        Assert.Equal(new SupportAskTiming(TimeSpan.FromMinutes(2), TimeSpan.FromSeconds(2)), timing);
        Assert.True(Support.IsQuietMoment(timing.LaunchQuiet, timing.InputIdle, busy: false));
        Assert.False(Support.IsQuietMoment(timing.LaunchQuiet, TimeSpan.FromSeconds(1), busy: false));
        Assert.False(Support.IsQuietMoment(TimeSpan.FromSeconds(-1), timing.InputIdle, busy: false));
    }
}
