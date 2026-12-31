using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryGateTests
{
    private static readonly DateTimeOffset PlanEnded = new(2027, 1, 1, 0, 0, 0, TimeSpan.Zero);
    private static readonly EntitlementProblem Unreachable =
        new EntitlementProblem.RefreshFailed("account.unreachable");

    private static AccountStatus Answered(DateTimeOffset at, EntitlementProblem? problem = null) =>
        AccountStatus.SignedOut with
        {
            State = AccountState.SignedIn,
            SessionId = "session-1",
            EntitlementExpiresAt = at.AddDays(14),
            Problem = problem,
        };

    [Fact]
    public void AnEndedPlanShowsTheLibraryToReadForAsLongAsTheLastAnswerHolds()
    {
        var offline = Answered(PlanEnded, Unreachable);
        var day13 = PlanEnded.AddDays(13);
        var day15 = PlanEnded.AddDays(15);

        Assert.Equal(TeamLibraryAccess.ReadOnly, TeamLibraryGate.Of(offline, FeatureAccess.NotIncluded, day13));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(offline, FeatureAccess.NotIncluded, day15));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(offline, FeatureAccess.RefreshFailed, day15));
        // A start on day 15 reads the kept answer as run out.
        Assert.Equal(
            TeamLibraryAccess.Hidden,
            TeamLibraryGate.Of(Answered(PlanEnded, EntitlementProblem.Expired.Instance), FeatureAccess.Expired, day15));

        Assert.Equal(TeamLibraryAccess.ReadOnly, TeamLibraryGate.Of(Answered(day15), FeatureAccess.NotIncluded, day15));
    }

    [Fact]
    public void APlanWithTheLibraryShowsItUntilTheLastAnswerRunsOut()
    {
        var offline = Answered(PlanEnded, Unreachable);
        var day13 = PlanEnded.AddDays(13);
        var day15 = PlanEnded.AddDays(15);

        Assert.Equal(TeamLibraryAccess.Full, TeamLibraryGate.Of(offline, FeatureAccess.Available, day13));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(offline, FeatureAccess.RefreshFailed, day15));
    }

    [Theory]
    [InlineData(FeatureAccess.DeviceLimitReached)]
    [InlineData(FeatureAccess.NotIncluded)]
    public void OverTheDeviceLimitNothingShows(FeatureAccess access) => Assert.Equal(
        TeamLibraryAccess.Hidden,
        TeamLibraryGate.Of(Answered(PlanEnded, new EntitlementProblem.DeviceLimitReached([])), access, PlanEnded));

    [Fact]
    public void WithoutASignInOrAnAnswerNothingShows()
    {
        Assert.Equal(
            TeamLibraryAccess.Hidden,
            TeamLibraryGate.Of(AccountStatus.SignedOut, FeatureAccess.SignedOut, PlanEnded));
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(Answered(PlanEnded), null, PlanEnded));

        var unanswered = Answered(PlanEnded) with { EntitlementExpiresAt = null };
        Assert.Equal(TeamLibraryAccess.Hidden, TeamLibraryGate.Of(unanswered, FeatureAccess.NotIncluded, PlanEnded));
    }
}
