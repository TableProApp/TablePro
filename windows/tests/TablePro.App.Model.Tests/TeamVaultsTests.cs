using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// Each team's vaults as the server lists them, over the scripted calls.
public sealed class TeamVaultsTests
{
    private readonly FakeTeamCalls _calls = new();
    private readonly TestTime _time = new();

    private TeamVaultsModel Model() => new(() => Task.FromResult<ITeamCalls>(_calls), _time);

    private int Reads => _calls.Calls.Count(call => call.StartsWith("vaults ", StringComparison.Ordinal));

    private sealed class TestTime : TimeProvider
    {
        public DateTimeOffset Now { get; set; } = new(2027, 1, 1, 0, 0, 0, TimeSpan.Zero);

        public override DateTimeOffset GetUtcNow() => Now;
    }

    [Fact]
    public void AServerThatKeepsVaultsClosedShowsNothingOfThem()
    {
        var vaults = Model();

        vaults.Follow([Scope(Team)]);

        Assert.Equal([new VaultTeam(Team, "Acme")], vaults.Teams);
        Assert.Empty(vaults.Offered);
        Assert.Empty(vaults.TeamsToMakeIn);
        Assert.Null(vaults.FailureOf(Team));
    }

    [Fact]
    public async Task ATeamKeepsItsNameWhenALaterVaultIsListedFirst()
    {
        var later = Scope(Shop, Team, name: "Shop") with { TeamName = null };
        var vaults = Model();
        vaults.Follow([later, Scope(Team)]);
        Assert.Equal([new VaultTeam(Team, "Acme")], vaults.Teams);

        // Without its first vault here, the account still knows the name.
        var account = new TeamVaultsModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            _time,
            () => Task.FromResult<IReadOnlyList<VaultTeam>>([new VaultTeam(Team, "Acme")]));
        account.Follow([later]);
        await account.ReadMembershipsAsync();
        Assert.Equal([new VaultTeam(Team, "Acme")], account.Teams);
    }

    [Fact]
    public void ATeamOffersVaultsOnceThereIsOneToPickOrToMake()
    {
        var first = Vault(id: Team, name: "Everyone");
        _calls.Vaults = List(first) with { CanMake = false };
        var one = Model();
        one.Follow([Scope(Team)]);
        Assert.False(one.Offers(Team));

        _calls.Vaults = List(first, Vault()) with { CanMake = false };
        var two = Model();
        two.Follow([Scope(Team)]);
        Assert.True(two.Offers(Team));
        Assert.False(two.CanMake(Team));

        _calls.Vaults = List(first);
        var makes = Model();
        makes.Follow([Scope(Team)]);
        Assert.True(makes.Offers(Team));
        Assert.True(makes.CanMake(Team));
    }

    [Fact]
    public void NobodyMakesAVaultWithoutASeatOrAfterThePlanEnded()
    {
        var list = List(Vault(id: Team), Vault());
        _calls.Vaults = list with { TeamPeople = [new TeamPerson(Me, TeamRole.Editor, false)] };
        var seatless = Model();
        seatless.Follow([Scope(Team)]);
        Assert.False(seatless.CanMake(Team));

        _calls.Vaults = list;
        var paused = Model();
        paused.Follow([Scope(Team, paused: true)]);
        Assert.False(paused.CanMake(Team));
        Assert.True(paused.Offers(Team));
    }

    [Fact]
    public void PeopleAreTheTeamsByNameAndTheOnesInVaultsWhereItsListIsUnread()
    {
        var unnamed = new VaultPerson("acct_x", null, null, false);
        _calls.Vaults = List(
            Vault(id: Team, more: Member(Ben, TeamRole.Editor)),
            Vault(more: [Member(unnamed, TeamRole.Member), Member(Ben, TeamRole.Admin)]));
        var vaults = Model();
        vaults.Follow([Scope(Team)]);
        Assert.True(vaults.KnowsPeople(Team));
        Assert.Equal(["ana", "ben", "cleo", "me"], vaults.People(Team).Select(person => person.Person.Account));

        _calls.Vaults = _calls.Vaults with { TeamPeople = null };
        var older = Model();
        older.Follow([Scope(Team)]);

        Assert.False(older.KnowsPeople(Team));
        Assert.Equal(["ana", "ben", "me", "acct_x"], older.People(Team).Select(person => person.Person.Account));
        // The role in the team, and none for someone only another vault names.
        Assert.Equal(TeamRole.Editor, older.People(Team)[1].Role);
        Assert.Null(older.People(Team)[3].Role);
    }

    [Fact]
    public void VaultsOfOneNameGetTheNumberTheListsGiveThem()
    {
        _calls.Vaults = List(
            Vault(id: Team, name: "Shop"),
            Vault(id: "team_c", name: "shop"),
            Vault(id: "team_b", name: "Shop"),
            Vault(id: "team_d", name: "Shop (2)"));
        var vaults = Model();
        vaults.Follow([Scope(Team)]);

        var titles = vaults.Titles(Team);

        Assert.Equal(
            ["Shop", "Shop (3)", "shop (4)", "Shop (2)"],
            new[] { Team, "team_b", "team_c", "team_d" }.Select(id => titles[id]));
    }

    [Fact]
    public async Task ALateReadNeverReplacesANewerOne()
    {
        var vaults = Model();
        _calls.Vaults = List(Vault(name: "Old"));
        _calls.VaultsGate = new TaskCompletionSource();
        var late = vaults.LoadAsync(Team);
        var gate = _calls.VaultsGate;
        _calls.VaultsGate = null;
        _calls.Vaults = List(Vault(name: "New"));
        await vaults.LoadAsync(Team);

        gate.SetResult();
        await late;

        Assert.Equal("New", vaults.Vault(Team, Shop)?.Name);
    }

    [Fact]
    public async Task SigningOutDropsTheListAndAnAnswerStillOut()
    {
        var vaults = Model();
        _calls.Vaults = List(Vault(id: Team), Vault());
        vaults.Follow([Scope(Team)]);
        Assert.NotEmpty(vaults.Offered);
        _calls.VaultsGate = new TaskCompletionSource();
        var late = vaults.LoadAsync(Team);

        vaults.Follow(null);
        _calls.VaultsGate.SetResult();

        Assert.Null(await late);
        Assert.Empty(vaults.Teams);
        Assert.Null(vaults.List(Team));
    }

    [Fact]
    public async Task ATeamThisPersonIsInNoVaultOfComesFromTheAccount()
    {
        _calls.Vaults = List();
        var asked = 0;
        var vaults = new TeamVaultsModel(
            () => Task.FromResult<ITeamCalls>(_calls),
            _time,
            () =>
            {
                asked++;
                return Task.FromResult<IReadOnlyList<VaultTeam>>([new VaultTeam(Team, "Acme"), new VaultTeam("team_beta", "Beta")]);
            });
        // The account can answer before Team Library was read.
        await vaults.ReadMembershipsAsync();
        Assert.Empty(vaults.Teams);

        vaults.Follow([]);
        await vaults.ReadMembershipsAsync();

        Assert.Equal(1, asked);
        Assert.Equal(["Acme", "Beta"], vaults.Teams.Select(team => team.Name));
        Assert.True(vaults.CanMake(Team));

        // Put in a vault since, the team stays one row.
        vaults.Follow([Scope(Shop, Team, name: "Shop")]);
        Assert.Equal([Team, "team_beta"], vaults.Teams.Select(team => team.Id));
        vaults.Follow(null);
        Assert.Empty(vaults.Teams);
    }

    [Fact]
    public void OnlyNewsAndTimeReadTheListAgain()
    {
        var vaults = Model();
        _calls.Vaults = List(Vault(id: Team));
        vaults.Follow([Scope(Team)]);
        vaults.Follow([Scope(Team)]);
        Assert.Equal(1, Reads);

        vaults.Follow([Scope(Team), Scope(Shop, Team, name: "Shop")]);
        Assert.Equal(2, Reads);

        _time.Now += TimeSpan.FromMinutes(11);
        vaults.Follow([Scope(Team), Scope(Shop, Team, name: "Shop")]);
        Assert.Equal(3, Reads);
    }

    [Fact]
    public async Task AFailedReadIsSaidOnlyForATeamKnownToHaveVaults()
    {
        var vaults = Model();
        _calls.Vaults = List(Vault());
        _calls.Fails["vaults"] = SyncErrors.Of("sync.network");
        vaults.Follow([Scope(Team)]);
        Assert.Null(vaults.FailureOf(Team));

        _calls.Fails["vaults"] = SyncErrors.Of("sync.network");
        vaults.Follow([Scope(Team), Scope(Shop, Team)]);
        Assert.Equal("sync.network", vaults.FailureOf(Team)?.Code);

        await vaults.LoadAsync(Team);
        Assert.Null(vaults.FailureOf(Team));
    }
}
