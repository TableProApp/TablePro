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
