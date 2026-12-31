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

    private static readonly ApprovalLookup Lookup = new(
        type => new[] { Postgres, SqlServer, Sqlite }.FirstOrDefault(engine =>
            string.Equals(engine.DisplayName, type, StringComparison.OrdinalIgnoreCase)
            || string.Equals(engine.Id, type, StringComparison.OrdinalIgnoreCase)));

    private static readonly FieldApproval StillPostgres = Field("/type", "\"PostgreSQL\"", "\"PostgreSQL\"");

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
            Field("/sshConfig/enabled", null, "false"),
            Field("/sshProfileId", null, "null")));

        Assert.True(item.IsNew);
        Assert.Equal([ApprovalLabel.Type, ApprovalLabel.Host], item.Rows.Select(row => row.Label));
        Assert.All(item.Rows, row => Assert.Null(row.From));
    }

    [Fact]
    public void ATeamCopysCamelCaseKeysReadInTheConnectionsWords()
    {
        var item = Item(Record(
            "team-row",
            newRecord: false,
            StillPostgres,
            Field("/sshConfig/enabled", "true", "true"),
            Field("/sshConfig/host", "\"bastion\"", "\"jump\""),
            Field("/sslConfig/caCertificatePath", "\"a.pem\"", "\"b.pem\"")));

        Assert.Equal([ApprovalLabel.SshHost, ApprovalLabel.CaCertificate], item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Text("jump"), Row(item, ApprovalLabel.SshHost).To);
    }

    [Fact]
    public void ASqlServerSignInReadsInTheFormsWordsAndNoOtherEngineShowsIt()
    {
        FieldApproval[] signIn =
        [
            Field(
                "/additionalFields/mssqlAuthMethod",
                "{\"id\":\"mssqlAuthMethod\",\"value\":\"sql\"}",
                "{\"id\":\"mssqlAuthMethod\",\"value\":\"entra\"}"),
            Field("/additionalFields/entraSignIn", null, "{\"id\":\"entraSignIn\",\"value\":\"token\"}"),
        ];

        var shown = Item(Record(
            "orders", newRecord: false, [Field("/type", "\"SQL Server\"", "\"SQL Server\""), .. signIn]));
        var other = Item(Record("shop", newRecord: false, [StillPostgres, .. signIn]));

        var method = Row(shown, ApprovalLabel.Authentication);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthPassword), method.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.AuthEntraId), method.To);
        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.EntraAccessToken), Row(shown, ApprovalLabel.EntraSignIn).To);
        Assert.Empty(other.Rows);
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
    public void AFileEngineShowsItsFileAndNoServerRows()
    {
        var item = Item(Record(
            "file",
            newRecord: false,
            Field("/type", "\"SQLite\"", "\"SQLite\""),
            Field("/host", "\"a\"", "\"b\""),
            Field("/database", "\"C:\\\\a.db\"", "\"C:\\\\b.db\""),
            Field("/sshConfig/host", "\"a\"", "\"b\""),
            Field("/sslConfig/mode", "\"Disabled\"", "\"Required\"")));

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
            Field("/authMode", "\"password\"", "\"kerberos\""),
            Field("/username", "\"sa\"", "\"admin\"")));
        var postgres = Item(Record("pg", newRecord: false, StillPostgres, Field("/authMode", "\"password\"", "\"kerberos\"")));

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
            "shop",
            newRecord: false,
            StillPostgres,
            Field("/sslConfig/mode", "\"Required\"", "\"Disabled\""),
            Field("/sslConfig/caCertificatePath", null, "\"ca.pem\""),
            Field("/sslConfig/clientCertificatePath", null, "\"client.pem\"")));
        var verifying = Item(Record(
            "shop",
            newRecord: false,
            StillPostgres,
            Field("/sslConfig/mode", "\"Required\"", "\"Verify Identity\""),
            Field("/sslConfig/caCertificatePath", null, "\"ca.pem\""),
            Field("/sslConfig/serverName", null, "\"db.internal\"")));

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
            Field("/sshConfig/remoteFilePath", null, "\"/srv/a.db\""),
            Field("/networkOptions/replicaSet", null, "\"rs0\"")));

        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.RemoteFile);
        Assert.Contains(item.Rows, row => row.Label == ApprovalLabel.ReplicaSet);
    }

    [Fact]
    public void ARemoteFileIsNeverThisPcsForAnEngineItHolds()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            StillPostgres,
            Field("/sshConfig/enabled", "false", "true"),
            Field("/sshConfig/remoteFilePath", null, "\"/srv/a.db\"")));

        Assert.Equal([ApprovalLabel.SshTunnel], item.Rows.Select(row => row.Label));
    }

    [Fact]
    public void ChoicesReadInTheFormsWords()
    {
        var item = Item(Record(
            "shop",
            newRecord: false,
            StillPostgres,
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
    public void ADriverFieldDoesNotShowForAnEngineThisPcConnectsToThroughTheCore()
    {
        var onlyDriverFields = Item(Record(
            "shop",
            newRecord: false,
            StillPostgres,
            Field("/additionalFields/usePgpass", "{\"id\":\"usePgpass\",\"value\":\"false\"}", null),
            Field("/additionalFields/promptForPassword", "{\"id\":\"promptForPassword\",\"value\":\"\"}", null)));
        var withHost = Item(Record(
            "shop",
            newRecord: false,
            StillPostgres,
            Field("/additionalFields/awsAuth", null, "{\"id\":\"awsAuth\",\"value\":\"profile\"}"),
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
            Field("/additionalFields/authSource", "{\"id\":\"authSource\",\"value\":\"\"}", "{\"id\":\"authSource\",\"value\":\"admin\"}")));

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
                "[{\"id\":\"h1\",\"host\":\"bastion\",\"port\":22,\"username\":\"ops\",\"authMethod\":\"SSH Agent\",\"zone\":\"eu\"}]")));

        var row = Row(item, ApprovalLabel.JumpHosts);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.None), row.From);
        var line = Assert.Single(Assert.IsType<ApprovalValue.Lines>(row.To).Items);
        Assert.Equal(
            [
                new ApprovalMember(ApprovalLabel.UserName, "username", new ApprovalValue.Text("ops")),
                new ApprovalMember(ApprovalLabel.Host, "host", new ApprovalValue.Text("bastion")),
                new ApprovalMember(ApprovalLabel.Port, "port", new ApprovalValue.Text("22")),
                new ApprovalMember(ApprovalLabel.Authentication, "authMethod", new ApprovalValue.Word(ApprovalWord.SshAgent)),
                new ApprovalMember(null, "zone", new ApprovalValue.Text("eu")),
            ],
            line);
    }

    [Fact]
    public void RowsThatWouldReadAlikeAlsoNameTheirMember()
    {
        var item = Item(Record(
            "other",
            newRecord: false,
            Field("/type", "\"Oracle\"", "\"Oracle\""),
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
            StillPostgres,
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
            newRecord: false,
            Field("/type", "\"SQLite\"", "\"SQLite\""),
            Field("/database", "\"report#old@2024.sqlite\"", "\"report#new@2024.sqlite\"")));

        var row = Row(item, ApprovalLabel.File);
        Assert.Equal(new ApprovalValue.Text("report#old@2024.sqlite"), row.From);
        Assert.Equal(new ApprovalValue.Text("report#new@2024.sqlite"), row.To);
        Assert.False(row.ChangedOutOfSight);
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
                ApprovalLabel.Type, ApprovalLabel.TunnelMethod, ApprovalLabel.SsmTargetKind, ApprovalLabel.SsmTagKey,
                ApprovalLabel.SsmTagValue, ApprovalLabel.AwsProfile, ApprovalLabel.AwsRegion,
            ],
            item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelAwsSsm), Row(item, ApprovalLabel.TunnelMethod).To);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SsmTargetTag), Row(item, ApprovalLabel.SsmTargetKind).To);
        Assert.Equal(new ApprovalValue.Text("bastion"), Row(item, ApprovalLabel.SsmTagValue).To);
    }

    [Fact]
    public void OnlyTheMembersOfThePresetsMethodShow()
    {
        var item = Item(Record(
            "k8s",
            newRecord: false,
            StillPostgres,
            Field("/tunnelCommand/awsTarget", "\"i-0123456789abcdef0\"", null),
            Field("/tunnelCommand/awsRegion", "\"eu-west-1\"", null),
            Field("/tunnelCommand/kubernetesContext", null, "\"prod\""),
            Field("/tunnelCommand/kubernetesNamespace", null, "\"db\""),
            Field("/tunnelCommand/kubernetesResource", null, "\"service/postgres\""),
            Field("/tunnelCommand/method", "\"awsSSM\"", "\"kubectl\"")));

        Assert.Equal(
            [
                ApprovalLabel.TunnelMethod, ApprovalLabel.KubernetesResource, ApprovalLabel.KubernetesNamespace,
                ApprovalLabel.KubernetesContext,
            ],
            item.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelAwsSsm), Row(item, ApprovalLabel.TunnelMethod).From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelKubectl), Row(item, ApprovalLabel.TunnelMethod).To);
    }

    [Fact]
    public void OnlyTheRowsOfTheSsmTargetKindShow()
    {
        var byTag = Item(Record(
            "ssm",
            newRecord: false,
            StillPostgres,
            Field("/tunnelCommand/awsTagKey", null, "\"Role\""),
            Field("/tunnelCommand/awsTagValue", null, "\"bastion\""),
            Field("/tunnelCommand/awsTarget", "\"i-0123456789abcdef0\"", null),
            Field("/tunnelCommand/awsTargetKind", "\"instance\"", "\"tag\"")));
        var byId = Item(Record(
            "ssm",
            newRecord: false,
            StillPostgres,
            Field("/tunnelCommand/awsTagKey", "\"Role\"", null),
            Field("/tunnelCommand/awsTarget", null, "\"mi-0123456789abcdef0\""),
            Field("/tunnelCommand/awsTargetKind", "\"tag\"", "\"instance\"")));

        Assert.Equal(
            [ApprovalLabel.SsmTargetKind, ApprovalLabel.SsmTagKey, ApprovalLabel.SsmTagValue],
            byTag.Rows.Select(row => row.Label));
        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.SsmTargetInstance),
            Row(byTag, ApprovalLabel.SsmTargetKind).From);
        Assert.Equal([ApprovalLabel.SsmTargetKind, ApprovalLabel.SsmTarget], byId.Rows.Select(row => row.Label));
        Assert.Equal(new ApprovalValue.Text("mi-0123456789abcdef0"), Row(byId, ApprovalLabel.SsmTarget).To);
    }

    [Fact]
    public void APulledCustomCommandReadsAsNotUsedFromATeamAndShowsNoMembers()
    {
        var item = Item(Record(
            "legacy",
            newRecord: false,
            StillPostgres,
            Field("/tunnelCommand/kubernetesResource", "\"service/postgres\"", "\"service/other\""),
            Field("/tunnelCommand/awsTarget", null, "\"i-0123456789abcdef0\""),
            Field("/tunnelCommand/method", "\"kubectl\"", "\"custom\"")));

        var row = Assert.Single(item.Rows);
        Assert.Equal(ApprovalLabel.TunnelMethod, row.Label);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelKubectl), row.From);
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.TunnelCustomNotFromTeam), row.To);
    }

    [Fact]
    public void AMethodTheCoreDoesNotReadShowsAsSentAndNotUsedFromATeam()
    {
        var item = Item(Record(
            "newer",
            newRecord: false,
            StillPostgres,
            Field("/tunnelCommand/gcpInstance", null, "\"db-proxy\""),
            Field("/tunnelCommand/kubernetesResource", null, "\"service/postgres\""),
            Field("/tunnelCommand/method", "\"awsSSM\"", "\"kube\\u202Ectl\"")));

        var row = Assert.Single(item.Rows);
        Assert.Equal(ApprovalLabel.TunnelMethod, row.Label);
        Assert.Equal(new ApprovalValue.NotFromTeam("kube<U+202E>ctl"), row.To);
    }

    [Fact]
    public void AMemberThisBuildCannotNameShowsByItsKeyUnderTheTunnel()
    {
        var item = Item(Record(
            "newer",
            newRecord: false,
            StillPostgres,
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
