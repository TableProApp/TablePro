using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryOwnersTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly TeamLibraryOwner Ada = new("https://api.tablepro.app", "acct-1");
    private static readonly TeamLibraryOwner Bea = new("https://api.tablepro.app", "acct-2");
    private static readonly TeamLibraryOwner Cyd = new("https://api.tablepro.app", "acct-3");

    private readonly List<TeamLibraryOwner> _kept = [];
    private readonly List<IReadOnlyList<UnsentTeamEdit>> _discarded = [];
    private CoreError? _deleteFails;
    private Task? _nextDelete;

    [Fact]
    public async Task TheFirstSignInDeletesWhatEveryOtherAccountLeftAndNamesNothing()
    {
        var owners = Owners();

        var failure = await owners.FollowAsync(Ada);

        Assert.Null(failure);
        Assert.Equal([Ada], _kept);
        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task TheSameAccountSigningInAgainKeepsItsEditsAndDeletesNothingNew()
    {
        var owners = Owners();
        await owners.FollowAsync(Ada);
        owners.Read([Pending("Top users")]);

        await owners.FollowAsync(null);
        await owners.FollowAsync(Ada);

        Assert.Equal([Ada], _kept);
        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task AnotherAccountAfterAnInvoluntarySignOutDeletesTheLastOnesDataAndNamesItsEdits()
    {
        var owners = Owners();
        await owners.FollowAsync(Ada);
        owners.Read([Pending("Top users")]);

        await owners.FollowAsync(null);
        await owners.FollowAsync(Bea);

        Assert.Equal([Ada, Bea], _kept);
        Assert.Equal("Top users", Assert.Single(Assert.Single(_discarded)).Name);
    }

    [Fact]
    public async Task ASignOutThatDeletedItsOwnDataLeavesNothingToNameLater()
    {
        var owners = Owners();
        await owners.FollowAsync(Ada);
        owners.Read([Pending("Top users")]);

        owners.Deleted(Ada);
        await owners.FollowAsync(Bea);

        Assert.Equal([Ada, Bea], _kept);
        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task AFailedDeleteSaysWhyAndNamesNothing()
    {
        var owners = Owners();
        await owners.FollowAsync(Ada);
        owners.Read([Pending("Top users")]);
        _deleteFails = SyncErrors.Of("sync.team_library.delete_failed");

        var failure = await owners.FollowAsync(Bea);

        Assert.Equal("sync.team_library.delete_failed", failure?.Code);
        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task EditsReadBeforeAnyAccountWasAdoptedAreNotNamed()
    {
        var owners = Owners();
        owners.Read([Pending("Before any sign-in")]);
        await owners.FollowAsync(Ada);

        await owners.FollowAsync(Bea);

        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task ACleanupWaitsForTheOneBeforeItToEnd()
    {
        var slow = new TaskCompletionSource();
        _nextDelete = slow.Task;
        var owners = Owners();
        var first = owners.FollowAsync(Ada);

        var second = owners.FollowAsync(Bea);
        var startedMeanwhile = _kept.Count;
        slow.SetResult();
        await Task.WhenAll(first, second);

        Assert.Equal(1, startedMeanwhile);
        Assert.Equal([Ada, Bea], _kept);
        Assert.True(owners.SettledAsync().IsCompleted);
    }

    [Fact]
    public async Task AQueuedCleanupForAnAccountReplacedBeforeItRanIsSkippedAndTheNextNamesItsEdits()
    {
        var slow = new TaskCompletionSource();
        _nextDelete = slow.Task;
        var owners = Owners();
        var toAda = owners.FollowAsync(Ada);
        owners.Read([Pending("Top users")]);
        await owners.FollowAsync(null);

        var toBea = owners.FollowAsync(Bea);
        var toCyd = owners.FollowAsync(Cyd);
        var settled = owners.SettledAsync();
        var waited = !settled.IsCompleted;
        slow.SetResult();
        await Task.WhenAll(toAda, toBea, toCyd, settled);

        Assert.True(waited);
        Assert.Equal([Ada, Cyd], _kept);
        Assert.Equal("Top users", Assert.Single(Assert.Single(_discarded)).Name);
    }

    [Fact]
    public async Task AWaitThatBeganBeforeAnotherCleanupWasQueuedWaitsForItToo()
    {
        var first = new TaskCompletionSource();
        var second = new TaskCompletionSource();
        _nextDelete = first.Task;
        var owners = Owners();
        _ = owners.FollowAsync(Ada);
        var settled = owners.SettledAsync();
        _nextDelete = second.Task;
        _ = owners.FollowAsync(Bea);

        first.SetResult();
        var afterFirst = settled.IsCompleted;
        second.SetResult();
        await settled;

        Assert.False(afterFirst);
        Assert.Equal([Ada, Bea], _kept);
    }

    private static UnsentTeamEdit Pending(string name) =>
        new(Team, new TeamItemRef(TeamItemKind.Query, "Q-1"), name, false, UnsentTeamEditState.Pending, null);

    private TeamLibraryOwners Owners()
    {
        var owners = new TeamLibraryOwners(async keep =>
        {
            _kept.Add(keep);
            if (_nextDelete is { } held)
            {
                _nextDelete = null;
                await held;
            }

            if (_deleteFails is { } error)
            {
                throw new TableProException(error);
            }
        });
        owners.Discarded += (_, edits) => _discarded.Add(edits);
        return owners;
    }
}
