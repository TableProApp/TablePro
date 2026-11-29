using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamLibraryOwnersTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly TeamLibraryOwner Ada = new("https://api.tablepro.app", "acct-1");
    private static readonly TeamLibraryOwner Bea = new("https://api.tablepro.app", "acct-2");

    private readonly List<TeamLibraryOwner> _kept = [];
    private readonly List<IReadOnlyList<UnsentTeamEdit>> _discarded = [];
    private CoreError? _deleteFails;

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
        owners.Read(Ada, [Pending("Top users")]);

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
        owners.Read(Ada, [Pending("Top users")]);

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
        owners.Read(Ada, [Pending("Top users")]);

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
        owners.Read(Ada, [Pending("Top users")]);
        _deleteFails = SyncErrors.Of("sync.team_library.delete_failed");

        var failure = await owners.FollowAsync(Bea);

        Assert.Equal("sync.team_library.delete_failed", failure?.Code);
        Assert.Empty(_discarded);
    }

    [Fact]
    public async Task EditsReadForAnotherOwnerAreNotTheOnesNamed()
    {
        var owners = Owners();
        await owners.FollowAsync(Ada);
        owners.Read(Bea, [Pending("Not Ada's")]);

        await owners.FollowAsync(Bea);

        Assert.Empty(_discarded);
    }

    private static UnsentTeamEdit Pending(string name) =>
        new(Team, new TeamItemRef(TeamItemKind.Query, "Q-1"), name, false, UnsentTeamEditState.Pending, null);

    private TeamLibraryOwners Owners()
    {
        var owners = new TeamLibraryOwners(keep =>
        {
            _kept.Add(keep);
            return _deleteFails is { } error ? Task.FromException(new TableProException(error)) : Task.CompletedTask;
        });
        owners.Discarded += (_, edits) => _discarded.Add(edits);
        return owners;
    }
}
