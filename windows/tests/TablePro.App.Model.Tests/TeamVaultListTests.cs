using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// What the lists show of a team's vaults (core ADR 0160), over the scripted calls.
public sealed class TeamVaultListTests
{
    private const string Acme = "team_acme";
    private const string Beta = "team_beta";
    private const string ShopId = "0191a1b2-0000-7000-8000-0000000000aa";

    private readonly FakeTeamCalls _calls = new();

    private TeamLibraryModel Library() => new(() => Task.FromResult<ITeamCalls>(_calls), () => "session-1");

    private static TeamLibraryTeam Team(string id, string? name, TeamRole role = TeamRole.Editor) =>
        new(id, name, role, role != TeamRole.Member, []);

    private static TeamLibraryTeam Vault(
        string id,
        string? name,
        TeamRole role = TeamRole.Editor,
        TeamAccess? access = TeamAccess.Ready,
        string team = Acme,
        params TeamItem[] items) => new(
        id,
        team == Acme ? "Acme" : "Beta",
        role,
        role != TeamRole.Member,
        items,
        Encryption: new TeamEncryption(TeamEncryptionState.Sealed, null),
        Access: access,
        VaultOf: team,
        VaultName: name);

    private async Task<TeamLibraryModel> ReadAsync(params TeamLibraryTeam[] teams)
    {
        _calls.Teams = teams;
        var library = Library();
        await library.RefreshAsync();
        return library;
    }

    private static IReadOnlyList<LibraryNode> Tree(TeamLibraryModel library, string? query = null, params TeamNoticeRow[] notices) =>
        LibraryTree.Build(new LibrarySnapshot([], [], [], []), query, id => id, library.Connections, notices, library.Vaults);

    private static string[] Sections(IReadOnlyList<LibraryNode> roots) =>
        [.. roots.Where(root => root.Kind is LibraryNodeKind.TeamLibrary or LibraryNodeKind.Vault).Select(root => root.Title)];

    [Fact]
    public async Task ATeamWithOneVaultLooksAsItDidBeforeVaults()
    {
        var first = Team(Acme, "Acme") with
        {
            VaultName = "Everyone",
            Items = [TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop"))],
        };

        var library = await ReadAsync(first, Team(Beta, "Beta"));

        Assert.False(library.HasVaults);
        Assert.Empty(library.Vaults);
        Assert.Equal(["Acme", "Beta"], library.Teams.Select(team => team.Name));
        var section = Assert.Single(Tree(library), root => root.Kind == LibraryNodeKind.TeamLibrary);
        Assert.Equal("Shop", Assert.Single(section.Children).Title);
        Assert.DoesNotContain(Tree(library), root => root.Kind == LibraryNodeKind.Vault);
    }

    [Fact]
    public async Task EachVaultIsASectionOfItsOwnByNameAlsoWhileItIsEmpty()
    {
        var library = await ReadAsync(
            Team(Acme, "Acme") with { VaultName = "Shared", Items = [TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop"))] },
            Vault("vault_2", "Production"));

        Assert.Equal(["Production", "Shared"], Sections(Tree(library)));
        Assert.Equal(["Shared"], Sections(Tree(library, "shop")));
        Assert.Equal(
            ["", "Production", "Shared"],
            QueryLibraryTree.Build(new SavedQueryList([], []), library.Teams, library.Moves).Select(row => row.Name));
    }

    [Fact]
    public async Task AFirstVaultWithNoNameGoesByItsTeams()
    {
        var library = await ReadAsync(Team(Acme, "Acme"), Vault("vault_2", "Production"));

        Assert.Equal("Acme", library.TeamName(Acme));
    }

    [Fact]
    public async Task WithSeveralTeamsAVaultAlsoNamesItsTeam()
    {
        var library = await ReadAsync(
            Team(Acme, "Acme"),
            Vault("vault_2", "Production"),
            Team(Beta, "Beta") with { VaultName = "Production" });

        Assert.Equal(["Acme", "Production, Acme", "Production, Beta"], library.Vaults.Select(vault => vault.Title));
    }

    [Fact]
    public void TwoVaultsOfOneNameGetANumberThatDoesNotDependOnTheOrderTheyCameIn()
    {
        TeamLibraryTeam[] teams =
        [
            Team(Acme, "Acme"), Vault("vault_a", "Production"), Vault("vault_b", "production"), Vault("vault_c", "Production (2)"),
        ];

        foreach (var given in new[] { teams, [.. teams.Reverse()] })
        {
            var names = TeamVaultNames.Of(given);

            Assert.Equal("Production", names["vault_a"]);
            Assert.Equal("production (3)", names["vault_b"]);
            Assert.Equal("Production (2)", names["vault_c"]);
        }
    }

    [Fact]
    public void TheNumberGoesOnceNoOtherVaultOfTheTeamHasTheName()
    {
        var names = TeamVaultNames.Of(
            [Team(Acme, "Acme"), Vault("vault_a", "Staging"), Vault("vault_b", "Production"), Vault("vault_z", "Production", team: Beta)]);

        Assert.Equal("Production, Acme", names["vault_b"]);
        Assert.Equal("Production, Beta", names["vault_z"]);
    }

    [Fact]
    public async Task OnceThePlanEndedAVaultIsReadAndTakesNoChange()
    {
        _calls.Statuses = [new TeamScopeStatus("vault_2", null, PullOnly: true, WriteForbidden: false, null)];
        var library = await ReadAsync(
            Team(Acme, "Acme"),
            Vault("vault_2", "Production", items: TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop"))));

        Assert.False(Assert.Single(library.Vaults, vault => vault.Id == "vault_2").TakesChanges);
        Assert.False(Assert.Single(library.Connections).CanWrite);
        Assert.Equal([Acme], library.WritableTeams.Select(team => team.TeamId));
        Assert.Equal(TeamLibraryModel.PullOnly, library.WriteProblem("vault_2"));
        Assert.False(library.MoveRules.TakesMoves(new QueryPlace("vault_2")));
    }

    [Fact]
    public async Task SomeoneWhoCanOnlyViewAVaultChangesNothingInIt()
    {
        var library = await ReadAsync(Team(Acme, "Acme"), Vault("vault_2", "Production", TeamRole.Member));

        Assert.False(library.Vaults.Single(vault => vault.Id == "vault_2").TakesChanges);
        Assert.False(library.MoveRules.TakesMoves(new QueryPlace("vault_2")));
        Assert.True(library.MoveRules.TakesMoves(new QueryPlace(Acme)));
    }

    [Theory]
    [InlineData(TeamAccess.WaitingForConfirmation, TeamRole.Editor, "VaultNotice_WaitingForConfirmation", "VaultNoticeTitle_Closed")]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Editor, "VaultNotice_NoVaultKey", "VaultNoticeTitle_NoKey")]
    [InlineData(TeamAccess.NoTeamKey, TeamRole.Owner, "VaultNotice_NoVaultKey", "VaultNoticeTitle_NoKey")]
    [InlineData(TeamAccess.CompareWords, TeamRole.Editor, "VaultNotice_CompareWords", "VaultNoticeTitle_ChangesWait")]
    [InlineData(TeamAccess.KeyEnded, TeamRole.Owner, "VaultNotice_KeyEnded", "VaultNoticeTitle_ChangesWait")]
    [InlineData(TeamAccess.SignInNeeded, TeamRole.Editor, "TeamLibraryNotice_SignIn", "VaultNoticeTitle_Closed")]
    public async Task AVaultThatIsNotOpenYetSaysWhyInItsOwnWordsAndTakesNoMove(
        TeamAccess access,
        TeamRole role,
        string text,
        string title)
    {
        var library = await ReadAsync(Team(Acme, "Acme"), Vault("vault_2", "Production", role, access));

        var notice = TeamLibraryNotices.Of(library.Team("vault_2")!)!.Value;

        Assert.Equal(text, TeamLibraryNotices.TextKey(notice, inVault: true));
        Assert.Equal(title, TeamLibraryNotices.VaultTitleKey(notice));
        Assert.False(library.MoveRules.TakesMoves(new QueryPlace("vault_2")));
        var section = Tree(library, null, new TeamNoticeRow("vault_2", "Production", notice, InVault: true))
            .Single(root => root.Vault?.Id == "vault_2");
        Assert.Equal(notice, Assert.Single(section.Children).TeamNotice?.Notice);
    }

    [Fact]
    public async Task PublishingToAVaultWithNoKeyMakesNoKeyAndSendsNothing()
    {
        var library = await ReadAsync(
            Team(Acme, "Acme", TeamRole.Owner),
            Vault("vault_2", "Production", TeamRole.Owner, TeamAccess.NoTeamKey));

        var outcome = await library.PublishConnectionsAsync(library.Destination("vault_2"), [Guid.NewGuid()]);

        Assert.Same(TeamPublishOutcome.NoVaultKey.Instance, outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("create", StringComparison.Ordinal)
            || call.StartsWith("publish", StringComparison.Ordinal));
        Assert.False(TeamLibraryModel.CreatesFirstKey(library.Team("vault_2")!));
    }

    [Fact]
    public async Task AConnectionInTwoVaultsShowsInBothEachWithItsOwnVault()
    {
        var library = await ReadAsync(
            Team(Acme, "Acme") with { Items = [TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop"))] },
            Vault("vault_2", "Production", items: TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop"))));

        var rows = Tree(library).SelectMany(root => root.Children).Where(node => node.TeamConnection is not null).ToList();
        Assert.Equal(2, rows.Select(row => row.Key).Distinct().Count());
        var selection = new LibrarySelection();
        selection.Apply([rows.Single(row => row.TeamConnection!.Team == "vault_2")], []);
        Assert.Equal("vault_2", Assert.Single(selection.TeamRows(library.Connections)).Team);
        await library.SecretsAsync(library.Connections.Single(row => row.Team == "vault_2"));
        Assert.Contains(_calls.Calls, call => string.Equals(call, $"secrets vault_2 {ShopId}", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public async Task AVaultTakenAwayWhileItShowsGoesWithItsRowsAndTheOneLeftReadsAsBefore()
    {
        var library = await ReadAsync(Team(Acme, "Acme") with { VaultName = "Shared" }, Vault("vault_2", "Production"));
        var destination = library.Destination("vault_2");
        _calls.Teams = [Team(Acme, "Acme") with { VaultName = "Shared" }];

        await library.RefreshAsync();

        Assert.False(library.HasVaults);
        Assert.Equal("Acme", library.TeamName(Acme));
        Assert.Null(library.Team("vault_2"));
        Assert.Same(
            TeamPublishOutcome.NotWritable.Instance,
            await library.PublishConnectionsAsync(destination, [Guid.NewGuid()]));
    }
}
