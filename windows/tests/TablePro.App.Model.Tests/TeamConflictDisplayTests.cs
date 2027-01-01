using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The macOS conflict sheet names the same values alike: TeamLibraryFieldConflictSheetTests.
public sealed class TeamConflictDisplayTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly DatabaseEngine Sqlite = new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite"]);

    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, []);

    // The core's field trust for the fields these cases hold.
    private static readonly ApprovalLookup Reading = new(
        type => new[] { Sqlite, Postgres }.FirstOrDefault(engine =>
            string.Equals(engine.DisplayName, type, StringComparison.OrdinalIgnoreCase)),
        key => key is "mongoHosts" or "databaseUrl",
        (_, _) => true);

    [Fact]
    public void ATeamConnectionsServerDatabaseAndSshHostsShowNoUserInfoQueryOrFragment()
    {
        var conflict = Conflict(
            ["host", "database", "sshConfig"],
            """{"name":"Prod","host":"db.example.com","database":"orders","sshConfig":{"host":"bastion","port":22}}""",
            """
            {"name":"Prod","host":"admin:s3cret@db.example.net","database":"md:reports?motherduck_token=abc",
             "sshConfig":{"host":"deploy@bastion-2.example.com","port":22,"jumpHosts":[{"host":"ops:pw@hop.example.com","port":22}]}}
            """);

        Assert.Equal("db.example.net", TeamConflicts.Shown(conflict, conflict.Theirs, "host", Reading));
        Assert.Equal("md:reports", TeamConflicts.Shown(conflict, conflict.Theirs, "database", Reading));
        Assert.Equal(
            """{"host":"bastion-2.example.com","port":22,"jumpHosts":[{"host":"hop.example.com","port":22}]}""",
            TeamConflicts.Shown(conflict, conflict.Theirs, "sshConfig", Reading));
        Assert.All(conflict.Fields, field => Assert.False(TeamConflicts.ChangedOutOfSight(conflict, field, Reading)));
    }

    [Fact]
    public void DriverFieldsStayJsonWithAUrlAmongThemNamedAsAServer()
    {
        var conflict = Conflict(
            ["additionalFields"],
            """{"name":"Shop","additionalFields":{"databaseUrl":"libsql://shop.turso.io?authToken=old","libsqlMode":"remote"}}""",
            """{"name":"Shop","additionalFields":{"databaseUrl":"libsql://u:p@shop.turso.io?authToken=new","libsqlMode":"remote"}}""");

        Assert.Equal(
            """{"databaseUrl":"libsql://shop.turso.io","libsqlMode":"remote"}""",
            TeamConflicts.Shown(conflict, conflict.Theirs, "additionalFields", Reading));
        Assert.True(TeamConflicts.ChangedOutOfSight(conflict, "additionalFields", Reading));
    }

    [Fact]
    public void AServerThatLooksLikeAnotherAndACharacterNobodySeesTellThemselvesApart()
    {
        var conflict = Conflict(
            ["host", "database"],
            """{"name":"Prod","host":"db.example.com","database":"sales"}""",
            """{"name":"Prod","host":"db.\u0435xample.com","database":"sales\u200B"}""");

        Assert.Equal(
            "db.\u0435xample.com (db.xn--xample-2of.com)", TeamConflicts.Shown(conflict, conflict.Theirs, "host", Reading));
        Assert.Equal("sales<U+200B>", TeamConflicts.Shown(conflict, conflict.Theirs, "database", Reading));
    }

    [Fact]
    public void TwoVersionsThatDifferOnlyInAHiddenPartSaySoAndOneThatVisiblyDiffersDoesNot()
    {
        var conflict = Conflict(
            ["host", "name"],
            """{"name":"Prod","host":"app:old-pass@db.example.com"}""",
            """{"name":"Production","host":"app:new-pass@db.example.com"}""");

        Assert.Equal(
            TeamConflicts.Shown(conflict, conflict.Mine, "host", Reading),
            TeamConflicts.Shown(conflict, conflict.Theirs, "host", Reading));
        Assert.True(TeamConflicts.ChangedOutOfSight(conflict, "host", Reading));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "name", Reading));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict with { Theirs = null }, "host", Reading));
    }

    [Fact]
    public void AFileEnginesPathShowsAsTypedEvenWithAHashOrAt()
    {
        var conflict = Conflict(
            ["database"],
            """{"name":"Reports","type":"SQLite","database":"report#old@2024.sqlite"}""",
            """{"name":"Reports","type":"SQLite","database":"report#new@2024.sqlite"}""");

        Assert.Equal("report#new@2024.sqlite", TeamConflicts.Shown(conflict, conflict.Theirs, "database", Reading));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "database", Reading));
    }

    [Fact]
    public void EachSideIsReadByTheEngineItsOwnTypeNames()
    {
        var conflict = Conflict(
            ["type", "database"],
            """{"name":"Reports","type":"SQLite","database":"report#2024.sqlite"}""",
            """{"name":"Reports","type":"PostgreSQL","database":"orders?sslpassword=x"}""");

        Assert.Equal("report#2024.sqlite", TeamConflicts.Shown(conflict, conflict.Mine, "database", Reading));
        Assert.Equal("orders", TeamConflicts.Shown(conflict, conflict.Theirs, "database", Reading));
    }

    [Fact]
    public void ADriverFieldTheCoreNamesADestinationLosesItsUserInfoWithNoScheme()
    {
        var conflict = Conflict(
            ["additionalFields"],
            """{"name":"Docs","additionalFields":{"mongoHosts":"admin:secret@db.example:27017","entraAccount":"ana@corp.example"}}""",
            """{"name":"Docs","additionalFields":{"mongoHosts":"admin:other@db.example:27017","entraAccount":"ana@corp.example"}}""");

        Assert.Equal(
            """{"mongoHosts":"db.example:27017","entraAccount":"ana@corp.example"}""",
            TeamConflicts.Shown(conflict, conflict.Theirs, "additionalFields", Reading));
        Assert.True(TeamConflicts.ChangedOutOfSight(conflict, "additionalFields", Reading));
    }

    [Fact]
    public void APersonalRecordShowsTheValuesThePersonsOwnDevicesWrote()
    {
        var conflict = new TeamConflict(
            new SyncRecord("personal", "connection", "C-1"),
            ["host"],
            """{"name":"Prod","host":"admin:mine@db.example.com"}""",
            """{"name":"Prod","host":"admin:theirs@db.example.com"}""",
            "ab");

        Assert.Equal("admin:theirs@db.example.com", TeamConflicts.Shown(conflict, conflict.Theirs, "host", Reading));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "host", Reading));
    }

    private static TeamConflict Conflict(IReadOnlyList<string> fields, string mine, string theirs) =>
        new(new SyncRecord(Team, "library_connection", "C-1"), fields, mine, theirs, "ab");
}
