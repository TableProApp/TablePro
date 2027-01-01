using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// Changes that never went out to a vault this account lost.
public sealed class KeptTeamEditsTests
{
    private readonly FakeTeamCalls _calls = new();

    private static TeamLibraryTeam Reached(string id, string? vaultOf = null, string? vault = null) =>
        new(id, "Acme", TeamRole.Editor, true, [], VaultOf: vaultOf, VaultName: vault);

    private static UnsentTeamEdit Edit(
        string item,
        TeamItemKind kind = TeamItemKind.Query,
        bool deletion = false,
        string? code = "sync.team_library.unknown_team") => new(
        Shop,
        new TeamItemRef(kind, item),
        item,
        deletion,
        code is null ? UnsentTeamEditState.Pending : UnsentTeamEditState.Refused,
        code);

    private async Task<TeamLibraryModel> LostAsync(params UnsentTeamEdit[] edits)
    {
        _calls.Teams = [Reached(Team), Reached(Shop, Team, "Shop")];
        var library = new TeamLibraryModel(() => Task.FromResult<ITeamCalls>(_calls), () => "session-1");
        await library.RefreshAsync();
        _calls.Teams = [Reached(Team)];
        _calls.Unsent.AddRange(edits);
        await library.RefreshAsync();
        return library;
    }

    [Fact]
    public async Task EditsOfALostVaultKeepItsName()
    {
        var library = await LostAsync(Edit("a"), Edit("b", code: null));

        var kept = Assert.Single(library.Kept);
        Assert.Equal((Shop, "Shop", 2), (kept.Scope, kept.Name, kept.Edits.Count));
    }

    [Fact]
    public async Task TheLastTeamGoneLeavesAWayToItsEdits()
    {
        var library = await LostAsync(Edit("a"));
        _calls.Teams = [];
        await library.RefreshAsync();
        Assert.Empty(library.Teams);
        Assert.True(library.NeedsTeamKeysPage);
        Assert.False(library.EditsWait);

        _calls.Unsent.Clear();
        await library.RefreshAsync();

        Assert.False(library.NeedsTeamKeysPage);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("sync.team_library.unknown_team")]
    public async Task AVaultLeftOnceThePlanEndedIsHiddenAndItsEditStays(string? code)
    {
        _calls.Teams = [Reached(Team), Reached(Shop, Team, "Shop") with { Role = null, CanWrite = false }];
        _calls.Unsent.Add(Edit("a", code: code));
        var library = new TeamLibraryModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            () => "session-1",
            planEnded: () => true);

        await library.RefreshAsync();

        Assert.Equal(Team, Assert.Single(library.Teams).TeamId);
        var kept = Assert.Single(library.Kept);
        Assert.Equal((Shop, "Shop", 1), (kept.Scope, kept.Name, kept.Edits.Count));
    }

    [Fact]
    public async Task EditsThatWaitForAnyOtherReasonAreNotKeptOnes()
    {
        var library = await LostAsync(Edit("a", code: null), Edit("b", code: "sync.team_library.too_large"));

        Assert.Empty(library.Kept);
        Assert.True(library.EditsWait);
    }

    [Fact]
    public async Task OnlyQueriesAndFoldersGoToMyQueriesAndOnce()
    {
        var library = await LostAsync(
            Edit("query"),
            Edit("folder", TeamItemKind.Folder),
            Edit("shop", TeamItemKind.Connection),
            Edit("gone", deletion: true));
        var kept = Assert.Single(library.Kept);
        Assert.Equal(["query", "folder"], kept.Copyable.Select(item => item.Id));

        Assert.Null(await library.CopyKeptAsync(kept));

        Assert.True(library.IsCopied(kept));
        Assert.Contains($"copy {Shop} query,folder", _calls.Calls);
    }

    [Fact]
    public async Task ACopyThatFailedCanBeTriedAgain()
    {
        var library = await LostAsync(Edit("query"));
        _calls.Fails["copy"] = SyncErrors.Of("sync.network");

        var failure = await library.CopyKeptAsync(library.Kept[0]);

        Assert.Equal("sync.network", failure?.Code);
        Assert.False(library.IsCopied(library.Kept[0]));
    }

    [Fact]
    public async Task DiscardingDropsAllOfThem()
    {
        var library = await LostAsync(Edit("query"), Edit("shop", TeamItemKind.Connection));

        Assert.Null(await library.DiscardKeptAsync(library.Kept[0], library.Owner!));

        Assert.Contains(_calls.Calls, call => call.StartsWith($"discard {Shop}", StringComparison.Ordinal));
    }
}
