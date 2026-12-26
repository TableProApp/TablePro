using Native = TablePro.Interop.Native;

namespace TablePro.Interop.Tests;

public sealed class TeamConnectionTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-team-").FullName;
    private readonly MemorySecretStore _secrets = new();
    private readonly TableProCore _core;

    public TeamConnectionTests()
    {
        _core = TableProCore.Create(new HostConfiguration("test", _directory), _secrets);
    }

    public void Dispose()
    {
        _core.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    // A team's copy as the core hands one over, with the fields the team stores.
    private static TeamConnectionCopy Copy(SavedConnection connection, string fieldsJson = "{}") => new(
        new Native.LibraryConnectionRecord(
            Mapping.Record(connection),
            new Native.ConnectionDetailsRecord(null, null, [], null, null, null, null, null, []),
            new Native.DeviceSettingsRecord(false, false, "team", null, null, null, null, null)),
        fieldsJson);

    [Fact]
    public async Task ATeamsCopyOfAFileConnectsAndIsNeverSaved()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var copy = Copy(new SavedConnection(
            Guid.NewGuid(), "app", "sqlite", string.Empty, 0, database.Path, string.Empty, TlsSettings.Disabled));

        await using var session = await _core.ConnectSharedRowAsync(copy, cancellationToken: cancellationToken);
        var objects = await session.GetObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);
        var snapshot = await _core.Library.GetSnapshotAsync();

        Assert.Contains(objects, entry => entry.Name == "people");
        Assert.Empty(snapshot.Connections);
        Assert.Equal([new LocalUse.File(database.Path)], _core.SharedRowLocalUses(copy));
    }

    // A team write takes the details whole, so the form's connect timeout goes there.
    [Fact]
    public void AnEditedCopyCarriesTheFormsConnectTimeoutInItsDetails()
    {
        var connection = new SavedConnection(Guid.NewGuid(), "shop", "postgres", "db", 5432, "shop", "app", TlsSettings.Disabled);
        var copy = Copy(connection);

        var timed = Mapping.Edited(copy.Record, connection with { ConnectTimeoutSeconds = 45 });
        var cleared = Mapping.Edited(timed, connection);

        Assert.Equal("45", timed.Details.AdditionalFields["connectTimeoutSeconds"]);
        Assert.Equal(45u, timed.Connection.ConnectTimeoutSecs);
        Assert.Empty(cleared.Details.AdditionalFields);
    }

    // The Mac shares an Oracle connection with its service among the plugin's fields.
    [Fact]
    public void ACopyOfTheMacsOracleConnectionShowsTheServiceItOpens()
    {
        var connection = new SavedConnection(
            Guid.NewGuid(), "orders", "oracle", "db", 1521, string.Empty, "app", TlsSettings.Disabled);
        var plain = Copy(connection).Record;
        var fields = new Dictionary<string, string> { ["oracleServiceName"] = "ORDERS", ["oracleRole"] = "sysdba" };

        var copy = new TeamConnectionCopy(
            plain with { Details = plain.Details with { AdditionalFields = fields } }, "{}");

        Assert.Equal("ORDERS", copy.Connection.Database);
        Assert.Equal(new OracleLogin(NamesSid: false, OracleRole.SysDba), copy.Connection.Oracle);
    }

    // This computer published the connection, so the team's copy carries its id; the saved password stays here.
    [Fact]
    public async Task ACopyWithTheIdOfASavedConnectionNeverSignsInWithItsPassword()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var saved = await _core.Library.SaveAsync(
            new SavedConnection(null, "shop", "postgres", "127.0.0.1", 1, "shop", "app", TlsSettings.Disabled),
            new ConnectionSecrets(DatabasePassword: "saved here"));
        var copy = Copy(saved);

        var untyped = await Assert.ThrowsAsync<TableProException>(
            () => _core.ConnectSharedRowAsync(copy, cancellationToken: cancellationToken));
        var typed = await Assert.ThrowsAsync<TableProException>(() => _core.ConnectSharedRowAsync(
            copy, new ConnectionSecrets(DatabasePassword: "the team's"), cancellationToken: cancellationToken));

        Assert.Equal("keyring.secret_not_stored", untyped.Code);
        Assert.Equal(SecretKind.DatabasePassword, untyped.Error.Secret);
        // Nothing listens on port 1, so the typed connect ends at the dial, past its secrets.
        Assert.Equal("transport.refused", typed.Code);
    }

    // A kubectl copy names localhost, so a test that dropped its tunnel would send the team's password to whatever
    // listens there.
    [Fact]
    public async Task ATestOfACopyThroughATunnelCommandIsRefusedBeforeItDials()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var connection = new SavedConnection(Guid.NewGuid(), "cluster", "postgres", "localhost", 1, "shop", "app", TlsSettings.Disabled);
        var plain = Copy(connection);
        var tunnel = new Native.TunnelCommandRecord(
            Native.TunnelCommandMethodTag.Kubectl, string.Empty, string.Empty, "data", "service/postgres", string.Empty,
            Native.AwsTargetKindTag.Instance, string.Empty, string.Empty, string.Empty, string.Empty, string.Empty);
        var copy = new TeamConnectionCopy(
            plain.Record with { Device = plain.Record.Device with { TunnelCommand = tunnel } }, "{}");

        var refused = await Assert.ThrowsAsync<TableProException>(() => _core.TestSharedRowAsync(
            copy, connection, new ConnectionSecrets(DatabasePassword: "the team's"), cancellationToken: cancellationToken));
        var direct = await Assert.ThrowsAsync<TableProException>(() => _core.TestSharedRowAsync(
            plain, connection, new ConnectionSecrets(DatabasePassword: "the team's"), cancellationToken: cancellationToken));

        Assert.Equal("transport.tunnel_command_unsupported", refused.Code);
        // Nothing listens on port 1, so the copy without a tunnel ends at the dial.
        Assert.Equal("transport.refused", direct.Code);
    }

    [Fact]
    public void TwoCopiesShareADestinationOnlyWhereTheirSecretsAreSealedForTheSamePlace()
    {
        var connection = new SavedConnection(Guid.NewGuid(), "shop", "postgres", "db", 5432, "shop", "app", TlsSettings.Disabled);
        static string Fields(string name, int port) =>
            $$"""{"name":"{{name}}","type":"PostgreSQL","host":"db","port":{{port}},"database":"shop","username":"app"}""";

        var shown = Copy(connection, Fields("Shop", 5432)).Destination;

        Assert.Equal(shown, Copy(connection, Fields("Renamed", 5432)).Destination);
        Assert.NotEqual(shown, Copy(connection, Fields("Shop", 6432)).Destination);
    }
}
