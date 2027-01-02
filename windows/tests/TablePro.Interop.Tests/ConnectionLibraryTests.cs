namespace TablePro.Interop.Tests;

public sealed class ConnectionLibraryTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-library-").FullName;
    private readonly MemorySecretStore _secrets = new();
    private readonly TableProCore _core;

    public ConnectionLibraryTests()
    {
        _core = TableProCore.Create(new HostConfiguration("test", _directory), _secrets);
    }

    public void Dispose()
    {
        _core.Dispose();
        Directory.Delete(_directory, recursive: true);
    }

    private static SavedConnection Network(string name) =>
        new(null, name, "postgres", "db.example.com", 5432, "shop", "app", TlsSettings.Disabled);

    [Fact]
    public void EngineChoicesCarryTheCoreCapabilities()
    {
        var sqlServer = Assert.Single(_core.Engines, engine => engine.Id == "mssql");
        Assert.Contains(TlsMode.Strict, sqlServer.SupportedTlsModes);
        Assert.All(_core.Engines.Where(engine => engine.Id != "mssql"),
            engine => Assert.DoesNotContain(TlsMode.Strict, engine.SupportedTlsModes));
        Assert.Equal(TlsMode.VerifyFull, sqlServer.DefaultTlsMode);
        var postgres = Assert.Single(_core.Engines, engine => engine.Id == "postgres");
        Assert.Equal(TlsMode.Prefer, postgres.DefaultTlsMode);
        Assert.Contains(TlsMode.Prefer, postgres.SupportedTlsModes);
        var clickHouse = Assert.Single(_core.Engines, engine => engine.Id == "clickhouse");
        Assert.Equal(TlsMode.VerifyFull, clickHouse.NewConnectionTls(8443));
        // Spanner also needs a database named but is gated off the shipped build (core ADR 0165).
        Assert.Equal(
            ["cloudflared1", "cloudflarer2sql", "mysql", "oracle"],
            _core.Engines.Where(engine => engine.DatabaseRequired).Select(engine => engine.Id));
        Assert.Equal(["oracle"], _core.Engines.Where(engine => engine.OffersOracleLogin).Select(engine => engine.Id));
        Assert.Contains(AuthMode.EntraToken, sqlServer.AuthModes);
        Assert.All(_core.Engines.Where(engine => engine.Id != "mssql"),
            engine => Assert.DoesNotContain(AuthMode.EntraToken, engine.AuthModes));
        if (OperatingSystem.IsWindows())
        {
            Assert.Equal([AuthMode.Password, AuthMode.Integrated, AuthMode.EntraToken], sqlServer.AuthModes);
        }
    }

    [Fact]
    public async Task TheDigestChangesWithTheLibraryAndNotWithARead()
    {
        var library = _core.Library;
        var saved = await library.SaveAsync(Network("shop"), ConnectionSecrets.None);
        var first = await library.GetDigestAsync();
        await library.GetSnapshotAsync();
        var read = await library.GetDigestAsync();
        await library.RenameAsync(saved.Id!.Value, "orders");

        Assert.NotNull(first);
        Assert.Equal(first, read);
        Assert.NotEqual(first, await library.GetDigestAsync());
    }

    [Fact]
    public async Task AnAccessTokenSignInComesBackAndLeavesWithItsMethod()
    {
        var library = _core.Library;
        var token = Network("orders") with
        {
            EngineId = "mssql",
            Port = 1433,
            Tls = new TlsSettings(TlsMode.VerifyFull),
            AuthMode = AuthMode.EntraToken,
        };

        var saved = await library.SaveAsync(token, new ConnectionSecrets("eyJ0.eyJh.c2ln"));
        var read = Assert.Single((await library.GetSnapshotAsync()).Connections);
        await library.SaveAsync(read with { AuthMode = AuthMode.Password }, ConnectionSecrets.None);
        var changed = Assert.Single((await library.GetSnapshotAsync()).Connections);

        Assert.Equal(AuthMode.EntraToken, saved.AuthMode);
        Assert.Equal(AuthMode.EntraToken, read.AuthMode);
        Assert.Equal(AuthMode.Password, changed.AuthMode);
    }

    [Theory]
    [InlineData(TlsMode.Disable, "eyJ0.eyJh.c2ln", "config.access_token_needs_tls")]
    [InlineData(TlsMode.VerifyFull, "eyJ0 eyJh", "config.access_token_invalid")]
    public async Task AnAccessTokenThatCannotGoOutIsRefusedBeforeAnythingIsDialed(TlsMode tls, string token, string code)
    {
        var connection = Network("orders") with
        {
            EngineId = "mssql",
            Tls = new TlsSettings(tls),
            AuthMode = AuthMode.EntraToken,
        };

        var refused = await Assert.ThrowsAsync<TableProException>(
            () => _core.TestConnectionAsync(
                connection, new ConnectionSecrets(token), cancellationToken: TestContext.Current.CancellationToken));

        Assert.Contains(code, refused.Error.Codes);
    }

    [Fact]
    public async Task AConnectionComesBackInItsNestedGroupAndAmongTheFavorites()
    {
        var library = _core.Library;

        var work = await library.CreateGroupAsync("Work", null);
        var staging = await library.CreateGroupAsync("Staging", work.Id);
        var saved = await library.SaveAsync(Network("shop") with { GroupId = staging.Id }, ConnectionSecrets.None);
        await library.SetFavoriteAsync(saved.Id!.Value, true);
        var snapshot = await library.GetSnapshotAsync();

        Assert.Equal(["Work", "Staging"], snapshot.Groups.Select(group => group.Name));
        Assert.Equal(work.Id, snapshot.Groups[1].ParentId);
        var connection = Assert.Single(snapshot.Connections);
        Assert.Equal(staging.Id, connection.GroupId);
        Assert.Equal("db.example.com", connection.Host);
        Assert.Equal(5432, connection.Port);
        Assert.Equal([saved.Id.Value], snapshot.Favorites);
    }

    [Fact]
    public async Task SavingAgainKeepsTheIdAndAPasswordLeavesWithItsConnection()
    {
        var library = _core.Library;

        var first = await library.SaveAsync(Network("shop"), new ConnectionSecrets(DatabasePassword: "hunter2"));
        var id = first.Id!.Value;
        var second = await library.SaveAsync(first with { Name = "shop (prod)", SafeMode = SafeMode.ReadOnly }, ConnectionSecrets.None);
        var stored = _secrets.Load(id, SecretKind.DatabasePassword);
        await library.DeleteAsync(id);

        Assert.Equal(id, second.Id);
        Assert.Equal("shop (prod)", second.Name);
        Assert.Equal(SafeMode.ReadOnly, second.SafeMode);
        Assert.Equal("hunter2", stored);
        Assert.Null(_secrets.Load(id, SecretKind.DatabasePassword));
        Assert.Empty((await library.GetSnapshotAsync()).Connections);
    }

    [Fact]
    public async Task AnOracleLoginComesBackAndASaveWithoutOneKeepsIt()
    {
        var sid = new OracleLogin(NamesSid: true, OracleRole.SysDba, OracleEncryption.Required);
        var network = Network("orders") with { EngineId = "oracle", Port = 1521, Database = "ORCL", Oracle = sid };

        var saved = await _core.Library.SaveAsync(network, ConnectionSecrets.None);
        var kept = await _core.Library.SaveAsync(saved with { Oracle = null }, ConnectionSecrets.None);
        var other = await _core.Library.SaveAsync(Network("shop"), ConnectionSecrets.None);

        Assert.Equal(sid, saved.Oracle);
        Assert.Equal("ORCL", saved.Database);
        Assert.Equal(sid, kept.Oracle);
        Assert.Null(other.Oracle);
    }

    [Fact]
    public async Task LocalOnlyIsKeptByASaveThatLeavesItAndChangedFromTheList()
    {
        var library = _core.Library;

        var added = await library.SaveAsync(Network("shop") with { LocalOnly = true }, ConnectionSecrets.None);
        var id = added.Id!.Value;
        await library.SaveAsync(added with { Name = "shop (prod)" }, ConnectionSecrets.None);
        var plain = await library.SaveAsync(Network("crm"), ConnectionSecrets.None);
        var kept = await library.GetSnapshotAsync();
        await library.SetLocalOnlyAsync([id, plain.Id!.Value], false);
        var snapshot = await library.GetSnapshotAsync();

        Assert.Null(added.LocalOnly);
        Assert.True(kept.Connections.Single(connection => connection.Id == id).LocalOnly);
        Assert.False(kept.Connections.Single(connection => connection.Id == plain.Id).LocalOnly);
        Assert.All(snapshot.Connections, connection => Assert.False(connection.LocalOnly));
        await Assert.ThrowsAsync<TableProException>(() => library.SetLocalOnlyAsync([Guid.NewGuid()], true));
    }

    [Fact]
    public async Task ASavedSqliteFileConnectsAndBecomesRecent()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var library = _core.Library;
        var saved = await library.SaveAsync(
            new SavedConnection(null, "app", "sqlite", string.Empty, 0, database.Path, string.Empty, TlsSettings.Disabled),
            ConnectionSecrets.None);

        await _core.TestConnectionAsync(saved, ConnectionSecrets.None, cancellationToken: cancellationToken);
        await using var session = await _core.ConnectAsync(saved.Id!.Value, cancellationToken: cancellationToken);
        var objects = await session.GetObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);
        var browse = await session.ReadTablePageAsync(new TableName(null, "people"), null, null, 100, cancellationToken: cancellationToken);
        using var run = browse.Run;
        var outcome = await run.Completion;
        using var rows = run.GetResultSet(0);
        var snapshot = await library.GetSnapshotAsync();

        Assert.Contains(objects, entry => entry.Name == "people");
        Assert.IsType<QueryOutcome.Completed>(outcome);
        Assert.NotNull(rows);
        Assert.Equal(SqliteDatabase.PeopleRows, rows.RowCount);
        Assert.Equal(3, browse.VisibleColumns);
        Assert.Equal([saved.Id.Value], snapshot.Recent);
        Assert.NotNull(snapshot.Connections[0].LastOpened);
    }

    [Fact]
    public async Task ATypedPasswordToKeepIsStoredOnceItLogsIn()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var saved = await _core.Library.SaveAsync(
            new SavedConnection(null, "app", "sqlite", string.Empty, 0, database.Path, string.Empty, TlsSettings.Disabled),
            ConnectionSecrets.None);
        var typed = new ConnectionSecrets(DatabasePassword: "typed");

        await using var session = await _core.ConnectAsync(
            saved.Id!.Value, typed, keep: typed, cancellationToken: cancellationToken);

        Assert.Equal("typed", _secrets.Load(saved.Id.Value, SecretKind.DatabasePassword));
    }

    [Fact]
    public async Task ALoginWithNoSavedPasswordFailsByCode()
    {
        var saved = await _core.Library.SaveAsync(Network("shop") with { Host = "127.0.0.1", Port = 1 }, ConnectionSecrets.None);

        var error = await Assert.ThrowsAsync<TableProException>(
            () => _core.ConnectAsync(saved.Id!.Value, cancellationToken: TestContext.Current.CancellationToken));

        Assert.Equal("keyring.secret_not_stored", error.Code);
        Assert.Equal(SecretKind.DatabasePassword, error.Error.Secret);
    }

    [Fact]
    public async Task ATagGoesOnSeveralConnectionsAndARenameReachesThemAll()
    {
        var library = _core.Library;
        var one = await library.SaveAsync(Network("one"), ConnectionSecrets.None);
        var two = await library.SaveAsync(Network("two"), ConnectionSecrets.None);

        var tag = await library.CreateTagAsync("prod", "red");
        await library.TagAsync([one.Id!.Value, two.Id!.Value], tag.Id, tagged: true);
        await library.UpdateTagAsync(tag.Id, "production", "orange");
        await library.TagAsync([one.Id.Value], tag.Id, tagged: false);
        var snapshot = await library.GetSnapshotAsync();

        Assert.Equal([new ConnectionTag(tag.Id, "production", "orange")], snapshot.Tags);
        Assert.Empty(snapshot.Connections.Single(connection => connection.Name == "one").Tags);
        Assert.Equal([tag.Id], snapshot.Connections.Single(connection => connection.Name == "two").Tags);

        await library.DeleteTagAsync(tag.Id);
        Assert.All((await library.GetSnapshotAsync()).Connections, connection => Assert.Empty(connection.Tags));
    }

    [Fact]
    public async Task AGroupsColourIsSetTakenOffAndAnUnknownOneRefused()
    {
        var library = _core.Library;
        var work = await library.CreateGroupAsync("Work", null);

        await library.SetGroupColorAsync(work.Id, "teal");
        var teal = (await library.GetSnapshotAsync()).Groups.Single().Color;
        var refused = await Assert.ThrowsAsync<TableProException>(() => library.SetGroupColorAsync(work.Id, "mauve"));
        await library.SetGroupColorAsync(work.Id, null);
        var none = (await library.GetSnapshotAsync()).Groups.Single().Color;

        Assert.Equal("teal", teal);
        Assert.Equal("library.unknown_color", refused.Error.Code);
        Assert.Null(none);
    }

    [Fact]
    public void JumpHostsAreCheckedAsAConnectReadsThem()
    {
        TableProCore.CheckJumpHosts(string.Empty);
        TableProCore.CheckJumpHosts("ops@jump1:2200, bastion");

        var refused = Assert.Throws<TableProException>(() => TableProCore.CheckJumpHosts("jump1,,jump2"));

        Assert.Equal("ssh.invalid_destination", refused.Error.Code);
    }

    [Fact]
    public async Task ARenameAndADropChangeOnlyWhatTheyName()
    {
        var library = _core.Library;
        var work = await library.CreateGroupAsync("Work", null);
        var staging = await library.CreateGroupAsync("Staging", null);
        var a = await library.SaveAsync(Network("a"), ConnectionSecrets.None);
        var b = await library.SaveAsync(Network("b"), ConnectionSecrets.None);

        await library.RenameAsync(a.Id!.Value, "orders");
        await library.MoveToGroupAsync([b.Id!.Value], work.Id);
        await library.MoveToGroupAsync([a.Id.Value], work.Id, before: b.Id.Value);
        await library.MoveGroupsAsync([staging.Id], work.Id);
        await library.AddFavoritesAsync([a.Id.Value, b.Id.Value]);
        await library.AddFavoritesAsync([b.Id.Value], before: a.Id.Value);
        var snapshot = await library.GetSnapshotAsync();

        Assert.Equal(["orders", "b"], snapshot.Connections.Select(connection => connection.Name));
        Assert.All(snapshot.Connections, connection => Assert.Equal(work.Id, connection.GroupId));
        Assert.Equal("shop", snapshot.Connections[0].Database);
        Assert.Equal(work.Id, snapshot.Groups.Single(group => group.Name == "Staging").ParentId);
        Assert.Equal([b.Id.Value, a.Id.Value], snapshot.Favorites);

        await library.RemoveFavoritesAsync([b.Id.Value]);
        Assert.Equal([a.Id.Value], (await library.GetSnapshotAsync()).Favorites);
    }

    [Fact]
    public void AConnectionUrlFillsTheFormFields()
    {
        var parsed = TableProCore.ParseConnectionUrl("postgresql://app:p%40ss@db.example.com:6543/shop?sslmode=require");

        Assert.Equal("postgres", parsed.EngineId);
        Assert.Equal("db.example.com", parsed.Host);
        Assert.Equal(6543, parsed.Port);
        Assert.Equal("app", parsed.UserName);
        Assert.Equal("p@ss", parsed.Password);
        Assert.Equal("shop", parsed.Database);
        Assert.Equal(TlsMode.Require, parsed.TlsMode);
        Assert.Equal(TlsMode.Strict, TableProCore.ParseConnectionUrl("sqlserver://db.example.com/sales?encrypt=strict").TlsMode);
        Assert.Equal(
            "url.unknown_scheme",
            Assert.Throws<TableProException>(() => TableProCore.ParseConnectionUrl("ftp://example.com")).Code);
        var ca = OperatingSystem.IsWindows() ? "C:/certs/rds.pem" : "/certs/rds.pem";
        var rooted = TableProCore.ParseConnectionUrl($"postgresql://db.example.com/shop?sslmode=require&sslrootcert={ca}");
        Assert.Equal(TlsMode.VerifyFull, rooted.TlsMode);
        Assert.Equal(ca, rooted.CaFile);
        Assert.Equal(
            "url.settings_unsupported",
            Assert.Throws<TableProException>(() => TableProCore.ParseConnectionUrl("mongodb+srv://u:p@cluster0.example.net/")).Code);
    }

    [Fact]
    public async Task RecordedTypeSurvivesSaveAndClearsWhenDriverChanges()
    {
        var library = _core.Library;
        var maria = new SavedConnection(
            null, "local-maria", "mysql", "localhost", 3306, "app", "root", TlsSettings.Disabled)
        {
            RecordedType = "MariaDB",
        };

        var saved = await library.SaveAsync(maria, ConnectionSecrets.None);
        Assert.Equal("MariaDB", saved.RecordedType);

        // Editing without specifying RecordedType keeps it on the same driver.
        var edited = await library.SaveAsync(saved with { Name = "local-maria-2", RecordedType = null }, ConnectionSecrets.None);
        Assert.Equal("MariaDB", edited.RecordedType);

        // Reading back through a snapshot preserves it.
        var listed = (await library.GetSnapshotAsync()).Connections.Single(connection => connection.Id == saved.Id);
        Assert.Equal("MariaDB", listed.RecordedType);

        // Switching driver clears it.
        var switched = await library.SaveAsync(edited with { EngineId = "postgres", Port = 5432, RecordedType = null }, ConnectionSecrets.None);
        Assert.Null(switched.RecordedType);
    }

    [Fact]
    public void ACoreWithoutAStorageDirectoryHasNoLibrary()
    {
        using var core = TableProCore.Create(new HostConfiguration("test"), new MemorySecretStore());

        Assert.Equal("ffi.no_storage", Assert.Throws<TableProException>(() => core.Library).Code);
    }
}
