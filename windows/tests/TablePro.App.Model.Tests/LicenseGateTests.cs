using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class LicenseGateTests
{
    private const string Feature = PlanFeatures.SharedLinks;
    private static readonly DateTimeOffset Now = new(2026, 11, 20, 12, 0, 0, TimeSpan.Zero);

    [Fact]
    public void AnAvailableFeatureShowsNothing()
    {
        Assert.Null(LicenseGate.For(Feature, FeatureAccess.Available, SignedIn(features: [Feature])));
    }

    [Fact]
    public void SignedOutOffersSigningInOrBuying()
    {
        var notice = LicenseGate.For(Feature, FeatureAccess.SignedOut, AccountStatus.SignedOut);

        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.SignIn, LicenseAction.Purchase),
            notice);
    }

    [Fact]
    public void AnAccountWithoutTheFeatureIsOfferedToBuyALicense()
    {
        var notice = LicenseGate.For(Feature, FeatureAccess.NotIncluded, SignedIn());

        Assert.Equal(new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.Purchase), notice);
    }

    // E2E 0.89.0-beta.4: a Pro account read "Team Library needs a paid plan".
    [Fact]
    public void AGateCarriesThePlanTheCatalogNamesAndWhetherTheAccountHasPaid()
    {
        var pro = SignedIn() with { HasPaid = true };

        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.Purchase, Plan: "team", Paid: true),
            LicenseGate.For(PlanFeatures.TeamLibrary, FeatureAccess.NotIncluded, pro, "team"));
        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.Purchase, Paid: true),
            LicenseGate.For(PlanFeatures.TeamLibrary, FeatureAccess.NotIncluded, pro));
        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.SignIn, LicenseAction.Purchase, Plan: "team"),
            LicenseGate.For(PlanFeatures.TeamLibrary, FeatureAccess.SignedOut, AccountStatus.SignedOut, "team"));
    }

    [Fact]
    public void APlanHeldOnOtherDevicesPointsAtTheDevicesNotAtAPurchase()
    {
        var limited = SignedIn(problem: new EntitlementProblem.DeviceLimitReached([]));
        var expected = new LicenseNotice(LicenseNoticeKind.DeviceLimit, LicenseAction.OpenAccountSettings);

        Assert.Equal(expected, LicenseGate.For(Feature, FeatureAccess.DeviceLimitReached, limited));
        // A Free entitlement still current when the refresh met the limit says NotIncluded, as the macOS gate reads it.
        Assert.Equal(expected, LicenseGate.For(Feature, FeatureAccess.NotIncluded, limited));
    }

    [Fact]
    public void ALapsedEntitlementWithTheFeatureAsksForACheckNeverForAPurchase()
    {
        var expired = SignedIn(features: [Feature], problem: EntitlementProblem.Expired.Instance);

        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.Expired, LicenseAction.TryAgain),
            LicenseGate.For(Feature, FeatureAccess.Expired, expired));
    }

    [Fact]
    public void AnOfflineFilePastItsEndSendsToSettingsSinceNoRefreshReachesIt()
    {
        var offline = SignedIn(features: [Feature]) with { State = AccountState.Offline };

        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.OfflineFileExpired, LicenseAction.OpenAccountSettings),
            LicenseGate.For(Feature, FeatureAccess.Expired, offline));
    }

    [Fact]
    public void APlanThatCouldNotBeCheckedSaysWhyAndOffersTryAgain()
    {
        var failed = SignedIn(problem: new EntitlementProblem.RefreshFailed("account.unreachable"));
        var lapsedWithout = SignedIn(features: ["team_library"], problem: EntitlementProblem.Expired.Instance);

        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NotVerified, LicenseAction.TryAgain, Code: "account.unreachable"),
            LicenseGate.For(Feature, FeatureAccess.RefreshFailed, failed));
        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NotVerified, LicenseAction.TryAgain),
            LicenseGate.For(Feature, FeatureAccess.Expired, lapsedWithout));
    }

    [Fact]
    public void AnAccountThatDidNotOpenSendsToSettings()
    {
        Assert.Equal(
            new LicenseNotice(LicenseNoticeKind.NeedsPlan, LicenseAction.OpenAccountSettings),
            LicenseGate.For(Feature, null, AccountStatus.SignedOut));
    }

    [Fact]
    public void EveryPaidCodeOfTheMacAppIsListedOnceAndSettingsShowsOnlyWhatThisAppHas()
    {
        string[] mac =
        [
            "icloud_sync", "service_sync", "encrypted_export", "env_var_references", "linked_folders",
            "query_insights", "result_charts", "team_catalog", "team_library", "compare_sync", "data_rewind",
        ];

        Assert.Equal(
            mac.Append(PlanFeatures.SharedLinks).Order(StringComparer.Ordinal),
            PlanFeatures.All.Select(feature => feature.Code).Order(StringComparer.Ordinal));
        Assert.Equal(
            [PlanFeatures.ServiceSync, PlanFeatures.CompareSync, PlanFeatures.TeamLibrary, PlanFeatures.SharedLinks],
            PlanFeatures.OnWindows.Select(feature => feature.Code));
    }

    // The core names a gate from its feature code, so every app sends the same referrer.
    [Fact]
    public void AGateNamesThePricingReferrerEveryAppSends()
    {
        Assert.Equal("app-gate-compare-sync", SupportReferrer.Gate(PlanFeatures.CompareSync).Code);
        Assert.Equal("app-gate-service-sync", SupportReferrer.Gate(PlanFeatures.ServiceSync).Code);
        Assert.Equal("app-gate-icloud-sync", SupportReferrer.Gate(PlanFeatures.ICloudSync).Code);
    }

    private static AccountStatus SignedIn(IReadOnlyList<string>? features = null, EntitlementProblem? problem = null) =>
        new(
            AccountState.SignedIn,
            "acc_01",
            "ada@example.com",
            "Ada",
            features ?? [],
            [],
            Now.AddDays(14),
            problem,
            Remembered: true);
}
