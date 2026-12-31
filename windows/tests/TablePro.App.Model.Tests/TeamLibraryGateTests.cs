using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryGateTests
{
    private const string Feature = PlanFeatures.TeamLibrary;

    [Theory]
    [InlineData(FeatureAccess.Available, TeamLibraryAccess.Full)]
    [InlineData(FeatureAccess.NotIncluded, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.Expired, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.RefreshFailed, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.DeviceLimitReached, TeamLibraryAccess.Hidden)]
    public void AnEndedPlanLeavesTheLibraryToRead(FeatureAccess access, TeamLibraryAccess expected)
    {
        var gate = LicenseGate.For(Feature, access, AccountStatus.SignedOut);

        Assert.Equal(expected, TeamLibraryGate.Of("session-1", gate));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(null, gate));
    }
}
