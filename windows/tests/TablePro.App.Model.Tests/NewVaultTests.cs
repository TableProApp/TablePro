using TablePro.Interop;
using static TablePro.App.Model.Tests.VaultFixture;

namespace TablePro.App.Model.Tests;

// New vault and File > Vault, over the scripted calls.
public sealed class NewVaultTests
{
    private const string Beta = "team_beta";

    private readonly FakeTeamCalls _calls = new() { Vaults = List(Vault(id: Team, name: "Everyone")) };

    private Task<ITeamCalls> Calls() => Task.FromResult<ITeamCalls>(_calls);

    private TeamVaultsModel Vaults(params TeamView[] teams)
    {
        var vaults = new TeamVaultsModel(Calls);
        vaults.Follow(teams.Length > 0 ? teams : [Scope(Team)]);
        return vaults;
    }

    private NewVaultModel Model(TeamVaultsModel? vaults = null, VaultTeam? team = null) =>
        new(team, vaults ?? Vaults(), Calls);

    private static void Pick(NewVaultModel model, params string[] accounts) =>
        model.Draft.Add([.. model.Draft.Choices(model.Candidates).Where(person => accounts.Contains(person.Person.Account))]);

    private string[] Sent => [.. _calls.Calls.Where(call => call.StartsWith("make-", StringComparison.Ordinal)
        || call.StartsWith("put-", StringComparison.Ordinal))];

    [Fact]
    public void WhoCanBePickedLeavesOutTheOwnerYouAndPeopleWithoutASeat()
    {
        _calls.Vaults = _calls.Vaults! with
        {
            TeamPeople = [.. _calls.Vaults.TeamPeople!, new TeamPerson(new VaultPerson("dan", "Dan", null, false), TeamRole.Editor, false)],
        };
        var model = Model();

        Assert.Equal(Ana, model.Owner);
        Assert.Equal(["ben", "cleo"], model.Draft.Choices(model.Candidates).Select(person => person.Person.Account));
        Pick(model, "ben");
        Assert.Equal([new VaultDraftEntry(Ben, TeamRole.Member)], model.Draft.Entries);
    }

    [Fact]
    public async Task AVaultIsMadeWithItsNameTrimmedThenItsPeople()
    {
        var model = Model();
        Assert.False(model.CanCreate);
        model.Name = new string('a', 101);
        Assert.False(model.CanCreate);
        model.Name = " Production ";
        Pick(model, "ben", "cleo");

        Assert.True(await model.CreateAsync());

        Assert.Equal("vault_new", model.Made);
        Assert.Equal(
            [$"make-vault {Team} Production", "put-person vault_new ben Member", "put-person vault_new cleo Member"],
            Sent);
    }

    [Fact]
    public async Task TryingAgainSendsOnlyWhoIsLeftAndMakesNoSecondVault()
    {
        var model = Model();
        model.Name = "Production";
        Pick(model, "ben", "cleo");
        _calls.Refuses["ben"] = SyncErrors.Of("sync.person_needs_seat");

        Assert.False(await model.CreateAsync());
        Assert.Equal("ben", Assert.Single(model.Draft.Entries).Person.Account);
        Assert.Null(model.Failure);
        Assert.True(model.CanCreate);

        _calls.Refuses.Clear();
        Assert.True(await model.CreateAsync());
        Assert.Single(Sent, call => call.StartsWith("make-", StringComparison.Ordinal));
    }

    [Fact]
    public async Task ARefusedVaultKeepsWhatWasTypedAndSaysWhy()
    {
        var model = Model();
        model.Name = "Production";
        Pick(model, "ben");
        _calls.Fails["make-vault"] = SyncErrors.Of("sync.too_many_vaults");

        Assert.False(await model.CreateAsync());

        Assert.Null(model.Made);
        Assert.Equal("sync.too_many_vaults", model.Failure?.Code);
        Assert.Single(model.Draft.Entries);
    }

    [Fact]
    public async Task AnotherTeamHasOtherPeopleUntilTheVaultIsMade()
    {
        var model = Model(Vaults(Scope(Team), Scope(Beta)), new VaultTeam(Beta, null));
        Assert.Equal(Beta, model.Team?.Id);
        Pick(model, "ben");

        model.Pick(model.Teams.First(team => team.Id == Team));
        Assert.Empty(model.Draft.Entries);
        model.Name = "Production";
        await model.CreateAsync();
        model.Pick(model.Teams.First(team => team.Id == Beta));

        Assert.Equal(Team, model.Team?.Id);
    }

    [Fact]
    public void TheMenuListsEveryVaultAndNamesTheTeamOnceThereAreTwo()
    {
        _calls.Vaults = List(Vault(id: Team, name: "Everyone"), Vault());
        Assert.Equal(["Everyone", "Shop"], VaultMenu.Rows(Vaults()).Select(row => row.Title));

        var two = Vaults(Scope(Team), Scope(Beta));
        Assert.Equal(
            ["Everyone, Acme", "Shop, Acme", "Everyone, Acme", "Shop, Acme"],
            VaultMenu.Rows(two).Select(row => row.Title));

        _calls.Vaults = null;
        Assert.Empty(VaultMenu.Rows(Vaults()));
    }

    [Fact]
    public void ATeamAtItsLimitSaysSoAndOneThatCanMakeAnotherDoesNot()
    {
        _calls.Vaults = List(Vault(id: Team), Vault()) with { Limit = 2, CanMake = false };
        Assert.Equal(2, Vaults().ReachedLimit(Team));

        _calls.Vaults = _calls.Vaults with { Limit = 3 };
        Assert.Null(Vaults().ReachedLimit(Team));

        _calls.Vaults = _calls.Vaults with { Limit = 2, CanMake = true };
        Assert.Null(Vaults().ReachedLimit(Team));
    }
}
