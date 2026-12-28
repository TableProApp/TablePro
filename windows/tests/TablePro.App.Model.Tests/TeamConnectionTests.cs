using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamConnectionTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";
    private const string ShopId = "0191a1b2-0000-7000-8000-0000000000aa";
    private const string OrdersId = "0191a1b2-0000-7000-8000-0000000000bb";

    private static readonly DateTimeOffset Monday = new(2026, 11, 23, 9, 0, 0, TimeSpan.Zero);

    private readonly FakeTeamCalls _calls = new();
    private string? _session = "session-1";

    private TeamLibraryModel Library() => new(() => Task.FromResult<ITeamCalls>(_calls), () => _session);

    private static TeamLibraryTeam Data(string shopHost = "db.internal", bool canWrite = true, bool syncsPasswords = true) => new(
        Team,
        "Data",
        canWrite ? TeamRole.Editor : TeamRole.Member,
        canWrite,
        [
            TeamCopies.Item(TeamCopies.Copy(ShopId, "Shop", shopHost), "Ana", Monday),
            TeamCopies.Item(TeamCopies.Copy(OrdersId, "Orders")),
            // A copy the core refused to read, as one whose tunnel names an option.
            new TeamItem(TeamItemKind.Connection, "0191a1b2-0000-7000-8000-0000000000cc", "{}", null, null),
        ],
        syncsPasswords);

    [Fact]
    public async Task OnlySomeoneWhoWritesTheLibraryDeletesItsConnections()
    {
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();
        var rows = library.Connections;

        Assert.Equal(2, rows.Count);
        Assert.True(TeamConnections.CanDelete(rows));
        Assert.False(TeamConnections.CanDelete([]));
        Assert.False(TeamConnections.CanDelete([rows[0], rows[1] with { CanWrite = false }]));
    }

    [Fact]
    public async Task TheTeamsConnectionsAreListedByNameWithWhoLastChangedThem()
    {
        _calls.Teams = [Data(syncsPasswords: false)];
        var library = Library();

        await library.RefreshAsync();

        var team = Assert.Single(library.Teams);
        Assert.Equal(["Orders", "Shop"], team.Connections.Select(row => row.Name));
        Assert.False(team.SyncsPasswords);
        Assert.Equal("Ana", team.Connections[1].UpdatedBy);
        Assert.Equal("db.internal", library.Connections[1].Connection.Host);
        Assert.Equal("Ana", library.Writer(new SyncRecord(Team, "library_connection", ShopId)));
        Assert.Same(team.Connections[0], library.Connection(new SessionTeamRow { Team = Team, Item = OrdersId.ToUpperInvariant() }));
    }

    [Fact]
    public async Task APublishSendsTheConnectionsNamedToTheTeamPicked()
    {
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishConnectionsAsync(library.Destination(Team), [Guid.NewGuid(), Guid.NewGuid()]);

        Assert.Equal(new TeamPublishOutcome.Published(2), outcome);
        Assert.Contains($"publish {Team} 2 connections", _calls.Calls);
    }

    [Fact]
    public async Task APublishThatLeftThePasswordsHereSaysWhyBeforeTheCount()
    {
        _calls.Teams = [Data()];
        var library = Library();
        await library.RefreshAsync();
        _calls.Publish = new TeamPublish(0, 0, 0, null, "sync.team_library.not_confirmed");

        var outcome = await library.PublishConnectionsAsync(library.Destination(Team), [Guid.NewGuid()]);

        Assert.Equal(new TeamPublishOutcome.PublishedWithoutPasswords(0, "sync.team_library.not_confirmed"), outcome);
    }

    [Fact]
    public void AConflictOrAnEditLeftUnsentStillComesBeforePasswordsLeftOut()
    {
        Assert.Equal(
            new TeamPublishOutcome.Conflicts(1),
            TeamLibraryModel.Outcome(new TeamPublish(1, 1, 0, null, "sync.team_library.passwords_off")));
        Assert.Equal(
            new TeamPublishOutcome.Queued("sync.network"),
            TeamLibraryModel.Outcome(new TeamPublish(1, 0, 1, "sync.network", "sync.team_library.passwords_off")));
    }

    [Fact]
    public async Task AMemberWhoOnlyReadsPublishesNoConnection()
    {
        _calls.Teams = [Data(canWrite: false)];
        var library = Library();
        await library.RefreshAsync();

        var outcome = await library.PublishConnectionsAsync(library.Destination(Team), [Guid.NewGuid()]);

        Assert.Same(TeamPublishOutcome.NotWritable.Instance, outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("publish", StringComparison.Ordinal));
    }

    [Fact]
    public async Task TheTeamsPasswordIsReadForTheCopyAsItPointsNow()
    {
        _calls.Teams = [Data()];
        _calls.Secrets[ShopId.ToUpperInvariant()] = new ConnectionSecrets(DatabasePassword: "team-secret");
        var library = Library();
        await library.RefreshAsync();
        var shop = library.Connections.Single(row => row.Name == "Shop");

        var secrets = await library.SecretsAsync(shop);

        Assert.Equal("team-secret", secrets?.DatabasePassword);
    }

    // A pull between the row read and the secrets moved the copy: its password was sealed for the new server.
    [Fact]
    public async Task ACopyThatMovedSinceTheRowWasReadGetsNoPassword()
    {
        _calls.Teams = [Data()];
        _calls.Secrets[ShopId.ToUpperInvariant()] = new ConnectionSecrets(DatabasePassword: "team-secret");
        var library = Library();
        await library.RefreshAsync();
        var shop = library.Connections.Single(row => row.Name == "Shop");
        _calls.TeamsAfterSecrets = [Data(shopHost: "elsewhere.example")];

        Assert.Null(await library.SecretsAsync(shop));
    }

    [Fact]
    public async Task NoPasswordIsReadOnceTheSignInEnded()
    {
        _calls.Teams = [Data()];
        _calls.Secrets[ShopId.ToUpperInvariant()] = new ConnectionSecrets(DatabasePassword: "team-secret");
        var library = Library();
        await library.RefreshAsync();
        var shop = library.Connections.Single(row => row.Name == "Shop");

        _session = null;
        library.FollowSignIn();

        Assert.Null(await library.SecretsAsync(shop));
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("secrets", StringComparison.Ordinal));
    }

    // The core's destination, which the team's secrets are sealed for, decides; the name does not.
    [Fact]
    public void ACopySignsInAlikeOnlyWhereItsSecretsAreSealedFor()
    {
        static TeamConnectionRow Row(TeamConnectionCopy copy) => new(Team, ShopId, copy, true, null, null);
        var shop = Row(TeamCopies.Copy(ShopId, "Shop"));

        Assert.True(TeamConnections.SignsInAlike(shop, Row(TeamCopies.Copy(ShopId, "Renamed"))));
        Assert.False(TeamConnections.SignsInAlike(shop, Row(TeamCopies.Copy(ShopId, "Shop", port: 6432))));
        Assert.False(TeamConnections.SignsInAlike(shop, Row(TeamCopies.Copy(ShopId, "Shop", user: "admin"))));
        Assert.NotEqual(
            TeamConnections.Destination(shop),
            TeamConnections.Destination(Row(TeamCopies.Copy(ShopId, "Shop", host: "elsewhere.example"))));
    }
}
