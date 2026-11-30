using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SyncApprovalItemsTests
{
    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Prefer, TlsMode.Require, TlsMode.VerifyCa, TlsMode.VerifyFull],
        ServerNameOverride = ServerNameOverride.AnyRoute,
        SupportsClientIdentity = true,
    };

    private static readonly DatabaseEngine SqlServer = new("mssql", "SQL Server", DataModel.Relational, 1433, [])
    {
        SupportsIntegratedAuth = true,
    };

    private static readonly DatabaseEngine Sqlite = new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite"]);

    private static readonly SavedConnection Local = new(
        Guid.Parse("11111111-1111-1111-1111-111111111111"),
        "Orders",
        "postgres",
        "db.local",
        5432,
        "orders",
        "app",
        new TlsSettings(TlsMode.Require));

    private static readonly ApprovalLookup Lookup = new(
        type => new[] { Postgres, SqlServer, Sqlite }.FirstOrDefault(engine =>
            string.Equals(engine.DisplayName, type, StringComparison.OrdinalIgnoreCase)
            || string.Equals(engine.Id, type, StringComparison.OrdinalIgnoreCase)),
        id => string.Equals(id, Local.Id.ToString(), StringComparison.OrdinalIgnoreCase) ? Local : null);

    [Fact]
    public void AChangedConnectionShowsEachValueFromThisPcsToThePulledOne()
    {
        var item = Item(Record(Local.Id.ToString()!, newRecord: false, Field("/host", "\"db.local\"", "\"db.other\"")));

        Assert.Equal("Orders", item.Title);
        Assert.Equal(ApprovalRecordKind.Connection, item.Kind);
        Assert.False(item.IsNew);
        Assert.False(item.IsTeam);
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
            Field("/ssh_config/enabled", null, "false"),
            Field("/startup_commands", null, "null")));

        Assert.True(item.IsNew);
        Assert.Equal([ApprovalLabel.Type, ApprovalLabel.Host], item.Rows.Select(row => row.Label));
        Assert.All(item.Rows, row => Assert.Null(row.From));
    }

    [Fact]
    public void ATeamCopyNamesItsFieldsInTheConnectionsWordsAndShowsInTheTeamSection()
    {
        var item = Item(Record(
            "team-row",
            newRecord: false,
            "team_alpha",
            "library_connection",
            Field("/type", "\"PostgreSQL\"", "\"PostgreSQL\""),
            Field("/sshConfig/host", "\"bastion\"", "\"jump\"")));

        Assert.True(item.IsTeam);
        Assert.Equal(ApprovalRecordKind.TeamConnection, item.Kind);
        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.SshHost && row.To == new ApprovalValue.Text("jump"));
    }

    [Fact]
    public void AFileEngineShowsItsFileAndNoServerRows()
    {
        var item = Item(Record(
            "file",
            newRecord: false,
            Field("/type", "\"SQLite\"", "\"SQLite\""),
            Field("/host", "\"a\"", "\"b\""),
            Field("/database", "\"C:\\\\a.db\"", "\"C:\\\\b.db\""),
            Field("/ssh_config/host", "\"a\"", "\"b\""),
            Field("/ssl_config/mode", "\"Disabled\"", "\"Required\"")));

        var row = Assert.Single(item.Rows, row => row.Label != ApprovalLabel.Type);
        Assert.Equal(ApprovalLabel.File, row.Label);
        Assert.Equal(new ApprovalValue.Text("C:\\b.db"), row.To);
    }

    [Fact]
    public void WindowsAuthenticationShowsWhereTheEngineHasItAndHidesTheUserName()
    {
        var sqlServer = Item(Record(
            "mssql",
            newRecord: false,
            Field("/type", "\"SQL Server\"", "\"SQL Server\""),
            Field("/auth_mode", "\"password\"", "\"kerberos\""),
            Field("/username", "\"sa\"", "\"admin\"")));
        var postgres = Item(Record(
            "pg",
            newRecord: false,
            Field("/type", "\"PostgreSQL\"", "\"PostgreSQL\""),
            Field("/auth_mode", "\"password\"", "\"kerberos\"")));

        var auth = Assert.Single(sqlServer.Rows, row => row.Label == ApprovalLabel.Authentication);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthPassword), auth.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthWindows), auth.To);
        Assert.DoesNotContain(sqlServer.Rows, row => row.Label == ApprovalLabel.UserName);
        Assert.DoesNotContain(postgres.Rows, row => row.Label == ApprovalLabel.Authentication);
    }

    [Fact]
    public void TheTlsRowsFollowTheModeAsTheFormDoes()
    {
        var off = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/ssl_config/mode", "\"Required\"", "\"Disabled\""),
            Field("/ssl_config/ca_certificate_path", null, "\"ca.pem\""),
            Field("/ssl_config/client_certificate_path", null, "\"client.pem\"")));
        var verifying = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/ssl_config/mode", "\"Required\"", "\"Verify Identity\""),
            Field("/ssl_config/ca_certificate_path", null, "\"ca.pem\""),
            Field("/ssl_config/server_name", null, "\"db.internal\"")));

        var mode = Assert.Single(off.Rows);
        Assert.Equal(ApprovalLabel.Encryption, mode.Label);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsRequire), mode.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TlsDisable), mode.To);
        Assert.Equal(
            [ApprovalLabel.Encryption, ApprovalLabel.CaCertificate, ApprovalLabel.CertificateHostName],
            verifying.Rows.Select(row => row.Label));
    }

    [Fact]
    public void AnEngineThisBuildDoesNotHoldShowsEveryValue()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/type", "\"Oracle\"", "\"Oracle\""),
            Field("/ssh_config/remote_file_path", null, "\"/srv/a.db\""),
            Field("/network_options/replica_set", null, "\"rs0\"")));

        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.RemoteFile);
        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.ReplicaSet);
    }

    [Fact]
    public void ARemoteFileIsNeverThisPcsForAnEngineItHolds()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/ssh_config/enabled", "false", "true"),
            Field("/ssh_config/remote_file_path", null, "\"/srv/a.db\"")));

        Assert.Equal([ApprovalLabel.SshTunnel], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void ChoicesReadInTheFormsWords()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/safe_mode_level", "\"silent\"", "\"safeModeFull\""),
            Field("/ai_policy", "\"never\"", "\"alwaysAllow\""),
            Field("/external_access", "\"blocked\"", "\"readWrite\""),
            Field("/ssh_config/enabled", "false", "true"),
            Field("/ssh_config/auth_method", "\"privateKey\"", "\"SSH Agent\"")));

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SafeModeOff), Row(item, ApprovalLabel.SafeMode).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SafeModeReadOnly), Row(item, ApprovalLabel.SafeMode).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AiAllow), Row(item, ApprovalLabel.AiAssistant).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.ExternalReadWrite), Row(item, ApprovalLabel.ExternalClients).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SshPrivateKey), Row(item, ApprovalLabel.SshAuthentication).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SshAgent), Row(item, ApprovalLabel.SshAuthentication).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.On), Row(item, ApprovalLabel.SshTunnel).To);
    }

    [Fact]
    public void ADriverFieldDoesNotShowForAnEngineThisPcConnectsToThroughTheCore()
    {
        var onlyDriverFields = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/additional_fields/usePgpass", "{\"id\":\"usePgpass\",\"value\":\"false\"}", null),
            Field("/additional_fields/promptForPassword", "{\"id\":\"promptForPassword\",\"value\":\"\"}", null)));
        var withHost = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/additional_fields/awsAuth", null, "{\"id\":\"awsAuth\",\"value\":\"profile\"}"),
            Field("/host", "\"db.local\"", "\"db.other\"")));

        Assert.Empty(onlyDriverFields.Rows);
        Assert.Equal([ApprovalLabel.Host], withHost.Rows.Select(row => row.Label));
    }

    [Fact]
    public void ADriverFieldReadsByItsIdAndValueForAnEngineThisBuildDoesNotHold()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/type", "\"Oracle\"", "\"Oracle\""),
            Field("/additional_fields/authSource", "{\"id\":\"authSource\",\"value\":\"\"}", "{\"id\":\"authSource\",\"value\":\"admin\"}")));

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
            Local.Id.ToString()!,
            newRecord: false,
            Field("/host", "\"db.local\"", "\"db.local\""),
            Field("/database", null, "null"),
            Field("/port", "5432", "5432"),
            Field("/ssh_config/enabled", "true", "true"),
            Field("/ssh_config/jump_hosts", hosts, hosts),
            Field("/username", "\"app\"", "\"admin\"")));

        Assert.Equal([ApprovalLabel.UserName], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void AnEmptyValueAndNoValueShowApart()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/host", "\"\"", null)));

        var row = Row(item, ApprovalLabel.Host);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Empty), row.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.NotSet), row.To);
    }

    [Fact]
    public void ValuesThatOnlyReadAlikeStillShow()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/username", "\"ad<U+202E>min\"", "\"ad\\u202Emin\""),
            Field("/ssh_config/enabled", "true", "true"),
            Field("/ssh_profile_id", "\"AAAAAAAA-0000-0000-0000-000000000001\"", "\"AAAAAAAA-0000-0000-0000-000000000002\"")));

        Assert.Equal([ApprovalLabel.UserName, ApprovalLabel.SshProfile], item.Rows.Select(row => row.Label));
        Assert.Equal(Row(item, ApprovalLabel.UserName).From, Row(item, ApprovalLabel.UserName).To);
        Assert.Equal(Row(item, ApprovalLabel.SshProfile).From, Row(item, ApprovalLabel.SshProfile).To);
    }

    [Fact]
    public void TheAiSettingsThatWaitReadInTheSettingsPagesWords()
    {
        var item = Item(Record(
            "ai",
            newRecord: false,
            "personal",
            "windows_settings",
            Field("/options/aiProvider", "\"OpenAI\"", "\"OpenAICompatible\""),
            Field("/options/compatibleAddress", "\"http://localhost:11434/v1\"", "\"https://llm.example/v1\"")));

        Assert.Equal(ApprovalRecordKind.Settings, item.Kind);
        var provider = Row(item, ApprovalLabel.AiProvider);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AiProviderOpenAI), provider.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AiProviderCompatible), provider.To);
        Assert.Equal(new ApprovalValue.Text("https://llm.example/v1"), Row(item, ApprovalLabel.AiServerAddress).To);
    }

    [Fact]
    public void NoProviderReadsAsOffAndAnOptionThisBuildDoesNotKnowKeepsItsKey()
    {
        var item = Item(Record(
            "ai",
            newRecord: false,
            "personal",
            "windows_settings",
            Field("/options/aiProvider", "\"Anthropic\"", "null"),
            Field("/options/newerOption", "1", "2")));

        var provider = Row(item, ApprovalLabel.AiProvider);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AiProviderAnthropic), provider.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Off), provider.To);
        Assert.Equal("newerOption", Assert.Single(item.Rows, row => row.Label is null).Key);
    }

    [Fact]
    public void CommandsShowWholeAndAHiddenCharacterShowsItsCodePoint()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/startup_commands", null, "\"SET a = 1;\\nSET b = 2;\""),
            Field("/username", "\"app\"", "\"ad\\u202Emin\"")));

        Assert.Equal(new ApprovalValue.Code("SET a = 1;\nSET b = 2;"), Row(item, ApprovalLabel.StartupCommands).To);
        Assert.Equal(new ApprovalValue.Text("ad<U+202E>min"), Row(item, ApprovalLabel.UserName).To);
    }

    [Fact]
    public void JumpHostsShowEveryMemberButTheirIdOneLineEach()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/ssh_config/enabled", "true", "true"),
            Field(
                "/ssh_config/jump_hosts",
                "[]",
                "[{\"id\":\"h1\",\"host\":\"bastion\",\"port\":22,\"username\":\"ops\",\"zone\":\"eu\"}]")));

        var row = Row(item, ApprovalLabel.JumpHosts);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.None), row.From);
        var line = Assert.Single(Assert.IsType<ApprovalValue.Lines>(row.To).Items);
        Assert.Equal(
            [
                new ApprovalMember(ApprovalLabel.UserName, "username", new ApprovalValue.Text("ops")),
                new ApprovalMember(ApprovalLabel.Host, "host", new ApprovalValue.Text("bastion")),
                new ApprovalMember(ApprovalLabel.Port, "port", new ApprovalValue.Text("22")),
                new ApprovalMember(null, "zone", new ApprovalValue.Text("eu")),
            ],
            line);
    }

    [Fact]
    public void AProfileReadsByNameOnlyWhenItWaitsBesideTheConnection()
    {
        var profile = "AAAAAAAA-0000-0000-0000-000000000001";
        var items = SyncApprovalItems.Items(
            [
                Record(
                    "conn",
                    newRecord: false,
                    Field("/ssh_config/enabled", "true", "true"),
                    Field("/ssh_profile_id", null, $"\"{profile}\""),
                    Field("/credential_profile_id", null, "\"BBBBBBBB-0000-0000-0000-000000000002\"")),
                Record(profile.ToLowerInvariant(), newRecord: true, "personal", "ssh_profile", name: "Bastion", Field("/host", null, "\"b\"")),
            ],
            Lookup);

        Assert.Equal(new ApprovalValue.Text("Bastion"), Row(items[0], ApprovalLabel.SshProfile).To);
        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.ProfileFromAnotherDevice),
            Row(items[0], ApprovalLabel.CredentialProfile).To);
        Assert.Equal(ApprovalRecordKind.SshProfile, items[1].Kind);
    }

    [Fact]
    public void RowsThatWouldReadAlikeAlsoNameTheirMember()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/type", "\"Oracle\"", "\"Oracle\""),
            Field("/ssh_config/totp", "1", "2"),
            Field("/ssh_config/enabled", "false", "true")));

        Assert.Equal(["totp", "enabled"], item.Rows.Where(row => row.Label == ApprovalLabel.SshTunnel).Select(row => row.Member));
    }

    [Fact]
    public void RowsGoDestinationFirstAsTheFormOrdersThem()
    {
        var item = Item(Record(
            Local.Id.ToString()!,
            newRecord: false,
            Field("/ai_policy", "\"never\"", "\"askEachTime\""),
            Field("/port", "5432", "6432"),
            Field("/host", "\"a\"", "\"b\"")));

        Assert.Equal([ApprovalLabel.Host, ApprovalLabel.Port, ApprovalLabel.AiAssistant], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void ANameIsCutAtEightyCharactersAndAnEmptyOneHasNone()
    {
        var item = Item(Record("long", newRecord: false, name: new string('x', 100)));
        var unnamed = Item(Record("none", newRecord: false, name: "  "));

        Assert.Equal(new string('x', 80) + "...", item.Title);
        Assert.Null(unnamed.Title);
    }

    [Theory]
    [InlineData(true, false, ApprovalIntro.Personal)]
    [InlineData(false, true, ApprovalIntro.Team)]
    [InlineData(true, true, ApprovalIntro.Both)]
    [InlineData(false, false, ApprovalIntro.Both)]
    public void TheIntroNamesWhoMadeTheChanges(bool personal, bool team, ApprovalIntro expected) =>
        Assert.Equal(expected, SyncApprovalItems.Intro(personal, team));

    private static ApprovalItem Item(RecordApproval record) => Assert.Single(SyncApprovalItems.Items([record], Lookup));

    private static ApprovalRow Row(ApprovalItem item, ApprovalLabel label) => Assert.Single(item.Rows, row => row.Label == label);

    private static FieldApproval Field(string field, string? current, string? pulled) => new(field, current, pulled, "f");

    private static RecordApproval Record(string id, bool newRecord, params FieldApproval[] fields) =>
        Record(id, newRecord, "personal", "connection", "Orders", fields);

    private static RecordApproval Record(
        string id,
        bool newRecord,
        string scope,
        string kind,
        params FieldApproval[] fields) =>
        Record(id, newRecord, scope, kind, "Orders", fields);

    private static RecordApproval Record(string id, bool newRecord, string name) =>
        Record(id, newRecord, "personal", "connection", name, []);

    private static RecordApproval Record(
        string id,
        bool newRecord,
        string scope,
        string kind,
        string name,
        params FieldApproval[] fields) =>
        new(new SyncRecord(scope, kind, id), name, newRecord, "d", fields);
}
