using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncApprovalItemsTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyCa, TlsMode.VerifyFull],
        ServerNameOverride = ServerNameOverride.AnyRoute,
        SupportsClientIdentity = true,
    };

    private static readonly DatabaseEngine SqlServer = new("mssql", "SQL Server", DataModel.Relational, 1433, [])
    {
        AuthModes = [AuthMode.Password, AuthMode.Integrated, AuthMode.EntraToken],
    };

    private static readonly DatabaseEngine Sqlite = new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite"]);

    private static readonly DatabaseEngine LibSql = new("libsql", "libSQL", DataModel.Relational, 8080, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Require, TlsMode.VerifyFull],
    };

    private static readonly DatabaseEngine TlsOnly = new("tlsonly", "TLS only", DataModel.Relational, 443, [])
    {
        SupportedTlsModes = [TlsMode.VerifyFull],
    };

    private static readonly DatabaseEngine DuckDb = new("duckdb", "DuckDB", DataModel.Relational, null, ["duckdb"]);

    private static readonly DatabaseEngine Oracle = new("oracle", "Oracle", DataModel.Relational, 1521, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Require, TlsMode.VerifyFull],
    };

    // The core's field trust for the fields these cases hold.
    private static readonly ApprovalLookup Lookup = new(
        type => new[] { Postgres, SqlServer, Sqlite, LibSql, TlsOnly, DuckDb, Oracle }.FirstOrDefault(engine =>
            string.Equals(engine.DisplayName, type, StringComparison.OrdinalIgnoreCase)
            || string.Equals(engine.Id, type, StringComparison.OrdinalIgnoreCase)),
        key => key is "databaseUrl" or "duckdbFilePath" or "duckdbHost" or "oracleServiceName",
        TeamReads)
    {
        Server = TeamServers.Open,
    };

    // The core's answer for the members these cases hold.
    private static bool TeamReads(string field, string json) =>
        field is not ("/sshProfileId" or "/sshConfig/privateKeyPath" or "/sslConfig/caCertificatePath" or "/sslConfig/serverName"
            or "/sshConfig/jumpHosts/0/privateKeyPath" or "/sshConfig/jumpHosts/0/zone" or "/additionalFields/zoneHint")
        && (!field.StartsWith("/additionalFields/", StringComparison.Ordinal) || json.StartsWith('"'));

    [Fact]
    public void AChangedTeamConnectionShowsEachValueFromThisPcsToThePulledOne()
    {
        var item = Item(Record("shop", newRecord: false, Field("/host", "\"db.local\"", "\"db.other\"")));

        Assert.Equal("Orders", item.Title);
        Assert.Equal(ApprovalRecordKind.TeamConnection, item.Kind);
        Assert.False(item.IsNew);
        var row = Assert.Single(item.Rows);
        Assert.Equal(ApprovalLabel.Host, row.Label);
        Assert.Equal(new ApprovalValue.Text("db.local"), row.From);
        Assert.Equal(new ApprovalValue.Text("db.other"), row.To);
    }

    [Fact]
    public void ANewRecordShowsOnlyTheValuesThePullSets()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/host", null, "\"db.new\""),
            Field("/username", null, "\"\""),
            Field("/sshProfileId", null, "null"),
            Field("/sslConfig/mode", null, "\"Required\"")));

        Assert.True(item.IsNew);
        Assert.Equal(
            [ApprovalLabel.Type, ApprovalLabel.Host, ApprovalLabel.Encryption], item.Rows.Select(row => row.Label));
        Assert.All(item.Rows, row => Assert.Null(row.From));
    }

    // Approving applies each of them, and a newer build may use one this build doesn't.
    [Fact]
    public void ANewConnectionShowsEveryValueItHasWhateverItsModesSay()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/username", null, "\"app\""),
            Field("/authMode", null, "\"kerberos\""),
            Field("/redisDatabase", null, "3"),
            Field("/sshConfig/enabled", null, "false"),
            Field("/sshConfig/host", null, "\"bastion\""),
            Field("/sshConfig/remoteFilePath", null, "\"/srv/a.db\""),
            Field("/sslConfig/mode", null, "\"Disabled\""),
            Field("/sslConfig/caCertificatePath", null, "\"ca.pem\""),
            Field("/tunnelCommand/method", null, "\"kubectl\""),
            Field("/tunnelCommand/awsTarget", null, "\"i-0123456789abcdef0\"")));

        Assert.Equal(
            [
                ApprovalLabel.Type, ApprovalLabel.Host, ApprovalLabel.UserName, ApprovalLabel.Authentication,
                ApprovalLabel.DatabaseIndex, ApprovalLabel.SshTunnel, ApprovalLabel.SshHost, ApprovalLabel.RemoteFile,
                ApprovalLabel.TunnelMethod, ApprovalLabel.SsmTarget, ApprovalLabel.Encryption, ApprovalLabel.CaCertificate,
            ],
            item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void AConnectionThatChangesItsTypeShowsEveryOtherChange()
    {
        var item = Item(Record(
            "moved",
            newRecord: false,
            Field("/type", "\"PostgreSQL\"", "\"libSQL\""),
            Driver("databaseUrl", null, "libsql://shop.example.com"),
            Field("/redisDatabase", "0", "3")));

        Assert.Equal(["type", "redis_database", "databaseUrl"], item.Rows.Select(row => row.Key));
    }

    [Theory]
    [InlineData("PostgreSQL", null, true)]
    [InlineData("An engine to come", null, true)]
    [InlineData("libSQL", "http://shop.example.com", true)]
    [InlineData("Turso", "http://shop.example.com", true)]
    [InlineData("libSQL", "libsql://shop.example.com", false)]
    [InlineData("libSQL", null, false)]
    [InlineData("SQLite", null, false)]
    [InlineData("TLS only", null, false)]
    public void ANewConnectionWithoutTlsSaysSo(string type, string? url, bool says)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, $"\"{type}\""),
            Driver("databaseUrl", null, url)));

        Assert.Equal(
            says ? 1 : 0, item.Rows.Count(row => row.To == new ApprovalValue.Word(ApprovalWord.TlsDisable)));
    }

    [Theory]
    [InlineData("PostgreSQL", null, true)]
    [InlineData("PostgreSQL", "\" \"", true)]
    [InlineData("PostgreSQL", "5", true)]
    [InlineData("PostgreSQL", "\"db\"", false)]
    [InlineData("libSQL", null, true)]
    [InlineData("SQLite", null, false)]
    [InlineData("An engine to come", null, false)]
    public void ANewConnectionWithoutAHostSaysThatItOpensLocalhost(string type, string? host, bool says)
    {
        var item = Item(Record(
            "new", newRecord: true, Field("/type", null, $"\"{type}\""), Field("/host", null, host)));

        Assert.Equal(
            says ? 1 : 0, item.Rows.Count(row => row.To == new ApprovalValue.Word(ApprovalWord.Localhost)));
        Assert.Equal(says || host is not null ? 1 : 0, item.Rows.Count(row => row.Label == ApprovalLabel.Host));
    }

    [Fact]
    public void AUrlThatNamesAnotherServerShowsItAndWhatTheRecordSays()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"libSQL\""),
            Field("/host", null, "\"db.example.com\""),
            Field("/sslConfig/mode", null, "\"Verify Identity\""),
            Driver("databaseUrl", null, "http://shop.example.com")));

        var host = Row(item, ApprovalLabel.Host);
        Assert.Equal(new ApprovalValue.Text("shop.example.com"), host.To);
        Assert.Equal(new ApprovalValue.Text("db.example.com"), host.Instead);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsVerifyFull), Row(item, ApprovalLabel.Encryption).Instead);
    }

    [Fact]
    public void ASeedListSaysThatThePortIsNotUsedAndThatItIsEncrypted()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/host", null, "\"db.example.com\""),
            Field("/port", null, "27017"),
            Driver("mongoUseSrv", null, "true")));

        Assert.Equal(ApprovalUnused.BySeedList, Row(item, ApprovalLabel.Port).Unused);
        Assert.Equal(new ApprovalValue.Text("27017"), Row(item, ApprovalLabel.Port).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsRequire), Row(item, ApprovalLabel.Encryption).To);
    }

    [Theory]
    [InlineData("PLAINTEXT", null, ApprovalWord.TlsDisable, false)]
    [InlineData("SASL_SSL", "PLAIN", ApprovalWord.TlsVerifyFull, false)]
    [InlineData("SASL_SSL", "SCRAM-SHA-512", ApprovalWord.TlsVerifyFull, true)]
    public void ANewConnectionSaysHowItSignsInHere(string protocol, string? mechanism, ApprovalWord tls, bool refused)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/host", null, "\"db.example.com\""),
            Field("/username", null, "\"app\""),
            Driver("kafkaSecurityProtocol", null, protocol),
            Driver("kafkaSaslMechanism", null, mechanism)));

        var user = Row(item, ApprovalLabel.UserName);
        var own = new ApprovalValue.Text("app");
        Assert.Equal(new ApprovalValue.Word(tls), Row(item, ApprovalLabel.Encryption).To);
        Assert.Equal(protocol == "PLAINTEXT" ? own : null, user.Instead);
        Assert.Equal(protocol == "PLAINTEXT" ? new ApprovalValue.Word(ApprovalWord.NotSet) : own, user.To);
        Assert.Equal(
            refused ? [new ApprovalValue.Refused("config.kafka_scram_unsupported")] : Array.Empty<ApprovalValue>(),
            item.Rows.Where(row => row.Label == ApprovalLabel.SignIn).Select(row => row.To));
    }

    // Only the field waits, so the rest comes from this PC's copy.
    [Fact]
    public void AChangeElsewhereSaysWhatItDoesToTheServerAndTheEncryption()
    {
        const string Held = """
            {"type":"libSQL","host":"a","additionalFields":{"databaseUrl":"libsql://shop.example.com"}}
            """;
        var change = Record(
            "shop",
            newRecord: false,
            Driver("databaseUrl", "libsql://shop.example.com", "http://other.example.com"));

        var item = Assert.Single(SyncApprovalItems.Items([change], Lookup with { Held = _ => Held }));

        var host = Row(item, ApprovalLabel.Host);
        Assert.Equal(new ApprovalValue.Text("shop.example.com"), host.From);
        Assert.Equal(new ApprovalValue.Text("other.example.com"), host.To);
        var mode = Row(item, ApprovalLabel.Encryption);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsVerifyFull), mode.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), mode.To);
        Assert.DoesNotContain(Item(change).Rows, row => row.Label == ApprovalLabel.Encryption);
    }

    [Theory]
    [InlineData("/color", "\"Red\"")]
    [InlineData("/sshConfig/host", "\"jump\"")]
    [InlineData("/newer~1field/a", "1")]
    public void AChangeThatLeavesTheServerAddsNoRow(string field, string pulled)
    {
        const string Held = """{"type":"PostgreSQL","host":"","port":5433,"username":"app"}""";

        var item = Assert.Single(SyncApprovalItems.Items(
            [Record("shop", newRecord: false, Field(field, null, pulled))], Lookup with { Held = _ => Held }));

        Assert.Equal(field, Assert.Single(item.Rows).Id);
    }

    [Fact]
    public void ARemovedValueThisPcHasNoCopyOfRemovesNothingElse()
    {
        const string Held = """{"type":"PostgreSQL","host":"db","mode":"x"}""";

        var item = Assert.Single(SyncApprovalItems.Items(
            [Record("shop", newRecord: false, Field("/sslConfig/mode", "\"Required\"", null))],
            Lookup with { Held = _ => Held }));

        Assert.Equal(ApprovalLabel.Encryption, Assert.Single(item.Rows).Label);
    }

    [Theory]
    [InlineData("esSkipTLSVerify", ApprovalUnused.OnlyByMac)]
    [InlineData("usePgpass", null)]
    public void AFieldOnlyTheMacReadsSaysSo(string id, ApprovalUnused? unused)
    {
        var item = Item(Record("new", newRecord: true, Driver(id, null, "true")));

        Assert.Equal(unused, Assert.Single(item.Rows, row => row.Id == "/additionalFields/" + id).Unused);
    }

    [Fact]
    public void LongFieldNamesThatStartAlikeStayApart()
    {
        var start = new string('a', 80);
        var item = Item(Record(
            "new", newRecord: true, Driver(start + "One", null, "1"), Driver(start + "Two", null, "2")));

        Assert.Equal([start + "One", start + "Two"], item.Rows.Where(row => row.Label is null).Select(row => row.Key));
    }

    [Theory]
    [InlineData("/sslConfigNote", true)]
    [InlineData("/sslConfig/serverName", false)]
    public void OnlyAMemberOfTheTlsSettingsSpeaksForThem(string field, bool says)
    {
        var item = Item(Record("new", newRecord: true, Field("/type", null, "\"PostgreSQL\""), Field(field, null, "\"x\"")));

        Assert.Equal(
            new ApprovalValue.Word(says ? ApprovalWord.TlsDisable : ApprovalWord.TlsVerifyFull),
            Row(item, ApprovalLabel.Encryption).To);
    }

    [Theory]
    [InlineData("PostgreSQL", true)]
    [InlineData("SQLite", false)]
    public void TlsSettingsWithoutAModeReadAsFullVerification(string type, bool says)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, $"\"{type}\""),
            Field("/sslConfig/mode", null, "5")));

        Assert.Equal(says, Row(item, ApprovalLabel.Encryption).To == new ApprovalValue.Word(ApprovalWord.TlsVerifyFull));
    }

    [Theory]
    [InlineData("PostgreSQL", ApprovalWord.TlsPrefer)]
    [InlineData("MongoDB", ApprovalWord.TlsRequire)]
    public void PreferredSaysTheModeTheEngineOpens(string type, ApprovalWord expected)
    {
        var mode = Row(Item(Preferred(type)), ApprovalLabel.Encryption);

        Assert.Equal(new ApprovalValue.Word(expected), mode.To);
        Assert.Null(mode.Instead);
    }

    [Fact]
    public void PreferredOnOracleSaysThatNothingIsEncrypted()
    {
        var mode = Row(Item(Preferred("Oracle")), ApprovalLabel.Encryption);

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsNotEncrypted), mode.To);
        Assert.Null(mode.Instead);
    }

    private static RecordApproval Preferred(string type) => Record(
        "new",
        newRecord: true,
        Field("/type", null, $"\"{type}\""),
        Field("/host", null, "\"db.example.com\""),
        Field("/sslConfig/mode", null, "\"Preferred\""));

    // The URL decides, so the mode beside it would promise a check nobody makes.
    [Fact]
    public void ALibSqlUrlWithoutTlsOverridesTheModeInTheReview()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"libSQL\""),
            Field("/sslConfig/mode", null, "\"Verify Identity\""),
            Driver("databaseUrl", null, "http://shop.example.com")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), Row(item, ApprovalLabel.Encryption).To);
    }

    [Fact]
    public void ALibSqlServerBehindATunnelWithoutTlsSaysSo()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"libSQL\""),
            Field("/sshConfig/enabled", null, "true")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), Row(item, ApprovalLabel.Encryption).To);
    }

    [Fact]
    public void ATeamCopysCamelCaseKeysReadInTheConnectionsWords()
    {
        var item = Item(Record(
            "team-row",
            newRecord: false,
            Field("/sshConfig/host", "\"bastion\"", "\"jump\""),
            Field("/sslConfig/caCertificatePath", "\"a.pem\"", "\"b.pem\"")));

        Assert.Equal([ApprovalLabel.SshHost, ApprovalLabel.CaCertificate], item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Text("jump"), Row(item, ApprovalLabel.SshHost).To);
    }

    [Fact]
    public void ASqlServerSignInReadsInTheFormsWords()
    {
        FieldApproval[] signIn =
        [
            Field(
                "/additionalFields/mssqlAuthMethod",
                "\"sql\"",
                "\"entra\""),
            Driver("entraSignIn", null, "token"),
        ];

        var shown = Item(Record("orders", newRecord: false, signIn));

        var method = Row(shown, ApprovalLabel.Authentication);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthPassword), method.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthEntraId), method.To);
        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.EntraAccessToken), Row(shown, ApprovalLabel.EntraSignIn).To);
    }

    [Theory]
    [InlineData("library_connection", ApprovalRecordKind.TeamConnection)]
    [InlineData("library_query", ApprovalRecordKind.Other)]
    [InlineData("library_folder", ApprovalRecordKind.Other)]
    [InlineData("connection", ApprovalRecordKind.Other)]
    [InlineData("ssh_profile", ApprovalRecordKind.Other)]
    [InlineData("windows_settings", ApprovalRecordKind.Other)]
    public void OnlyATeamConnectionReadsAsAConnection(string kind, ApprovalRecordKind expected) =>
        Assert.Equal(expected, SyncApprovalItems.KindOf(kind));

    [Fact]
    public void AMemberNoSchemaNamesShowsByItsKey()
    {
        var item = Item(Record("q", newRecord: false, Team, "library_query", Field("/newer", "1", "2")));

        Assert.Equal(ApprovalRecordKind.Other, item.Kind);
        var row = Assert.Single(item.Rows);
        Assert.Null(row.Label);
        Assert.Equal("newer", row.Key);
        Assert.Equal(new ApprovalValue.Text("2"), row.To);
    }

    [Fact]
    public void AFileEnginesDatabaseIsItsFile()
    {
        var item = Item(Record(
            "file",
            newRecord: true,
            Field("/type", null, "\"SQLite\""),
            Field("/host", null, "\"b\""),
            Field("/database", null, "\"C:\\\\b.db\"")));

        Assert.Equal([ApprovalLabel.Type, ApprovalLabel.Host, ApprovalLabel.File], item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Text("C:\\b.db"), Row(item, ApprovalLabel.File).To);
    }

    [Fact]
    public void WindowsAuthenticationReadsInTheFormsWords()
    {
        var item = Item(Record(
            "mssql",
            newRecord: false,
            Field("/authMode", "\"password\"", "\"kerberos\""),
            Field("/username", "\"sa\"", "\"admin\"")));

        Assert.Equal([ApprovalLabel.UserName, ApprovalLabel.Authentication], item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthPassword), item.Rows[1].From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthWindows), item.Rows[1].To);
    }

    [Fact]
    public void TurningTlsOffShowsItAndTheFilesItNoLongerUses()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/sslConfig/mode", "\"Required\"", "\"Disabled\""),
            Field("/sslConfig/caCertificatePath", null, "\"ca.pem\""),
            Field("/sslConfig/serverName", null, "\"db.internal\"")));

        Assert.Equal(
            [ApprovalLabel.Encryption, ApprovalLabel.CaCertificate, ApprovalLabel.CertificateHostName],
            item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsRequire), item.Rows[0].From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), item.Rows[0].To);
    }

    [Fact]
    public void AConnectionThatLosesItsTlsReadsAsOff()
    {
        var item = Item(Record("shop", newRecord: false, Field("/sslConfig/mode", "\"Required\"", null)));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), Row(item, ApprovalLabel.Encryption).To);
    }

    [Fact]
    public void AChangedConnectionShowsEveryValue()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/sshConfig/remoteFilePath", null, "\"/srv/a.db\""),
            Field("/networkOptions/replicaSet", null, "\"rs0\"")));

        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.RemoteFile);
        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.ReplicaSet);
    }

    [Fact]
    public void ChoicesReadInTheFormsWords()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/safeModeLevel", "\"silent\"", "\"safeModeFull\""),
            Field("/aiPolicy", "\"never\"", "\"alwaysAllow\""),
            Field("/externalAccess", "\"blocked\"", "\"readWrite\""),
            Field("/sshConfig/enabled", "false", "true"),
            Field("/sshConfig/authMethod", "\"privateKey\"", "\"SSH Agent\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SafeModeOff), Row(item, ApprovalLabel.SafeMode).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SafeModeReadOnly), Row(item, ApprovalLabel.SafeMode).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AiAllow), Row(item, ApprovalLabel.AiAssistant).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.ExternalReadWrite), Row(item, ApprovalLabel.ExternalClients).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SshPrivateKey), Row(item, ApprovalLabel.SshAuthentication).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SshAgent), Row(item, ApprovalLabel.SshAuthentication).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.On), Row(item, ApprovalLabel.SshTunnel).To);
    }

    [Fact]
    public void DriverFieldsShowAfterTheValuesTheFormHas()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Driver("usePgpass", "false", "true"),
            Driver("awsAuth", null, "profile"),
            Field("/host", "\"db.local\"", "\"db.other\"")));

        Assert.Equal(["host", "usePgpass", "awsAuth"], item.Rows.Select(row => row.Key));
        Assert.Equal(
            (new ApprovalValue.Text("false"), new ApprovalValue.Text("true")),
            (item.Rows[1].From, item.Rows[1].To));
        Assert.Equal(
            (new ApprovalValue.Word(ApprovalWord.NotSet), new ApprovalValue.Text("profile")),
            (item.Rows[2].From, item.Rows[2].To));
    }

    [Fact]
    public void ALibSqlConnectionsDatabaseUrlShowsTheServerItMovesTo()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Driver("databaseUrl", "libsql://shop.example.com", "https://ana:pw@other.example.net:8443/shop?authToken=t"),
            Driver("libsqlMode", "local", "remote")));

        Assert.Equal(["databaseUrl", "libsqlMode"], item.Rows.Select(row => row.Key));
        Assert.Equal(new ApprovalValue.Text("libsql://shop.example.com"), item.Rows[0].From);
        Assert.Equal(new ApprovalValue.Text("https://other.example.net:8443/shop"), item.Rows[0].To);
        Assert.Equal(new ApprovalValue.Text("remote"), item.Rows[1].To);
    }

    [Theory]
    [InlineData("libSQL", "databaseUrl", "libsql://shop.example.com")]
    [InlineData("libSQL", "libsqlMode", "remote")]
    [InlineData("DuckDB", "duckdbFilePath", "other.duckdb")]
    [InlineData("DuckDB", "duckdbMode", "local")]
    [InlineData("Oracle", "oracleServiceName", "OTHER")]
    [InlineData("Oracle", "oracleSID", "OTHER")]
    [InlineData("Oracle", "oracleConnectionType", "sid")]
    [InlineData("Oracle", "oracleRole", "sysdba")]
    [InlineData("Oracle", "oracleNetworkEncryption", "rejected")]
    [InlineData("PostgreSQL", "usePgpass", "true")]
    [InlineData("PostgreSQL", "awsAuth", "profile")]
    public void ANewConnectionShowsItsDriverFields(string type, string id, string value)
    {
        var item = Item(Record(
            "new", newRecord: true, Field("/type", null, $"\"{type}\""), Driver(id, null, value)));

        Assert.Contains(item.Rows, row => row.Key == id);
    }

    [Fact]
    public void ADriverFieldThatChangesOnlyInAHiddenPartSaysSo()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Driver("databaseUrl", "libsql://a:1@shop.example.com", "libsql://b:2@shop.example.com")));

        var row = Assert.Single(item.Rows);
        Assert.Equal(row.From, row.To);
        Assert.True(row.ChangedOutOfSight);
    }

    [Theory]
    [InlineData("sales#old@2024.duckdb", "sales#new@2024.duckdb", "sales#new@2024.duckdb")]
    [InlineData("sales.duckdb", "md:sales?motherduck_token=t", "md:sales")]
    public void ADuckDbConnectionsFilePathShowsTheFileItOpens(string from, string to, string shown)
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Driver("duckdbFilePath", from, to)));

        var row = Assert.Single(item.Rows);
        Assert.Equal(ApprovalLabel.File, row.Label);
        Assert.Equal((new ApprovalValue.Text(from), new ApprovalValue.Text(shown)), (row.From, row.To));
    }

    [Fact]
    public void TwoFilesOfADuckDbConnectionEachNameTheirMember()
    {
        var item = Item(Record(
            "shop",
            newRecord: true,
            Field("/type", null, "\"DuckDB\""),
            Field("/database", null, "\"b.duckdb\""),
            Driver("duckdbFilePath", null, "c.duckdb")));

        Assert.Equal([null, "database", "duckdbFilePath"], item.Rows.Select(row => row.Member));
    }

    [Theory]
    [InlineData("oracleConnectionType", "service", "sid", ApprovalLabel.OracleConnectionType, ApprovalWord.OracleSid)]
    [InlineData("oracleRole", "normal", "sysdba", ApprovalLabel.OracleRole, ApprovalWord.OracleRoleSysDba)]
    [InlineData(
        "oracleNetworkEncryption",
        "required",
        "rejected",
        ApprovalLabel.OracleNetworkEncryption,
        ApprovalWord.OracleEncryptionRejected)]
    public void AnOracleSettingReadsInTheFormsWords(string id, string from, string to, ApprovalLabel label, ApprovalWord word)
    {
        var item = Item(Record(
            "shop", newRecord: false, Driver(id, from, to)));

        Assert.Equal(new ApprovalValue.Word(word), Row(item, label).To);
    }

    [Theory]
    [InlineData("oracleServiceName", ApprovalLabel.OracleServiceName)]
    [InlineData("oracleSID", ApprovalLabel.OracleSid)]
    public void AnOracleConnectionShowsTheDatabaseItMovesTo(string id, ApprovalLabel label)
    {
        var item = Item(Record(
            "shop", newRecord: false, Driver(id, "ORDERS", "OTHER")));

        Assert.Equal(new ApprovalValue.Text("OTHER"), Row(item, label).To);
    }

    [Fact]
    public void EachChangedDriverFieldOfAConnectionHereShowsWhateverItsEngine()
    {
        string[] ids =
        [
            "awsEndpointUrl", "databaseUrl", "esHosts", "etcdTlsMode", "kafkaBootstrapServers", "kafkaSecurityProtocol",
            "mongoHosts", "mongoUseSrv", "redisClusterHosts", "redisSentinelHosts", "fromANewerBuild",
        ];
        var item = Item(Record("shop", newRecord: false, [.. ids.Select(id => Driver(id, "a", "b"))]));

        Assert.Equal(ids, item.Rows.Select(row => row.Key));
        Assert.All(item.Rows, row => Assert.Equal(new ApprovalValue.Text("b"), row.To));
    }

    [Theory]
    [InlineData("mongoUseSrv", "true", "true")]
    [InlineData("poolSize", "5", "5")]
    [InlineData("oracleRole", "{\"value\":\"sysdba\"}", "{\"value\":\"sysdba\"}")]
    public void ADriverFieldThatIsNoTextShowsItsJsonAndThatNothingUsesIt(string id, string json, string shown)
    {
        var item = Item(Record("shop", newRecord: false, Field("/additionalFields/" + id, null, json)));

        var row = Assert.Single(item.Rows);
        Assert.Equal(shown, row.To switch
        {
            ApprovalValue.Text text => text.Value,
            ApprovalValue.NotRecognized other => other.Value,
            _ => null,
        });
        Assert.True(row.Unused == ApprovalUnused.FromTeam || row.To is ApprovalValue.NotRecognized);
    }

    [Fact]
    public void ADatabaseUrlThatIsNoTextDoesNotSpeakForTls()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"libSQL\""),
            Field("/additionalFields/databaseUrl", null, "{\"value\":\"http://shop.example.com\"}")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsVerifyFull), Row(item, ApprovalLabel.Encryption).To);
        Assert.Equal(ApprovalUnused.FromTeam, Row(item, ApprovalLabel.DatabaseUrl).Unused);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("false")]
    [InlineData("\"true\"")]
    public void SshSettingsOfATunnelThatIsNotOnSaySo(string? enabled)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/sshConfig/host", null, "\"bastion\""),
            Field("/sshConfig/enabled", null, enabled)));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Off), Row(item, ApprovalLabel.SshTunnel).To);
        Assert.Equal(new ApprovalValue.Text("bastion"), Row(item, ApprovalLabel.SshHost).To);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("\"true\"")]
    public void ATunnelThatIsNoLongerOnReadsAsOff(string? pulled)
    {
        var item = Item(Record("shop", newRecord: false, Field("/sshConfig/enabled", "true", pulled)));

        var row = Assert.Single(item.Rows);
        Assert.Equal((new ApprovalValue.Word(ApprovalWord.On), new ApprovalValue.Word(ApprovalWord.Off)), (row.From, row.To));
    }

    [Fact]
    public void AnSshTunnelThatIsOnAddsNoRow()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/sshConfig/enabled", null, "true"),
            Field("/sshConfig/host", null, "\"bastion\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.On), Row(item, ApprovalLabel.SshTunnel).To);
    }

    [Fact]
    public void APresetWithoutAMethodSaysThereIsNoTunnel()
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/tunnelCommand/awsTarget", null, "\"i-0123456789abcdef0\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.None), Row(item, ApprovalLabel.TunnelMethod).To);
    }

    [Theory]
    [InlineData("\"instance\"", null)]
    [InlineData(null, null)]
    [InlineData("\"fleet\"", ApprovalUnused.FromTeam)]
    public void AnSsmPresetForATargetThisBuildDoesNotKnowSaysItIsNotUsed(string? kind, ApprovalUnused? unused)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/tunnelCommand/method", null, "\"awsSSM\""),
            Field("/tunnelCommand/awsTargetKind", null, kind)));

        Assert.Equal(unused, Row(item, ApprovalLabel.TunnelMethod).Unused);
    }

    [Theory]
    [InlineData("\"kubectl\"", null, "awsTargetKind awsTarget awsTagKey awsTagValue awsProfile awsRegion")]
    [InlineData("\"awsSSM\"", null, "kubernetesResource kubernetesNamespace kubernetesContext awsTagKey awsTagValue")]
    [InlineData("\"awsSSM\"", "\"instance\"", "kubernetesResource kubernetesNamespace kubernetesContext awsTagKey awsTagValue")]
    [InlineData("\"awsSSM\"", "\"tag\"", "kubernetesResource kubernetesNamespace kubernetesContext awsTarget")]
    [InlineData("\"custom\"", "\"tag\"", "")]
    public void ATunnelSaysWhichMembersItsMethodAndTargetIgnore(string method, string? kind, string ignored)
    {
        string[] members =
        [
            "kubernetesResource", "kubernetesNamespace", "kubernetesContext", "awsTarget", "awsTagKey", "awsTagValue",
            "awsProfile", "awsRegion",
        ];
        var item = Item(Record(
            "new",
            newRecord: true,
            [
                Field("/type", null, "\"PostgreSQL\""),
                Field("/tunnelCommand/method", null, method),
                Field("/tunnelCommand/awsTargetKind", null, kind),
                .. members.Select(member => Field("/tunnelCommand/" + member, null, "\"x\"")),
            ]));

        var expected = ignored.Split(' ', StringSplitOptions.RemoveEmptyEntries)
            .Where(member => member != "awsTargetKind" || kind is not null);
        Assert.Equal(
            expected.Order(StringComparer.Ordinal),
            item.Rows.Where(row => row.Unused == ApprovalUnused.ByTunnel).Select(row => row.Id["/tunnelCommand/".Length..])
                .Order(StringComparer.Ordinal));
    }

    // The record doesn't name the method or the kind, so only what changed can speak.
    [Theory]
    [InlineData("/tunnelCommand/awsTargetKind", "\"tag\"", ApprovalUnused.ByTunnel)]
    [InlineData("/tunnelCommand/method", "\"kubectl\"", ApprovalUnused.ByTunnel)]
    [InlineData("/tunnelCommand/method", "\"awsSSM\"", null)]
    [InlineData("/host", "\"b\"", null)]
    public void AChangedTunnelMarksOnlyWhatItsOwnChangesTellOf(string field, string pulled, ApprovalUnused? unused)
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field(field, "\"a\"", pulled),
            Field("/tunnelCommand/awsTarget", null, "\"i-0123456789abcdef0\"")));

        Assert.Equal(unused, Row(item, ApprovalLabel.SsmTarget).Unused);
    }

    [Fact]
    public void AValueNoTeamConnectionUsesSaysSo()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/host", "\"a\"", "\"b\""),
            Field("/sshProfileId", null, "\"AAAAAAAA-0000-0000-0000-000000000001\""),
            Field("/sshConfig/privateKeyPath", "\"C:/old\"", null),
            Field("/sslConfig/caCertificatePath", null, "\"C:/ca.pem\""),
            Driver("zoneHint", null, "eu")));

        Assert.Null(Row(item, ApprovalLabel.Host).Unused);
        Assert.All(
            item.Rows.Where(row => row.Label != ApprovalLabel.Host),
            row => Assert.Equal(ApprovalUnused.FromTeam, row.Unused));
    }

    [Theory]
    [InlineData("SQLite", ApprovalUnused.ByEngine)]
    [InlineData("PostgreSQL", null)]
    [InlineData("An engine to come", null)]
    public void AnEncryptionModeTheDatabaseHasNoUseForSaysSo(string type, ApprovalUnused? unused)
    {
        var item = Item(Record(
            "new",
            newRecord: true,
            Field("/type", null, $"\"{type}\""),
            Field("/sslConfig/mode", null, "\"Required\"")));

        Assert.Equal(unused, Row(item, ApprovalLabel.Encryption).Unused);
    }

    [Fact]
    public void ARecordThatSetsNothingShowsWhatItSent()
    {
        var item = Item(Record("new", newRecord: true, Field("/username", null, "\"\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Empty), Row(item, ApprovalLabel.UserName).To);
    }

    [Fact]
    public void ADriverFieldReadsByItsId()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Driver("authSource", "", "admin")));

        var row = Assert.Single(item.Rows);
        Assert.Null(row.Label);
        Assert.Equal("authSource", row.Key);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Empty), row.From);
        Assert.Equal(new ApprovalValue.Text("admin"), row.To);
    }

    [Fact]
    public void AValueThatReadsTheSameOnBothSidesDoesNotShow()
    {
        var hosts = "[{\"id\":\"h1\",\"host\":\"bastion\",\"port\":22}]";
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/host", "\"db.local\"", "\"db.local\""),
            Field("/database", null, "null"),
            Field("/port", "5432", "5432"),
            Field("/sshConfig/enabled", "true", "true"),
            Field("/sshConfig/jumpHosts", hosts, hosts),
            Field("/username", "\"app\"", "\"admin\"")));

        Assert.Equal([ApprovalLabel.UserName], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void AnEmptyValueAndNoValueShowApart()
    {
        var item = Item(Record("shop", newRecord: false, Field("/host", "\"\"", null)));

        var row = Row(item, ApprovalLabel.Host);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Empty), row.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.NotSet), row.To);
    }

    [Fact]
    public void ValuesThatOnlyReadAlikeStillShow()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/username", "\"ad<U+202E>min\"", "\"ad\\u202Emin\""),
            Field("/sshConfig/enabled", "true", "true"),
            Field("/sshProfileId", "\"AAAAAAAA-0000-0000-0000-000000000001\"", "\"AAAAAAAA-0000-0000-0000-000000000002\"")));

        Assert.Equal([ApprovalLabel.UserName, ApprovalLabel.SshProfile], item.Rows.Select(row => row.Label));
        Assert.Equal(Row(item, ApprovalLabel.UserName).From, Row(item, ApprovalLabel.UserName).To);
        Assert.Equal(Row(item, ApprovalLabel.SshProfile).From, Row(item, ApprovalLabel.SshProfile).To);
        Assert.True(Row(item, ApprovalLabel.SshProfile).ChangedOutOfSight);
    }

    [Fact]
    public void AProfileIsAnotherDevicesSinceATeamSyncsNone()
    {
        var item = Item(Record(
            "shop",
            newRecord: true,
            Field("/sshConfig/enabled", null, "true"),
            Field("/sshProfileId", null, "\"AAAAAAAA-0000-0000-0000-000000000001\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.ProfileFromAnotherDevice), Row(item, ApprovalLabel.SshProfile).To);
    }

    [Fact]
    public void AnObjectShowsWholeWithItsMembersInKeyOrder()
    {
        var item = Item(Record(
            "shop",
            newRecord: true,
            Field("/sslConfig", null, "{\"mode\":\"Required\",\"caCertificatePath\":\"C:/ca.pem\"}")));

        Assert.Equal(new ApprovalValue.Code("{\"caCertificatePath\":\"C:/ca.pem\",\"mode\":\"Required\"}"), Row(item, ApprovalLabel.Tls).To);
    }

    // The core reads each as another value than its text says.
    [Theory]
    [InlineData("/safeModeLevel", "Read only")]
    [InlineData("/aiPolicy", "Never")]
    [InlineData("/externalAccess", "Read only")]
    [InlineData("/authMode", "Password")]
    [InlineData("/sshConfig/authMethod", "ssh agent")]
    [InlineData("/sslConfig/mode", "Disabled.")]
    [InlineData("/tunnelCommand/awsTargetKind", "Tag")]
    public void AValueWithNoWordInAFieldThatHasThemSaysSo(string field, string value)
    {
        var item = Item(Record("shop", newRecord: false, Field(field, null, $"\"{value}\"")));

        Assert.Equal(new ApprovalValue.NotRecognized(value), Assert.Single(item.Rows).To);
    }

    [Theory]
    [InlineData("oracleNetworkEncryption", "Required")]
    [InlineData("oracleConnectionType", "SID")]
    [InlineData("oracleRole", "SYSDBA")]
    [InlineData("mssqlAuthMethod", "Entra")]
    [InlineData("entraSignIn", "Browser")]
    public void ADriverValueWithNoWordInAFieldThatHasThemSaysSo(string id, string value)
    {
        var item = Item(Record("shop", newRecord: false, Driver(id, null, value)));

        Assert.Equal(new ApprovalValue.NotRecognized(value), Assert.Single(item.Rows).To);
    }

    [Theory]
    [InlineData("None", ApprovalWord.None)]
    [InlineData("agent", ApprovalWord.SshAgent)]
    [InlineData("publicKey", ApprovalWord.SshPrivateKey)]
    public void AnSshMethodReadsAsTheCoreTakesIt(string method, ApprovalWord word)
    {
        var item = Item(Record("shop", newRecord: false, Field("/sshConfig/authMethod", null, $"\"{method}\"")));

        Assert.Equal(new ApprovalValue.Word(word), Assert.Single(item.Rows).To);
    }

    [Theory]
    [InlineData(0x200B)]
    [InlineData(0x200C)]
    [InlineData(0x200D)]
    [InlineData(0x2060)]
    [InlineData(0xFEFF)]
    [InlineData(0x00AD)]
    [InlineData(0x00A0)]
    [InlineData(0x3164)]
    [InlineData(0x2800)]
    [InlineData(0xFE0F)]
    public void ACharacterNobodySeesShowsItsCodePoint(int character)
    {
        var item = Item(Record(
            "shop", newRecord: false, Field("/username", "\"sales\"", $"\"sales\\u{character:X4}\"")));

        Assert.Equal(new ApprovalValue.Text($"sales<U+{character:X4}>"), Assert.Single(item.Rows).To);
    }

    [Fact]
    public void AnEmojiOfSeveralCharactersStaysWholeInAName()
    {
        var name = "\u26A0\uFE0F \U0001F468\u200D\U0001F469\u200D\U0001F467 Prod";

        Assert.Equal(name, Item(Record("name", newRecord: false, name: name)).Title);
    }

    // Two values that differ only there would read alike.
    [Fact]
    public void AnEmojisJoinersShowInAValue() =>
        Assert.Equal("\u26A0<U+FE0F>", SyncApprovalItems.Visible("\u26A0\uFE0F"));

    [Theory]
    [InlineData("a^\u200Db", "a^<U+200D>b")]
    [InlineData("a`\u200Db", "a`<U+200D>b")]
    [InlineData("20\u00B0\u200DC", "20\u00B0<U+200D>C")]
    [InlineData("\u00A9\uFE0F Ana", "\u00A9<U+FE0F> Ana")]
    [InlineData("\U0001F468\u200D\u200D\U0001F469", "\U0001F468<U+200D><U+200D>\U0001F469")]
    [InlineData("\U0001F468\u200D", "\U0001F468<U+200D>")]
    [InlineData("\u26A0\uFE0F\uFE0F", "\u26A0\uFE0F<U+FE0F>")]
    public void AJoinerOutsideAnEmojiShowsItsCodePointInANameToo(string name, string shown) =>
        Assert.Equal(shown, Item(Record("name", newRecord: false, name: name)).Title);

    [Theory]
    [InlineData("/host", "\"db.\\u0435xample.com\"", "db.\u0435xample.com (db.xn--xample-2of.com)")]
    [InlineData("/sshConfig/host", "\"b\\u00FCcher.example\"", "b\u00FCcher.example (xn--bcher-kva.example)")]
    [InlineData("/database", "\"b\\u00FCcher\"", "b\u00FCcher")]
    public void AServerNamedOutsideAsciiAlsoShowsTheNameItIsLookedUpBy(string field, string pulled, string shown)
    {
        var item = Item(Record("shop", newRecord: false, Field(field, null, pulled)));

        Assert.Equal(new ApprovalValue.Text(shown), Assert.Single(item.Rows).To);
        Assert.False(item.Rows[0].LeavesOut);
    }

    [Fact]
    public void AnUrlNamedOutsideAsciiAlsoShowsTheNameItIsLookedUpBy()
    {
        var item = Item(Record(
            "shop", newRecord: false, Driver("databaseUrl", null, "libsql://b\u00FCcher.example:8443/a")));

        Assert.Equal(
            new ApprovalValue.Text("libsql://b\u00FCcher.example:8443/a (xn--bcher-kva.example)"),
            Assert.Single(item.Rows).To);
    }

    [Theory]
    [InlineData("/database", "\"sales#prod\"", true)]
    [InlineData("/database", "\"sales\"", false)]
    [InlineData("/host", "\"ana@db.example.com\"", true)]
    [InlineData("/networkOptions/moreHosts", "[\"a.example.com\",\"ana@b.example.com\"]", true)]
    [InlineData("/networkOptions/moreHosts", "[\"a.example.com\"]", false)]
    [InlineData("/sshConfig/jumpHosts", "[{\"host\":\"ana@hop.example.com\"}]", true)]
    [InlineData("/username", "\"ana@db#1\"", false)]
    public void ANewConnectionSaysWhenAValueShowsWithoutAPart(string field, string pulled, bool leavesOut)
    {
        var item = Item(Record("new", newRecord: true, Field("/type", null, "\"PostgreSQL\""), Field(field, null, pulled)));

        Assert.Equal(leavesOut, item.Rows.Single(row => row.Id == field).LeavesOut);
    }

    [Fact]
    public void AHiddenCharacterShowsItsCodePoint()
    {
        var item = Item(Record("shop", newRecord: false, Field("/username", "\"app\"", "\"ad\\u202Emin\"")));

        Assert.Equal(new ApprovalValue.Text("ad<U+202E>min"), Row(item, ApprovalLabel.UserName).To);
    }

    [Fact]
    public void JumpHostsShowEveryMemberButTheirIdOneLineEach()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/sshConfig/enabled", "true", "true"),
            Field(
                "/sshConfig/jumpHosts",
                "[]",
                "[{\"id\":\"h1\",\"host\":\"bastion\",\"port\":22,\"username\":\"ops\",\"authMethod\":\"Password\",\"privateKeyPath\":\"~/id\",\"zone\":\"eu\"}]")));

        var row = Row(item, ApprovalLabel.JumpHosts);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.None), row.From);
        var line = Assert.Single(Assert.IsType<ApprovalValue.Lines>(row.To).Items);
        Assert.Equal(
            [
                new ApprovalMember(ApprovalLabel.UserName, "username", new ApprovalValue.Text("ops")),
                new ApprovalMember(ApprovalLabel.Host, "host", new ApprovalValue.Text("bastion")),
                new ApprovalMember(ApprovalLabel.Port, "port", new ApprovalValue.Text("22")),
                new ApprovalMember(ApprovalLabel.Authentication, "authMethod", new ApprovalValue.NotRecognized("Password")),
                new ApprovalMember(ApprovalLabel.PrivateKey, "privateKeyPath", new ApprovalValue.Text("~/id"))
                {
                    Unused = ApprovalUnused.FromTeam,
                },
                new ApprovalMember(null, "zone", new ApprovalValue.Text("eu")) { Unused = ApprovalUnused.FromTeam },
            ],
            line);
    }

    [Fact]
    public void RowsThatWouldReadAlikeAlsoNameTheirMember()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/sshConfig/totp", "1", "2"),
            Field("/sshConfig/enabled", "false", "true")));

        Assert.Equal(["totp", "enabled"], item.Rows.Where(row => row.Label == ApprovalLabel.SshTunnel).Select(row => row.Member));
    }

    [Fact]
    public void RowsGoDestinationFirstAsTheFormOrdersThem()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            Field("/aiPolicy", "\"never\"", "\"askEachTime\""),
            Field("/port", "5432", "6432"),
            Field("/host", "\"a\"", "\"b\"")));

        Assert.Equal([ApprovalLabel.Host, ApprovalLabel.Port, ApprovalLabel.AiAssistant], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void AServerATeamMemberTypedShowsNoUserInfoQueryOrFragment()
    {
        var item = Item(Record(
            "urls",
            newRecord: false,
            Field("/host", "\"db.local\"", "\"admin:s3cret@db.other\""),
            Field("/database", "\"billing\"", "\"orders?sslpassword=x\""),
            Field("/sshConfig/enabled", "true", "true"),
            Field("/sshConfig/host", "\"bastion\"", "\"deploy@jump\""),
            Field("/sshConfig/jumpHosts", "[]", "[{\"id\":\"a\",\"host\":\"ops:pw@hop\",\"port\":22}]"),
            Field("/networkOptions/moreHosts", "[]", "[\"u:p@replica-1:27017\",\"replica-2:27017\"]")));

        Assert.Equal(new ApprovalValue.Text("db.other"), Row(item, ApprovalLabel.Host).To);
        Assert.Equal(new ApprovalValue.Text("orders"), Row(item, ApprovalLabel.Database).To);
        Assert.Equal(new ApprovalValue.Text("jump"), Row(item, ApprovalLabel.SshHost).To);
        var hops = Assert.IsType<ApprovalValue.Lines>(Row(item, ApprovalLabel.JumpHosts).To);
        Assert.Contains(Assert.Single(hops.Items), member => member.Value == new ApprovalValue.Text("hop"));
        var more = Assert.IsType<ApprovalValue.Texts>(Row(item, ApprovalLabel.MoreHosts).To);
        Assert.Equal(["replica-1:27017", "replica-2:27017"], more.Values);
        Assert.All(item.Rows, row => Assert.False(row.ChangedOutOfSight));
    }

    [Fact]
    public void AChangeOnlyInAHiddenPartSaysSoSinceBothValuesReadAlike()
    {
        var item = Item(Record(
            "token",
            newRecord: false,
            Field("/host", "\"u:old@db.example.com\"", "\"u:new@db.example.com\""),
            Field("/networkOptions/moreHosts", "[\"a:1@r1:27017\"]", "[\"a:2@r1:27017\"]"),
            Field("/username", "\"reader\"", "\"writer\"")));

        var host = Row(item, ApprovalLabel.Host);
        Assert.Equal(host.From, host.To);
        Assert.True(host.ChangedOutOfSight);
        Assert.True(Row(item, ApprovalLabel.MoreHosts).ChangedOutOfSight);
        Assert.False(Row(item, ApprovalLabel.UserName).ChangedOutOfSight);
    }

    [Fact]
    public void AFileEnginesRelativePathShowsAsTypedEvenWithAHashOrAt()
    {
        var item = Item(Record(
            "relative",
            newRecord: true,
            Field("/type", null, "\"SQLite\""),
            Field("/database", null, "\"report#new@2024.sqlite\"")));

        Assert.Equal(new ApprovalValue.Text("report#new@2024.sqlite"), Row(item, ApprovalLabel.File).To);
    }

    [Fact]
    public void ATunnelPresetReadsInTheFormsWordsAndOrder()
    {
        var item = Item(Record(
            "ssm",
            newRecord: true,
            Field("/type", null, "\"PostgreSQL\""),
            Field("/tunnelCommand/awsProfile", null, "\"prod\""),
            Field("/tunnelCommand/awsRegion", null, "\"eu-west-1\""),
            Field("/tunnelCommand/awsTagKey", null, "\"Role\""),
            Field("/tunnelCommand/awsTagValue", null, "\"bastion\""),
            Field("/tunnelCommand/awsTargetKind", null, "\"tag\""),
            Field("/tunnelCommand/method", null, "\"awsSSM\"")));

        Assert.Equal(
            [
                ApprovalLabel.Type, ApprovalLabel.Host, ApprovalLabel.TunnelMethod, ApprovalLabel.SsmTargetKind,
                ApprovalLabel.SsmTagKey, ApprovalLabel.SsmTagValue, ApprovalLabel.AwsProfile, ApprovalLabel.AwsRegion,
                ApprovalLabel.Encryption,
            ],
            item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelAwsSsm), Row(item, ApprovalLabel.TunnelMethod).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SsmTargetTag), Row(item, ApprovalLabel.SsmTargetKind).To);
        Assert.Equal(new ApprovalValue.Text("bastion"), Row(item, ApprovalLabel.SsmTagValue).To);
    }

    [Fact]
    public void AnotherTunnelMethodShowsWhatComesAndWhatGoes()
    {
        var item = Item(Record(
            "k8s",
            newRecord: false,
            Field("/tunnelCommand/awsTarget", "\"i-0123456789abcdef0\"", null),
            Field("/tunnelCommand/awsRegion", "\"eu-west-1\"", null),
            Field("/tunnelCommand/kubernetesContext", null, "\"prod\""),
            Field("/tunnelCommand/kubernetesNamespace", null, "\"db\""),
            Field("/tunnelCommand/kubernetesResource", null, "\"service/postgres\""),
            Field("/tunnelCommand/method", "\"awsSSM\"", "\"kubectl\"")));

        Assert.Equal(
            [
                ApprovalLabel.TunnelMethod, ApprovalLabel.KubernetesResource, ApprovalLabel.KubernetesNamespace,
                ApprovalLabel.KubernetesContext, ApprovalLabel.SsmTarget, ApprovalLabel.AwsRegion,
            ],
            item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelAwsSsm), Row(item, ApprovalLabel.TunnelMethod).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelKubectl), Row(item, ApprovalLabel.TunnelMethod).To);
    }

    [Fact]
    public void AnotherSsmTargetKindShowsWhatComesAndWhatGoes()
    {
        var byTag = Item(Record(
            "ssm",
            newRecord: false,
            Field("/tunnelCommand/awsTagKey", null, "\"Role\""),
            Field("/tunnelCommand/awsTagValue", null, "\"bastion\""),
            Field("/tunnelCommand/awsTarget", "\"i-0123456789abcdef0\"", null),
            Field("/tunnelCommand/awsTargetKind", "\"instance\"", "\"tag\"")));
        var byId = Item(Record(
            "ssm",
            newRecord: false,
            Field("/tunnelCommand/awsTagKey", "\"Role\"", null),
            Field("/tunnelCommand/awsTarget", null, "\"mi-0123456789abcdef0\""),
            Field("/tunnelCommand/awsTargetKind", "\"tag\"", "\"instance\"")));

        Assert.Equal(
            [ApprovalLabel.SsmTargetKind, ApprovalLabel.SsmTarget, ApprovalLabel.SsmTagKey, ApprovalLabel.SsmTagValue],
            byTag.Rows.Select(row => row.Label));
        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.SsmTargetInstance),
            Row(byTag, ApprovalLabel.SsmTargetKind).From);
        Assert.Equal(
            [ApprovalLabel.SsmTargetKind, ApprovalLabel.SsmTarget, ApprovalLabel.SsmTagKey],
            byId.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Text("mi-0123456789abcdef0"), Row(byId, ApprovalLabel.SsmTarget).To);
    }

    [Fact]
    public void APulledCustomCommandReadsAsNotUsedFromATeam()
    {
        var item = Item(Record(
            "legacy",
            newRecord: false,
            Field("/tunnelCommand/kubernetesResource", "\"service/postgres\"", "\"service/other\""),
            Field("/tunnelCommand/awsTarget", null, "\"i-0123456789abcdef0\""),
            Field("/tunnelCommand/method", "\"kubectl\"", "\"custom\"")));

        Assert.Equal(
            [ApprovalLabel.TunnelMethod, ApprovalLabel.KubernetesResource, ApprovalLabel.SsmTarget],
            item.Rows.Select(row => row.Label));
        var row = item.Rows[0];
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelKubectl), row.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelCustomNotFromTeam), row.To);
    }

    [Fact]
    public void AMethodTheCoreDoesNotReadShowsAsSentAndNotUsedFromATeam()
    {
        var item = Item(Record(
            "newer",
            newRecord: false,
            Field("/tunnelCommand/gcpInstance", null, "\"db-proxy\""),
            Field("/tunnelCommand/kubernetesResource", null, "\"service/postgres\""),
            Field("/tunnelCommand/method", "\"awsSSM\"", "\"kube\\u202Ectl\"")));

        Assert.Equal(3, item.Rows.Count);
        Assert.Equal(new ApprovalValue.NotFromTeam("kube<U+202E>ctl"), Row(item, ApprovalLabel.TunnelMethod).To);
    }

    [Fact]
    public void AMemberThisBuildCannotNameShowsByItsKeyUnderTheTunnel()
    {
        var item = Item(Record(
            "newer",
            newRecord: false,
            Field("/tunnelCommand/kubernetesPort", null, "5432"),
            Field("/tunnelCommand/method", "\"awsSSM\"", "\"kubectl\"")));

        Assert.Equal([ApprovalLabel.TunnelMethod, ApprovalLabel.TunnelCommand], item.Rows.Select(row => row.Label));
        Assert.Equal("tunnel_command.kubernetes_port", item.Rows[1].Key);
    }

    [Fact]
    public void ANameIsCutAtEightyCharactersAndAnEmptyOneHasNone()
    {
        var item = Item(Record("long", newRecord: false, name: new string('x', 100)));
        var unnamed = Item(Record("none", newRecord: false, name: "  "));

        Assert.Equal(new string('x', 80) + "...", item.Title);
        Assert.Null(unnamed.Title);
    }

    private static ApprovalItem Item(RecordApproval record) => Assert.Single(SyncApprovalItems.Items([record], Lookup));

    private static ApprovalRow Row(ApprovalItem item, ApprovalLabel label) => Assert.Single(item.Rows, row => row.Label == label);

    private static FieldApproval Field(string field, string? current, string? pulled) => new(field, current, pulled, "f");

    private static FieldApproval Driver(string id, string? current, string? pulled)
    {
        static string? Entry(string? value) => value is null ? null : $"\"{value}\"";
        return Field("/additionalFields/" + id, Entry(current), Entry(pulled));
    }

    [Fact]
    public void EachVaultsChangesStandUnderItsName()
    {
        TeamVaultRow first = new(Team, "Production", true);
        TeamVaultRow second = new("team_2", "Production (2)", true);
        var items = SyncApprovalItems.Items(
            [
                Record("a", true, "team_2", "library_connection"),
                Record("b", true, "team_gone", "library_connection"),
                Record("c", true, Team, "library_connection"),
                Record("d", true, "team_2", "library_connection"),
            ],
            Lookup);

        var groups = SyncApprovalItems.Groups(items, [first, second, new("team_3", "Staging", true)]);

        Assert.Equal([first, second, null], groups.Select(group => group.Vault));
        Assert.Equal(["c", "a", "d", "b"], groups.SelectMany(group => group.Items).Select(item => item.Record.Record.RecordId));
        Assert.Null(Assert.Single(SyncApprovalItems.Groups(items, [])).Vault);
    }

    private static RecordApproval Record(string id, bool newRecord, params FieldApproval[] fields) =>
        Record(id, newRecord, Team, "library_connection", "Orders", fields);

    private static RecordApproval Record(
        string id,
        bool newRecord,
        string scope,
        string kind,
        params FieldApproval[] fields) =>
        Record(id, newRecord, scope, kind, "Orders", fields);

    private static RecordApproval Record(string id, bool newRecord, string name) =>
        Record(id, newRecord, Team, "library_connection", name, []);

    private static RecordApproval Record(
        string id,
        bool newRecord,
        string scope,
        string kind,
        string name,
        params FieldApproval[] fields) =>
        new(new SyncRecord(scope, kind, id), name, newRecord, "d", fields);
}
