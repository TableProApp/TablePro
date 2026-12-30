using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TeamRowConnectTests : IDisposable
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";
    private const string ShopId = "0191a1b2-0000-7000-8000-0000000000aa";

    private readonly string _folder = Path.Combine(Path.GetTempPath(), "tablepro-team-row-" + Guid.NewGuid().ToString("N"));
    private readonly FakeConnectionView _view = new();
    private readonly FakeConnector _connector = new();
    private readonly FakeTeamRows _rows;

    public TeamRowConnectTests()
    {
        _rows = new FakeTeamRows(new LocalUseConsent(new LocalUseApprovals(Path.Combine(_folder, "approvals.json"))));
        _rows.Rows.Add(new TeamConnectionRow(Team, ShopId, TeamCopies.Copy(ShopId, "Shop"), true, null, null));
    }

    private static SessionConnection Origin => new()
    {
        TeamRow = new SessionTeamRow { Team = Team, Item = ShopId.ToUpperInvariant() },
        Name = "Shop",
        EngineId = "postgres",
    };

    public void Dispose()
    {
        if (Directory.Exists(_folder))
        {
            Directory.Delete(_folder, recursive: true);
        }
    }

    private ConnectionLife<FakeDatabase> New() => new(Origin, _view, _connector, _rows);

    [Fact]
    public async Task ATeamRowLogsInWithThePasswordTheTeamKeeps()
    {
        _rows.Secrets = new ConnectionSecrets(DatabasePassword: "team-secret");
        var life = New();

        await life.ConnectAsync();

        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Equal([("Shop", new ConnectionSecrets(DatabasePassword: "team-secret"))], _connector.SharedRows);
        Assert.Empty(_connector.Attempts);
        Assert.True(life.Matches(Origin.TeamRow!));
        Assert.True(life.IsSame(Origin));
        Assert.False(life.Matches(Guid.Parse(ShopId), null), "the team's copy is not the saved connection it came from");
    }

    // A restore never asks: the item shows why and Retry, the person's, asks.
    [Fact]
    public async Task ARestoreOfARowThatUsesThisComputersKeysWaitsForThePerson()
    {
        _rows.Uses = [new LocalUse.SshDefaultKeys("bastion", 22)];
        var life = New();

        await life.ConnectAsync();
        var failed = _view.Shown.ToList();
        await life.ConnectAsync(byPerson: true);

        Assert.Contains("failed app.local_use.needs_person", failed);
        Assert.DoesNotContain("asked local use", failed);
        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Single(_view.LocalUseQuestions);
        Assert.Single(_connector.SharedRows);
    }

    [Fact]
    public async Task ARowOpenedFromTheListAsksOnceAndCancelCancelsTheConnect()
    {
        _rows.Uses = [new LocalUse.SshAgent("bastion", 22)];
        _view.LocalUseAnswer = LocalUseAnswer.Cancel;
        var life = New();
        var cancelled = 0;
        life.Cancelled += (_, _) => cancelled++;
        life.ConnectWhenShownByPerson();

        await life.ConnectAsync();

        Assert.Equal(ConnectionState.NotConnected, life.State);
        Assert.Equal(1, cancelled);
        Assert.Empty(_connector.SharedRows);
    }

    [Fact]
    public async Task ATeamsEncryptedFileAsksForItsKeyUntilOneOpensIt()
    {
        _rows.Secrets = new ConnectionSecrets(DatabasePassword: "old key");
        _connector.Failures.Enqueue(Errors.FileKeyRefused("/data/notes.db"));
        _connector.Failures.Enqueue(Errors.FileKeyRefused("/data/notes.db"));
        _view.FileKeyAnswers.Enqueue(new SecretAnswer("wrong", Save: false));
        _view.FileKeyAnswers.Enqueue(new SecretAnswer("right", Save: false));
        var life = New();

        await life.ConnectAsync();

        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Equal<string?>(
            ["old key", "wrong", "right"],
            _connector.SharedRows.Select(connect => connect.Secrets.DatabasePassword));
    }

    [Fact]
    public async Task APasswordTheTeamKeepsNoneOfIsAskedForAndNeverOfferedToSave()
    {
        _connector.Failures.Enqueue(Errors.Of("keyring.secret_not_stored", SecretKind.DatabasePassword));
        _view.Answer = _ => new SecretAnswer("typed", Save: true);
        var life = New();

        await life.ConnectAsync();

        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Equal(
            [("Shop", ConnectionSecrets.None), ("Shop", new ConnectionSecrets(DatabasePassword: "typed"))],
            _connector.SharedRows);
        Assert.Empty(_connector.Kept);
    }

    [Fact]
    public async Task ATeamsRefusedTokenIsAskedForAgainOnlyByThePerson()
    {
        _rows.Secrets = new ConnectionSecrets(DatabasePassword: "expired");
        _connector.Failures.Enqueue(Errors.Of("driver.access_token_refused"));
        _view.Answer = _ => new SecretAnswer("fresh", Save: true);
        var life = New();

        await life.ConnectAsync();
        var failed = _view.Shown.ToList();
        await life.ConnectAsync(byPerson: true);

        Assert.Contains("failed driver.access_token_refused", failed);
        Assert.DoesNotContain("asked DatabasePassword, Rejected", failed);
        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Equal<string?>(
            ["expired", "fresh"],
            _connector.SharedRows.Select(connect => connect.Secrets.DatabasePassword));
        Assert.Empty(_connector.Kept);
    }

    [Fact]
    public async Task ATokenATeammateReplacedIsUsedWithoutAsking()
    {
        _rows.Secrets = new ConnectionSecrets(DatabasePassword: "expired");
        _connector.Failures.Enqueue(Errors.Of("driver.access_token_refused"));
        var life = New();
        await life.ConnectAsync();

        _rows.Secrets = new ConnectionSecrets(DatabasePassword: "renewed");
        await life.ConnectAsync(byPerson: true);

        Assert.Equal(ConnectionState.Connected, life.State);
        Assert.Equal("renewed", _connector.SharedRows[^1].Secrets.DatabasePassword);
        Assert.DoesNotContain("asked DatabasePassword, Rejected", _view.Shown);
    }

    [Fact]
    public async Task ARowTheTeamNoLongerListsFailsWithWhy()
    {
        _rows.Rows.Clear();
        var life = New();

        await life.ConnectAsync(byPerson: true);

        Assert.Equal(ConnectionState.Failed, life.State);
        Assert.Contains("failed app.team_row.gone", _view.Shown);
    }

    private sealed class FakeTeamRows(LocalUseConsent consent) : ITeamRowLogins
    {
        public List<TeamConnectionRow> Rows { get; } = [];

        public IReadOnlyList<LocalUse> Uses { get; set; } = [];

        public ConnectionSecrets? Secrets { get; set; }

        public LocalUseConsent Consent { get; } = consent;

        public Task<TeamConnectionRow?> FindAsync(SessionTeamRow row) =>
            Task.FromResult(Rows.FirstOrDefault(each => each.Is(row)));

        public IReadOnlyList<LocalUse> LocalUses(TeamConnectionRow row) => Uses;

        public Task<ConnectionSecrets?> SecretsAsync(TeamConnectionRow row) => Task.FromResult(Secrets);
    }
}
