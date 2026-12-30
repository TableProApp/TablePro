using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ConnectionDraftTests
{
    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, [])
    {
        SupportsClientIdentity = true,
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyFull],
        DefaultTlsMode = TlsMode.Prefer,
        ServerNameOverride = ServerNameOverride.AnyRoute,
    };
    private static readonly DatabaseEngine MySql = new("mysql", "MySQL", DataModel.Relational, 3306, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyFull],
        DefaultTlsMode = TlsMode.Prefer,
        ServerNameOverride = ServerNameOverride.SshForwardOnly,
        DatabaseRequired = true,
    };
    private static readonly DatabaseEngine ClickHouse = new("clickhouse", "ClickHouse", DataModel.Relational, 8123, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Require, TlsMode.VerifyFull],
        DefaultTlsMode = TlsMode.Disable,
        TlsPorts = [443, 8443],
    };
    private static readonly DatabaseEngine Sqlite = new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite", "db"])
    {
        OpensEncryptedFiles = true,
    };
    private static readonly DatabaseEngine DuckDb = new("duckdb", "DuckDB", DataModel.Relational, null, ["duckdb"])
    {
        OffersFileAccess = true,
    };

    private static readonly DatabaseEngine Oracle = new("oracle", "Oracle", DataModel.Relational, 1521, [])
    {
        DatabaseRequired = true,
        OffersOracleLogin = true,
    };

    private static string AbsolutePath(string name) =>
        Path.Combine(Path.GetPathRoot(Path.GetTempPath())!, "data", name);

    [Fact]
    public void ARenameLeavesAConnectUnderWayAndAnythingItReadsStartsItOver()
    {
        var before = new SavedConnection(
            Guid.NewGuid(), "shop", "postgres", "db.example.com", 5432, "shop", "app", TlsSettings.Disabled,
            Ssh: new SshSettings("bastion", 22, "me", ["jump"], SshAuthMethod.Agent));
        var renamed = before with
        {
            Name = "shop (prod)",
            Color = "red",
            GroupId = Guid.NewGuid(),
            LastOpened = DateTimeOffset.UnixEpoch,
            Tags = [Guid.NewGuid()],
            AiPolicy = AiPolicy.Never,
            ExternalAccess = ExternalAccess.Blocked,
            LocalOnly = true,
            Ssh = before.Ssh! with { JumpHosts = ["jump"] },
        };

        Assert.False(ConnectionDraft.ChangesConnect(before, renamed));
        Assert.True(ConnectionDraft.ChangesConnect(before, before with { SafeMode = SafeMode.ReadOnly }));
        Assert.True(ConnectionDraft.ChangesConnect(before, before with { Host = "db2.example.com" }));
        Assert.True(ConnectionDraft.ChangesConnect(before, before with { Tls = new TlsSettings(TlsMode.Require) }));
        Assert.True(ConnectionDraft.ChangesConnect(before, before with { QueryTimeoutSeconds = 30 }));
        var otherJump = before with { Ssh = before.Ssh! with { JumpHosts = ["other"] } };
        Assert.True(ConnectionDraft.ChangesConnect(before, otherJump));
        Assert.True(ConnectionDraft.ChangesConnect(before, before with { Ssh = null }));
    }

    [Fact]
    public void LocalOnlyGoesWithASaveOnlyOnceTheFormChangedItSoAListExclusionStands()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "shop", "postgres", "db", 5432, "app", "user", TlsSettings.Disabled) { LocalOnly = true };
        var draft = ConnectionDraft.From(saved, Postgres);
        var fresh = ConnectionDraft.New(Postgres);
        fresh.Host = "db";

        Assert.True(draft.LocalOnly);
        Assert.Null(draft.ToConnection().LocalOnly);
        Assert.Null(fresh.ToConnection().LocalOnly);

        draft.LocalOnly = false;
        fresh.LocalOnly = true;
        Assert.False(draft.ToConnection().LocalOnly);
        Assert.True(fresh.ToConnection().LocalOnly);
    }

    [Fact]
    public void LocalOnlyIsOfferedWhileTableProSyncSyncsAndNeverForATeamsCopy()
    {
        Assert.True(ConnectionDraft.OffersLocalOnly(SyncProvider.TableProSync, teamCopy: false));
        Assert.False(ConnectionDraft.OffersLocalOnly(SyncProvider.TableProSync, teamCopy: true));
        Assert.False(ConnectionDraft.OffersLocalOnly(SyncProvider.Off, teamCopy: false));
    }

    [Fact]
    public void JumpHostsShowAsOneListAndAnEditedListIsSavedAsOneEntry()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "Server", "postgres", "db", 5432, "app", "user", TlsSettings.Disabled,
            Ssh: new SshSettings("bastion", 22, "ops", ["ops@jump1:2200", "jump2"], SshAuthMethod.Agent));
        var draft = ConnectionDraft.From(saved, Postgres);

        Assert.Equal("ops@jump1:2200, jump2", draft.JumpHosts);

        draft.JumpHosts = " jump3, jump4 ";
        Assert.Equal(["jump3, jump4"], draft.ToConnection().Ssh!.JumpHosts);
        Assert.True(ConnectionDraft.ChangesConnect(saved, draft.ToConnection()));

        draft.JumpHosts = "  ";
        Assert.Empty(draft.ToConnection().Ssh!.JumpHosts);
    }

    [Fact]
    public void AUrlStartsANewConnectionFilledAsTheEngineChooserFillsIt()
    {
        var url = new ParsedConnectionUrl("postgres", "db.example.com", null, "app", "secret", "shop", TlsMode.Require);

        var draft = ConnectionDraft.FromUrl(url, Postgres);

        Assert.True(draft.IsNew);
        Assert.Equal("postgres", draft.EngineId);
        Assert.Equal("db.example.com", draft.Host);
        Assert.Equal("5432", draft.Port);
        Assert.Equal("app", draft.UserName);
        Assert.Equal("secret", draft.Password);
        Assert.Equal("shop", draft.Database);
        Assert.Equal(TlsMode.Require, draft.TlsMode);
        Assert.Equal("shop@db.example.com", draft.SuggestedName());
    }

    [Fact]
    public void AFileUrlStartsAFileConnectionOnItsPath()
    {
        var path = AbsolutePath("shop.sqlite");
        var draft = ConnectionDraft.FromUrl(new ParsedConnectionUrl("sqlite", string.Empty, null, string.Empty, null, path, null), Sqlite);

        Assert.True(draft.IsFileEngine);
        Assert.Equal(path, draft.Database);
        Assert.Empty(draft.Validate());
    }

    [Fact]
    public void EditingKeepsTheSshJumpRouteAndSavedKeyPassphrase()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "Server", "postgres", "db", 5432, "app", "user", TlsSettings.Disabled,
            Ssh: new SshSettings("bastion", 22, "ops", ["jump1", "jump2"],
                SshAuthMethod.PrivateKey, @"C:\id_ed25519", KeyHasPassphrase: true));
        var draft = ConnectionDraft.From(saved, Postgres);
        draft.Name = "Renamed";

        var ssh = Assert.IsType<SshSettings>(draft.ToConnection().Ssh);

        Assert.Equal(saved.Ssh!.JumpHosts, ssh.JumpHosts);
        Assert.True(ssh.KeyHasPassphrase);
        draft.SshKeyPath = @"C:\another_key";
        Assert.False(draft.ToConnection().Ssh!.KeyHasPassphrase);
    }

    [Fact]
    public void ANewNetworkConnectionStartsAtLocalhostOnTheEnginesPort()
    {
        var draft = ConnectionDraft.New(Postgres);

        Assert.True(draft.IsNew);
        Assert.False(draft.IsFileEngine);
        Assert.Equal("localhost", draft.Host);
        Assert.Equal("5432", draft.Port);
        Assert.Empty(draft.Validate());
    }

    [Fact]
    public void EachBrokenFieldIsNamed()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.Host = " ";
        draft.Port = "70000";
        draft.UseSsh = true;
        draft.SshPort = "ssh";
        draft.SshAuth = SshAuthMethod.PrivateKey;
        draft.TlsMode = TlsMode.Require;
        draft.ClientCertificate = "client.pem";
        draft.Timeout = "soon";

        var errors = draft.Validate();

        Assert.Equal(
            [
                new FieldError(FormField.Host, FieldProblem.Required),
                new FieldError(FormField.Port, FieldProblem.OutOfRange),
                new FieldError(FormField.SshHost, FieldProblem.Required),
                new FieldError(FormField.SshPort, FieldProblem.NotANumber),
                new FieldError(FormField.SshKey, FieldProblem.Required),
                new FieldError(FormField.ClientKey, FieldProblem.Required),
                new FieldError(FormField.Timeout, FieldProblem.NotANumber),
            ],
            errors);
    }

    [Fact]
    public void OnlyAnEngineThatNeedsADatabaseRequiresOne()
    {
        var required = new FieldError(FormField.Database, FieldProblem.Required);
        var fresh = ConnectionDraft.New(MySql);
        var empty = fresh.Validate();
        fresh.Database = " ";
        var blank = fresh.Validate();
        fresh.Database = "shop";
        var saved = new SavedConnection(
            Guid.NewGuid(), "shop", "mysql", "db", 3306, string.Empty, "app", TlsSettings.Disabled);
        var fromUrl = ConnectionDraft.New(Postgres);
        fromUrl.Apply(new ParsedConnectionUrl("mysql", "db", null, "app", null, string.Empty, null), MySql);

        Assert.Equal([required], empty);
        Assert.Equal([required], blank);
        Assert.Empty(fresh.Validate());
        Assert.Equal([required], ConnectionDraft.From(saved, MySql).Validate());
        Assert.Equal([required], fromUrl.Validate());
        Assert.Empty(ConnectionDraft.New(Postgres).Validate());
    }

    [Fact]
    public void AnEditToAnyFieldIsSomethingACloseWouldLose()
    {
        var edits = new Dictionary<string, Action<ConnectionDraft>>
        {
            ["Name"] = draft => draft.Name = "other",
            ["Host"] = draft => draft.Host = "other",
            ["Port"] = draft => draft.Port = "x",
            ["Database"] = draft => draft.Database = "other",
            ["User name"] = draft => draft.UserName = "other",
            ["Authentication"] = draft => draft.AuthMode = AuthMode.Integrated,
            ["Password"] = draft => draft.Password = "other",
            ["SSH"] = draft => draft.UseSsh = true,
            ["SSH host"] = draft => draft.SshHost = "other",
            ["SSH port"] = draft => draft.SshPort = "x",
            ["SSH user name"] = draft => draft.SshUserName = "other",
            ["SSH authentication"] = draft => draft.SshAuth = SshAuthMethod.Password,
            ["SSH key"] = draft => draft.SshKeyPath = "other",
            ["SSH password"] = draft => draft.SshPassword = "other",
            ["Jump hosts"] = draft => draft.JumpHosts = "other",
            ["TLS mode"] = draft => draft.TlsMode = TlsMode.VerifyFull,
            ["CA file"] = draft => draft.CaFile = "other",
            ["Server name"] = draft => draft.ServerName = "other",
            ["Client certificate"] = draft => draft.ClientCertificate = "other",
            ["Client key"] = draft => draft.ClientKey = "other",
            ["Safe Mode"] = draft => draft.SafeMode = SafeMode.ReadOnly,
            ["AI policy"] = draft => draft.AiPolicy = AiPolicy.Never,
            ["External access"] = draft => draft.ExternalAccess = ExternalAccess.Blocked,
            ["Local only"] = draft => draft.LocalOnly = true,
            ["File access"] = draft => draft.AllowsFileAccess = true,
            ["Query timeout"] = draft => draft.Timeout = "x",
            ["Connect timeout"] = draft => draft.ConnectTimeout = "x",
            ["Color"] = draft => draft.Color = "red",
        };

        foreach (var (field, edit) in edits)
        {
            var opened = ConnectionDraft.New(Postgres);
            var typed = ConnectionDraft.New(Postgres);
            Assert.True(typed.HoldsTheSameAs(opened), field);

            edit(typed);

            Assert.False(typed.HoldsTheSameAs(opened), field);
        }
    }

    [Fact]
    public void AFieldPutBackAsItWasLosesNothing()
    {
        var opened = ConnectionDraft.New(Postgres);
        var typed = ConnectionDraft.New(Postgres);

        typed.Host = "db.example.com";
        typed.Host = opened.Host;

        Assert.True(typed.HoldsTheSameAs(opened));
    }

    [Theory]
    [InlineData(SshAuthMethod.Password, true)]
    [InlineData(SshAuthMethod.PrivateKey, false)]
    [InlineData(SshAuthMethod.Agent, false)]
    public void OnlyAConnectionSavedWithAnSshPasswordKeepsOne(SshAuthMethod saved, bool keeps)
    {
        var connection = new SavedConnection(
            Guid.NewGuid(), "shop", "postgres", "db", 5432, "shop", "app", TlsSettings.Disabled,
            Ssh: new SshSettings("bastion", 22, "ops", [], saved));
        var draft = ConnectionDraft.From(connection, Postgres);
        draft.SshAuth = SshAuthMethod.Password;

        Assert.Equal(keeps, draft.KeepsSshPassword);
        Assert.False(ConnectionDraft.From(connection with { Ssh = null }, Postgres).KeepsSshPassword);
        Assert.False(ConnectionDraft.New(Postgres).KeepsSshPassword);
    }

    [Fact]
    public void AFileEngineNeedsAFullPath()
    {
        var draft = ConnectionDraft.New(Sqlite);
        var empty = draft.Validate();
        draft.Database = "app.sqlite";
        var relative = draft.Validate();
        draft.Database = AbsolutePath("app.sqlite");

        Assert.Equal([new FieldError(FormField.File, FieldProblem.Required)], empty);
        Assert.Equal([new FieldError(FormField.File, FieldProblem.NotAbsolute)], relative);
        Assert.Empty(draft.Validate());
        Assert.Equal("app", draft.ToConnection().Name);
    }

    // The core would read the surrogate as U+FFFD, a name for another file.
    [Fact]
    public void AFileWhoseNameHoldsALoneSurrogateIsRefused()
    {
        var draft = ConnectionDraft.New(DuckDb);
        draft.Database = AbsolutePath("shop\uD83D.duckdb");
        var lone = draft.Validate();
        draft.Database = "shop\uDE00.duckdb";
        var relative = draft.Validate();
        draft.Database = AbsolutePath("shop\uD83D\uDE00.duckdb");

        Assert.Equal([new FieldError(FormField.File, FieldProblem.NotText)], lone);
        Assert.Equal([new FieldError(FormField.File, FieldProblem.NotText)], relative);
        Assert.Empty(draft.Validate());
    }

    [Fact]
    public void AKeyOrCertificateWhoseNameHoldsALoneSurrogateIsRefused()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.UseSsh = true;
        draft.SshHost = "bastion";
        draft.SshAuth = SshAuthMethod.PrivateKey;
        draft.SshKeyPath = AbsolutePath("id\uD83D");
        draft.TlsMode = TlsMode.VerifyFull;
        draft.CaFile = AbsolutePath("ca\uDE00.pem");
        draft.ClientCertificate = AbsolutePath("client\uD83D.pem");
        draft.ClientKey = AbsolutePath("client\uD83D.key");
        var lone = draft.Validate();
        draft.SshKeyPath = AbsolutePath("id\uD83D\uDE00");
        draft.CaFile = AbsolutePath("ca.pem");
        draft.ClientCertificate = AbsolutePath("client.pem");
        draft.ClientKey = AbsolutePath("client.key");

        Assert.Equal(
            [
                new FieldError(FormField.SshKey, FieldProblem.NotText),
                new FieldError(FormField.CaFile, FieldProblem.NotText),
                new FieldError(FormField.ClientCertificate, FieldProblem.NotText),
                new FieldError(FormField.ClientKey, FieldProblem.NotText),
            ],
            lone);
        Assert.Empty(draft.Validate());
    }

    [Fact]
    public void AConnectTimeoutTakesOneToSixHundredSecondsAndEmptyLeavesTheCoresBounds()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.Host = "db";
        draft.Port = "5432";

        var empty = draft.ToConnection().ConnectTimeoutSeconds;
        draft.ConnectTimeout = "0";
        var zero = draft.Validate();
        draft.ConnectTimeout = "601";
        var over = draft.Validate();
        draft.ConnectTimeout = "soon";
        var text = draft.Validate();
        draft.ConnectTimeout = " 600 ";
        var most = draft.Validate();

        Assert.Null(empty);
        Assert.Equal([new FieldError(FormField.ConnectTimeout, FieldProblem.OutOfRange)], zero);
        Assert.Equal([new FieldError(FormField.ConnectTimeout, FieldProblem.OutOfRange)], over);
        Assert.Equal([new FieldError(FormField.ConnectTimeout, FieldProblem.NotANumber)], text);
        Assert.Empty(most);
        Assert.Equal(600, draft.ToConnection().ConnectTimeoutSeconds);
    }

    [Fact]
    public void AFileEngineKeepsItsTimeoutsAndChecksThem()
    {
        var draft = ConnectionDraft.New(Sqlite);
        draft.Database = AbsolutePath("app.sqlite");
        draft.Timeout = "30";
        draft.ConnectTimeout = "5";

        var saved = draft.ToConnection();
        draft.ConnectTimeout = "900";

        Assert.Equal((30, 5), (saved.QueryTimeoutSeconds, saved.ConnectTimeoutSeconds));
        Assert.Equal([new FieldError(FormField.ConnectTimeout, FieldProblem.OutOfRange)], draft.Validate());
        Assert.True(ConnectionDraft.ChangesConnect(saved, saved with { ConnectTimeoutSeconds = 10 }));
    }

    [Fact]
    public void ANewDuckDbConnectionKeepsToItsFileUntilAllowedAndTheChangeReachesAConnect()
    {
        var draft = ConnectionDraft.New(DuckDb);
        draft.Database = AbsolutePath("shop.duckdb");

        var kept = draft.ToConnection();
        draft.AllowsFileAccess = true;
        var allowed = draft.ToConnection();

        Assert.False(kept.AllowsFileAccess);
        Assert.True(allowed.AllowsFileAccess);
        Assert.True(ConnectionDraft.From(allowed, DuckDb).AllowsFileAccess);
        Assert.True(ConnectionDraft.ChangesConnect(kept, allowed));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void AnEditThatLeavesFileAccessAloneSendsNoChoice(bool allowed)
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "shop", "duckdb", string.Empty, 0, AbsolutePath("shop.duckdb"), string.Empty, TlsSettings.Disabled)
        {
            AllowsFileAccess = allowed,
        };
        var renaming = ConnectionDraft.From(saved, DuckDb);
        var changing = ConnectionDraft.From(saved, DuckDb);

        renaming.Name = "store";
        changing.AllowsFileAccess = !allowed;
        var moving = ConnectionDraft.From(saved, DuckDb);
        moving.Database = AbsolutePath("other.duckdb");

        Assert.Null(renaming.ToConnection().AllowsFileAccess);
        Assert.False(ConnectionDraft.ChangesConnect(saved, renaming.ToConnection()));
        Assert.Equal(!allowed, changing.ToConnection().AllowsFileAccess);
        Assert.True(ConnectionDraft.ChangesConnect(saved, changing.ToConnection()));
        Assert.False(moving.ToConnection().AllowsFileAccess);
    }

    [Fact]
    public void FileAccessIsGivenToOneFile()
    {
        var allowedFirst = ConnectionDraft.New(DuckDb);
        allowedFirst.AllowsFileAccess = true;
        allowedFirst.Database = AbsolutePath("shop.duckdb");
        var draft = ConnectionDraft.AllowingFileAccess(AbsolutePath("shop.duckdb"), DuckDb, SafeMode.ReadOnly);

        draft.Database = AbsolutePath("shop.duckdb");
        var same = draft.AllowsFileAccess;
        draft.Database = AbsolutePath("shop.duckdb") + "\u00a0";
        var other = draft.AllowsFileAccess;
        draft.AllowsFileAccess = true;

        Assert.False(allowedFirst.AllowsFileAccess);
        Assert.True(same);
        Assert.False(other);
        Assert.True(draft.ToConnection().AllowsFileAccess);
    }

    [Theory]
    [InlineData("\u00a0")]
    [InlineData(" ")]
    public void AFilePathKeepsTheSpacesAroundIt(string space)
    {
        var path = AbsolutePath("shop.duckdb") + space;
        var draft = ConnectionDraft.AllowingFileAccess(path, DuckDb, SafeMode.ReadOnly);
        var server = ConnectionDraft.New(Postgres);
        server.Database = " shop" + space;

        Assert.Empty(draft.Validate());
        var saved = draft.ToConnection();
        Assert.Equal(path, saved.Database);
        Assert.True(saved.AllowsFileAccess);
        var opened = ConnectionDraft.From(saved, DuckDb);
        Assert.True(opened.AllowsFileAccess);
        Assert.Equal(path, opened.ToConnection().Database);
        Assert.Null(opened.ToConnection().AllowsFileAccess);
        Assert.Equal("shop", server.ToConnection().Database);
    }

    [Fact]
    public void AnEditNamesTheFileItWasFilledWithAndANewConnectionNone()
    {
        var path = AbsolutePath("shop.duckdb");
        var saved = new SavedConnection(
            Guid.NewGuid(), "shop", "duckdb", string.Empty, 0, path, string.Empty, TlsSettings.Disabled)
        {
            AllowsFileAccess = false,
        };
        var draft = ConnectionDraft.From(saved, DuckDb);
        draft.Name = "store";
        var renamed = draft.ToConnection();
        draft.Database = AbsolutePath("other.duckdb");
        var fresh = ConnectionDraft.New(DuckDb);
        fresh.Database = path;

        Assert.Equal((path, path), (renamed.Database, renamed.EditedFrom));
        Assert.Equal((draft.Database, path), (draft.ToConnection().Database, draft.ToConnection().EditedFrom));
        Assert.Null(fresh.ToConnection().EditedFrom);
        Assert.False(ConnectionDraft.ChangesConnect(saved, renamed));
    }

    [Fact]
    public void AnEngineWithoutTheChoiceSavesNoFileAccess()
    {
        var file = ConnectionDraft.AllowingFileAccess(AbsolutePath("app.sqlite"), Sqlite, SafeMode.ReadOnly);
        var server = ConnectionDraft.New(Postgres);
        server.AllowsFileAccess = true;

        Assert.False(file.AllowsFileAccess);
        Assert.Null(file.ToConnection().AllowsFileAccess);
        Assert.Null(server.ToConnection().AllowsFileAccess);
    }

    [Fact]
    public void AFileOpenedOnItsOwnBecomesANewConnectionThatMayReachOtherFiles()
    {
        var path = AbsolutePath("shop.duckdb");

        var draft = ConnectionDraft.AllowingFileAccess(path, DuckDb, SafeMode.ReadOnly);
        var saved = draft.ToConnection();

        Assert.True(draft.IsNew);
        Assert.Equal((path, "shop", true), (saved.Database, saved.Name, saved.AllowsFileAccess));
        Assert.Equal(SafeMode.ReadOnly, saved.SafeMode);
    }

    [Fact]
    public void TheFormRoundTripsASavedConnection()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "prod", "postgres", "db.example.com", 6543, "shop", "app",
            new TlsSettings(TlsMode.VerifyFull, CaFile: @"C:\ca.pem"),
            SafeMode.ConfirmWrites,
            Ssh: new SshSettings("bastion", 2222, "ops", [], SshAuthMethod.PrivateKey, @"C:\id_ed25519"),
            QueryTimeoutSeconds: 30,
            Color: "red",
            GroupId: Guid.NewGuid())
        {
            ConnectTimeoutSeconds = 45,
        };

        var draft = ConnectionDraft.From(saved, Postgres);
        var back = draft.ToConnection();

        Assert.Equal(saved.Id, back.Id);
        Assert.Equal(saved with { Ssh = null }, back with { Ssh = null });
        Assert.Equal(saved.Ssh!.Host, back.Ssh!.Host);
        Assert.Equal(saved.Ssh.Port, back.Ssh.Port);
        Assert.Equal(saved.Ssh.KeyPath, back.Ssh.KeyPath);
        Assert.Equal(SshAuthMethod.PrivateKey, back.Ssh.Auth);
    }

    [Fact]
    public void TheExternalClientsLevelIsSavedOnlyWhenTheFormChangesIt()
    {
        var stored = new SavedConnection(
            Guid.NewGuid(), "prod", "postgres", "db.example.com", 5432, "shop", "app", TlsSettings.Disabled)
        {
            ExternalAccess = ExternalAccess.ReadWrite,
        };
        var fresh = ConnectionDraft.New(Postgres);

        var untouched = ConnectionDraft.From(stored, Postgres);
        var changed = ConnectionDraft.From(stored, Postgres);
        changed.ExternalAccess = ExternalAccess.Blocked;
        var unread = ConnectionDraft.From(stored with { ExternalAccess = null }, Postgres);

        Assert.Equal(ExternalAccess.ReadWrite, untouched.ExternalAccess);
        Assert.Equal(ExternalAccess.ReadWrite, untouched.ToConnection().ExternalAccess);
        Assert.Equal(ExternalAccess.Blocked, changed.ToConnection().ExternalAccess);
        Assert.Equal(ExternalAccess.ReadOnly, unread.ExternalAccess);
        Assert.Null(unread.ToConnection().ExternalAccess);
        Assert.Equal(ExternalAccess.ReadOnly, fresh.ExternalAccess);
        Assert.Null(fresh.ToConnection().ExternalAccess);
    }

    [Fact]
    public void StrictAndIntegratedAuthenticationSurviveEditing()
    {
        var engine = new DatabaseEngine("mssql", "SQL Server", DataModel.Relational, 1433, [])
        {
            ServerNameOverride = ServerNameOverride.AnyRoute,
        };
        var saved = new SavedConnection(
            Guid.NewGuid(), "prod", "mssql", "127.0.0.1", 1433, "shop", "saved-user",
            new TlsSettings(TlsMode.Strict, CaFile: @"C:\ca.pem", ServerName: "db.example.com"),
            AuthMode: AuthMode.Integrated);

        var draft = ConnectionDraft.From(saved, engine);
        draft.Password = "hidden-password";
        draft.SshPassword = "ssh-password";
        draft.UseSsh = true;
        draft.SshAuth = SshAuthMethod.Password;
        draft.SshHost = "bastion";

        Assert.Equal(saved, draft.ToConnection() with { Ssh = null });
        Assert.Null(draft.Secrets().DatabasePassword);
        Assert.Equal("ssh-password", draft.Secrets().SshPassword);
    }

    [Fact]
    public void AnOracleConnectionKeepsItsLoginAndOtherEnginesSendNone()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "orders", "oracle", "db", 1521, "ORCL", "sys", TlsSettings.Disabled)
        {
            Oracle = new OracleLogin(NamesSid: true, OracleRole.SysDba, OracleEncryption.Required),
        };

        var draft = ConnectionDraft.From(saved, Oracle);
        var untouched = draft.ToConnection();
        draft.NamesSid = false;
        draft.OracleRole = OracleRole.Normal;
        draft.OracleEncryption = OracleEncryption.Requested;
        draft.Database = "orders.example.com";
        var changed = draft.ToConnection();

        Assert.Equal(saved.Oracle, untouched.Oracle);
        Assert.Equal("ORCL", untouched.Database);
        Assert.Equal(new OracleLogin(NamesSid: false, OracleRole.Normal, OracleEncryption.Requested), changed.Oracle);
        Assert.Equal("orders.example.com", changed.Database);
        Assert.True(ConnectionDraft.ChangesConnect(untouched, changed));
        Assert.False(draft.HoldsTheSameAs(ConnectionDraft.From(saved, Oracle)));
        Assert.Null(ConnectionDraft.New(Postgres).ToConnection().Oracle);
    }

    [Fact]
    public void AnOracleConnectionNeedsItsServiceOrSidAndAUrlNamesAService()
    {
        var draft = ConnectionDraft.New(Oracle);
        draft.NamesSid = true;
        var unnamed = draft.Validate();

        draft.Apply(
            new ParsedConnectionUrl("oracle", "db.example.com", null, "app", null, "ORDERS", null), Oracle);

        Assert.Equal([new FieldError(FormField.Database, FieldProblem.Required)], unnamed);
        Assert.False(draft.NamesSid);
        Assert.Equal("1521", draft.Port);
        Assert.Empty(draft.Validate());
    }

    [Fact]
    public void ReturningToPasswordAuthenticationUsesTheEnteredPassword()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.AuthMode = AuthMode.Integrated;
        draft.Password = "entered";
        Assert.Null(draft.Secrets().DatabasePassword);

        draft.AuthMode = AuthMode.Password;
        Assert.Equal("entered", draft.Secrets().DatabasePassword);
    }

    private static readonly DatabaseEngine SqlServer = new("mssql", "SQL Server", DataModel.Relational, 1433, [])
    {
        AuthModes = [AuthMode.Password, AuthMode.Integrated, AuthMode.EntraToken],
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyFull, TlsMode.Strict],
        DefaultTlsMode = TlsMode.VerifyFull,
    };

    private static ConnectionDraft EditOfSqlServer(AuthMode mode) => ConnectionDraft.From(
        new SavedConnection(
            Guid.NewGuid(), "prod", "mssql", "db", 1433, "shop", "app", new TlsSettings(TlsMode.VerifyFull), AuthMode: mode),
        SqlServer);

    [Theory]
    [InlineData("", FieldProblem.Required)]
    [InlineData("  ", FieldProblem.Required)]
    [InlineData("eyJ0 eyJh", FieldProblem.Invalid)]
    [InlineData("eyJ0é", FieldProblem.Invalid)]
    public void AnAccessTokenThatCannotBeSentIsNamedOnItsField(string token, FieldProblem problem)
    {
        var draft = ConnectionDraft.New(SqlServer);
        draft.AuthMode = AuthMode.EntraToken;
        draft.Password = token;

        Assert.Equal([new FieldError(FormField.Token, problem)], draft.Validate());
    }

    [Fact]
    public void AnAccessTokenIsSavedAsThePassword()
    {
        var draft = ConnectionDraft.New(SqlServer);
        draft.AuthMode = AuthMode.EntraToken;
        draft.Password = "eyJ0.eyJh.c2ln\n";

        Assert.Empty(draft.Validate());
        Assert.Equal(AuthMode.EntraToken, draft.ToConnection().AuthMode);
        Assert.Equal(draft.Password, draft.Secrets().DatabasePassword);
    }

    [Theory]
    [InlineData(TlsMode.Disable)]
    [InlineData(TlsMode.Prefer)]
    public void AnAccessTokenNeedsEncryption(TlsMode mode)
    {
        var draft = ConnectionDraft.New(SqlServer);
        draft.AuthMode = AuthMode.EntraToken;
        draft.Password = "eyJ0.eyJh.c2ln";
        draft.TlsMode = mode;

        Assert.Equal([new FieldError(FormField.TlsMode, FieldProblem.Invalid)], draft.Validate());
    }

    [Theory]
    [InlineData(AuthMode.EntraToken, AuthMode.EntraToken, true, null)]
    [InlineData(AuthMode.Password, AuthMode.Password, true, null)]
    [InlineData(AuthMode.Integrated, AuthMode.Password, true, null)]
    [InlineData(AuthMode.Password, AuthMode.Integrated, true, null)]
    [InlineData(AuthMode.EntraToken, AuthMode.Password, false, "")]
    [InlineData(AuthMode.EntraToken, AuthMode.Integrated, false, null)]
    [InlineData(AuthMode.Password, AuthMode.EntraToken, false, "")]
    public void AnEmptyFieldKeepsOnlyASecretOfTheSameKind(AuthMode saved, AuthMode now, bool keeps, string? stored)
    {
        var draft = EditOfSqlServer(saved);
        draft.AuthMode = now;

        Assert.Equal(keeps, draft.KeepsPassword(now));
        Assert.Equal(stored, draft.Secrets().DatabasePassword);
        Assert.Equal(now == AuthMode.EntraToken && !keeps, draft.Validate().Count > 0);
    }

    [Theory]
    [InlineData(TlsMode.VerifyFull, TlsMode.Require)]
    [InlineData(TlsMode.VerifyFull, TlsMode.Disable)]
    [InlineData(TlsMode.Strict, TlsMode.Require)]
    [InlineData(TlsMode.Strict, TlsMode.Disable)]
    public void LeavingCertificateVerificationOmitsInactiveFieldsAndSwitchingBackRestoresThem(TlsMode original, TlsMode mode)
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.TlsMode = original;
        draft.CaFile = AbsolutePath("ca.pem");
        draft.ServerName = "db.example.com";
        draft.ClientCertificate = AbsolutePath("client.pem");
        draft.ClientKey = AbsolutePath("client.key");
        var verified = draft.ToConnection().Tls;

        draft.TlsMode = mode;
        var inactive = draft.ToConnection().Tls;
        Assert.Null(inactive.CaFile);
        Assert.Null(inactive.ServerName);
        Assert.Equal(mode == TlsMode.Disable ? null : verified.ClientCertificate, inactive.ClientCertificate);
        Assert.Equal(mode == TlsMode.Disable ? null : verified.ClientKey, inactive.ClientKey);

        draft.TlsMode = original;
        Assert.Equal(verified, draft.ToConnection().Tls);
    }

    [Fact]
    public void AnInactiveClientIdentityDoesNotBlockValidation()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.TlsMode = TlsMode.Disable;
        draft.ClientCertificate = AbsolutePath("client.pem");
        Assert.Empty(draft.Validate());
        Assert.Null(draft.ToConnection().Tls.ClientCertificate);

        draft.TlsMode = TlsMode.Require;
        Assert.Equal([new FieldError(FormField.ClientKey, FieldProblem.Required)], draft.Validate());
        draft.SupportsClientIdentity = false;
        Assert.Empty(draft.Validate());
        Assert.Null(draft.ToConnection().Tls.ClientCertificate);
    }

    [Fact]
    public void AnEmptyNameTakesOneFromTheTarget()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.Host = "db.example.com";
        draft.Database = "shop";

        Assert.Equal("shop@db.example.com", draft.ToConnection().Name);
    }

    [Fact]
    public void ANewConnectionStoresItsPasswordEvenEmptyAndAnEditKeepsTheStoredOne()
    {
        var fresh = ConnectionDraft.New(Postgres);
        var edited = ConnectionDraft.From(fresh.ToConnection() with { Id = Guid.NewGuid() }, Postgres);
        var retyped = ConnectionDraft.From(fresh.ToConnection() with { Id = Guid.NewGuid() }, Postgres);
        retyped.Password = "new";

        Assert.Equal(string.Empty, fresh.Secrets().DatabasePassword);
        Assert.Null(edited.Secrets().DatabasePassword);
        Assert.Equal("new", retyped.Secrets().DatabasePassword);
        Assert.Equal(ConnectionSecrets.None, ConnectionDraft.New(Sqlite).Secrets());
    }

    [Fact]
    public void AFilesKeyIsStoredAsThePasswordAndAnEmptyFieldKeepsTheStoredOne()
    {
        var fresh = ConnectionDraft.New(Sqlite);
        fresh.Database = AbsolutePath("notes.db");
        fresh.Password = "correct horse";
        var edited = ConnectionDraft.From(fresh.ToConnection() with { Id = Guid.NewGuid() }, Sqlite);

        Assert.Equal(new ConnectionSecrets("correct horse"), fresh.Secrets());
        Assert.Equal("correct horse", fresh.Key);
        Assert.Equal(ConnectionSecrets.None, edited.Secrets());
        Assert.Null(edited.Key);
        edited.Password = "battery staple";
        Assert.Equal(new ConnectionSecrets("battery staple"), edited.Secrets());
        Assert.False(edited.HoldsTheSameAs(ConnectionDraft.From(fresh.ToConnection() with { Id = edited.Id }, Sqlite)));
    }

    [Fact]
    public void AnEngineWithoutEncryptedFilesNeverGetsAPassword()
    {
        var draft = ConnectionDraft.New(DuckDb);
        draft.Password = "left over";

        Assert.Equal(ConnectionSecrets.None, draft.Secrets());
        Assert.Null(draft.Key);
    }

    [Fact]
    public void ANewConnectionStartsOnTheEnginesTlsDefault()
    {
        Assert.Equal(TlsMode.Prefer, ConnectionDraft.New(Postgres).TlsMode);
        Assert.Equal(TlsMode.Disable, ConnectionDraft.New(ClickHouse).TlsMode);
        Assert.False(ConnectionDraft.New(Postgres).TlsModeChosen);
    }

    [Fact]
    public void TheModeFollowsATlsPortUntilTheUserPicksOne()
    {
        var draft = ConnectionDraft.New(ClickHouse);

        draft.Port = "8443";
        draft.FollowTlsDefault(ClickHouse);
        Assert.Equal(TlsMode.VerifyFull, draft.TlsMode);

        draft.Port = "8123";
        draft.FollowTlsDefault(ClickHouse);
        Assert.Equal(TlsMode.Disable, draft.TlsMode);

        draft.TlsMode = TlsMode.Require;
        draft.TlsModeChosen = true;
        draft.Port = "8443";
        draft.FollowTlsDefault(ClickHouse);
        Assert.Equal(TlsMode.Require, draft.TlsMode);
    }

    [Fact]
    public void AModeTheEngineDoesNotOfferRoundsUpRatherThanToAWeakerDefault()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "RDS", "postgres", "db.example.com", 5432, "app", "app",
            new TlsSettings(TlsMode.VerifyCa));
        var draft = ConnectionDraft.From(saved, Postgres);

        draft.FollowTlsDefault(Postgres);

        Assert.Equal(TlsMode.VerifyFull, draft.TlsMode);
        Assert.Equal(TlsMode.VerifyFull, TlsModes.AtLeastIn(TlsMode.VerifyCa, Postgres.SupportedTlsModes));
        Assert.Equal(TlsMode.Require, TlsModes.AtLeastIn(TlsMode.Prefer, ClickHouse.SupportedTlsModes));
    }

    [Fact]
    public void ASavedModeStaysWhenThePortMoves()
    {
        var saved = new SavedConnection(
            Guid.NewGuid(), "Cloud", "clickhouse", "abc.clickhouse.cloud", 8443, "", "default",
            new TlsSettings(TlsMode.VerifyFull));
        var draft = ConnectionDraft.From(saved, ClickHouse);

        draft.Port = "8444";
        draft.FollowTlsDefault(ClickHouse);

        Assert.Equal(TlsMode.VerifyFull, draft.TlsMode);
    }

    [Fact]
    public void AUrlThatNamesNoModeStartsOnTheDefaultForItsPort()
    {
        var draft = ConnectionDraft.New(ClickHouse);

        draft.Apply(new ParsedConnectionUrl("clickhouse", "abc.clickhouse.cloud", 8443, "default", null, "", null), ClickHouse);

        Assert.Equal(TlsMode.VerifyFull, draft.TlsMode);
    }

    [Fact]
    public void AServerNameIsKeptOnlyWhereTheEngineCanCheckIt()
    {
        var draft = ConnectionDraft.New(MySql);
        draft.TlsMode = TlsMode.VerifyFull;
        draft.ServerName = "db.internal";

        Assert.False(draft.ShowsServerName);
        Assert.Null(draft.ToConnection().Tls.ServerName);

        draft.UseSsh = true;
        draft.SshHost = "bastion";
        Assert.True(draft.ShowsServerName);
        Assert.Equal("db.internal", draft.ToConnection().Tls.ServerName);
    }

    [Fact]
    public void AUrlModeTheEngineLacksLeavesItsDefault()
    {
        var draft = ConnectionDraft.New(ClickHouse);

        draft.Apply(new ParsedConnectionUrl("clickhouse", "db.example.com", 8123, "default", null, "", TlsMode.Prefer), ClickHouse);

        Assert.Equal(TlsMode.Disable, draft.TlsMode);
        Assert.False(draft.TlsModeChosen);
    }

    [Fact]
    public void AUrlFillsTheFieldsItNames()
    {
        var draft = ConnectionDraft.New(Postgres);
        draft.Name = "kept";

        draft.Apply(new ParsedConnectionUrl("postgres", "db.example.com", null, "app", "secret", "shop", TlsMode.Require), Postgres);

        Assert.Equal("kept", draft.Name);
        Assert.Equal("db.example.com", draft.Host);
        Assert.Equal("5432", draft.Port);
        Assert.Equal("app", draft.UserName);
        Assert.Equal("secret", draft.Password);
        Assert.Equal("shop", draft.Database);
        Assert.Equal(TlsMode.Require, draft.TlsMode);
    }

    [Fact]
    public void AUrlCarriesItsCertificateSettings()
    {
        var draft = ConnectionDraft.New(Postgres);

        draft.Apply(
            new ParsedConnectionUrl("postgres", "db.example.com", null, "app", null, "shop", TlsMode.VerifyFull, CaFile: @"C:\certs\rds.pem", ServerName: "db.internal"),
            Postgres);

        Assert.Equal(TlsMode.VerifyFull, draft.TlsMode);
        Assert.Equal(@"C:\certs\rds.pem", draft.CaFile);
        Assert.Equal("db.internal", draft.ServerName);
        Assert.Equal(string.Empty, draft.ClientCertificate);
    }
}

public sealed class PastedUrlTests
{
    [Theory]
    [InlineData("postgresql://app@db:5432/shop", "postgresql://app@db:5432/shop")]
    [InlineData("  mysql://root@localhost/app  \r\nsecond line", "mysql://root@localhost/app")]
    [InlineData("\n\nsqlite:///C:/data/shop.db", "sqlite:///C:/data/shop.db")]
    [InlineData("SELECT * FROM t", null)]
    [InlineData("see postgresql://db/shop", null)]
    [InlineData("", null)]
    [InlineData(null, null)]
    public void OnlyAFirstLineNamingASchemeIsAUrl(string? text, string? expected) =>
        Assert.Equal(expected, PastedUrl.In(text));
}
