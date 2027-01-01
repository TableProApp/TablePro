using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryGateTests
{
    private static readonly DateTimeOffset Answered = new(2027, 1, 1, 0, 0, 0, TimeSpan.Zero);
    private static readonly DateTimeOffset StandsUntil = Answered.AddDays(14);

    private static AccountStatus SignedIn(EntitlementProblem? problem = null) => AccountStatus.SignedOut with
    {
        State = AccountState.SignedIn,
        SessionId = "session-1",
        Problem = problem,
    };

    [Theory]
    // The server said the plan ended.
    [InlineData(FeatureAccess.NotIncluded, 13, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.NotIncluded, 15, TeamLibraryAccess.Hidden)]
    // The plan ended after the last answer, with the computer offline.
    [InlineData(FeatureAccess.Expired, 5, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.RefreshFailed, 5, TeamLibraryAccess.ReadOnly)]
    [InlineData(FeatureAccess.Expired, 15, TeamLibraryAccess.Hidden)]
    [InlineData(FeatureAccess.RefreshFailed, 15, TeamLibraryAccess.Hidden)]
    // The plan has the library.
    [InlineData(FeatureAccess.Available, 13, TeamLibraryAccess.Full)]
    public void TheLibraryShowsForAsLongAsTheLastAnswerStands(FeatureAccess access, int day, TeamLibraryAccess expected) =>
        Assert.Equal(expected, TeamLibraryGate.Of(SignedIn(), access, StandsUntil, Answered.AddDays(day)));

    [Fact]
    public void BackOnlineAnEndedPlanShowsTheLibraryAgain()
    {
        var day15 = Answered.AddDays(15);

        Assert.Equal(
            TeamLibraryAccess.ReadOnly,
            TeamLibraryGate.Of(SignedIn(), FeatureAccess.NotIncluded, day15.AddDays(14), day15));
    }

    [Theory]
    [InlineData(FeatureAccess.DeviceLimitReached)]
    [InlineData(FeatureAccess.NotIncluded)]
    public void OverTheDeviceLimitNothingShows(FeatureAccess access) => Assert.Equal(
        TeamLibraryAccess.Hidden,
        TeamLibraryGate.Of(SignedIn(new EntitlementProblem.DeviceLimitReached([])), access, StandsUntil, Answered));

    [Fact]
    public void WithoutASignInOrAnAnswerNothingShows()
    {
        Assert.Equal(
            TeamLibraryAccess.Hidden,
            TeamLibraryGate.Of(AccountStatus.SignedOut, FeatureAccess.SignedOut, StandsUntil, Answered));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(SignedIn(), null, StandsUntil, Answered));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(SignedIn(), FeatureAccess.NotIncluded, null, Answered));
    }
}
