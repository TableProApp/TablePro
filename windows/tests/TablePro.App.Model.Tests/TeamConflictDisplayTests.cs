using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The macOS conflict sheet names the same values alike: TeamLibraryFieldConflictSheetTests.
public sealed class TeamConflictDisplayTests
{
    private const string Team = "team_01h455vb4pex5vsknk084sn02q";

    private static readonly DatabaseEngine Sqlite = new("sqlite", "SQLite", DataModel.Relational, null, ["sqlite"]);

    private static readonly ApprovalLookup Lookup = new(type =>
        string.Equals(type, Sqlite.DisplayName, StringComparison.OrdinalIgnoreCase) ? Sqlite : null);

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

        Assert.Equal("db.example.net", TeamConflicts.Shown(conflict, conflict.Theirs, "host", opensFile: false));
        Assert.Equal("md:reports", TeamConflicts.Shown(conflict, conflict.Theirs, "database", opensFile: false));
        Assert.Equal(
            """{"host":"bastion-2.example.com","port":22,"jumpHosts":[{"host":"hop.example.com","port":22}]}""",
            TeamConflicts.Shown(conflict, conflict.Theirs, "sshConfig", opensFile: false));
        Assert.All(conflict.Fields, field => Assert.False(TeamConflicts.ChangedOutOfSight(conflict, field, opensFile: false)));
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
            TeamConflicts.Shown(conflict, conflict.Theirs, "additionalFields", opensFile: false));
        Assert.True(TeamConflicts.ChangedOutOfSight(conflict, "additionalFields", opensFile: false));
    }

    [Fact]
    public void TwoVersionsThatDifferOnlyInAHiddenPartSaySoAndOneThatVisiblyDiffersDoesNot()
    {
        var conflict = Conflict(
            ["host", "name"],
            """{"name":"Prod","host":"app:old-pass@db.example.com"}""",
            """{"name":"Production","host":"app:new-pass@db.example.com"}""");

        Assert.Equal(
            TeamConflicts.Shown(conflict, conflict.Mine, "host", opensFile: false),
            TeamConflicts.Shown(conflict, conflict.Theirs, "host", opensFile: false));
        Assert.True(TeamConflicts.ChangedOutOfSight(conflict, "host", opensFile: false));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "name", opensFile: false));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict with { Theirs = null }, "host", opensFile: false));
    }

    [Fact]
    public void AFileEnginesPathShowsAsTypedEvenWithAHashOrAt()
    {
        var conflict = Conflict(
            ["database"],
            """{"name":"Reports","type":"SQLite","database":"report#old@2024.sqlite"}""",
            """{"name":"Reports","type":"SQLite","database":"report#new@2024.sqlite"}""");
        var opensFile = TeamConflicts.OpensFile(conflict, Lookup);

        Assert.True(opensFile);
        Assert.Equal("report#new@2024.sqlite", TeamConflicts.Shown(conflict, conflict.Theirs, "database", opensFile));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "database", opensFile));
        Assert.False(TeamConflicts.OpensFile(conflict with { Mine = """{"type":"PostgreSQL"}""", Theirs = null }, Lookup));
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

        Assert.Equal("admin:theirs@db.example.com", TeamConflicts.Shown(conflict, conflict.Theirs, "host", opensFile: false));
        Assert.False(TeamConflicts.ChangedOutOfSight(conflict, "host", opensFile: false));
    }

    private static TeamConflict Conflict(IReadOnlyList<string> fields, string mine, string theirs) =>
        new(new SyncRecord(Team, "library_connection", "C-1"), fields, mine, theirs, "ab");
}
