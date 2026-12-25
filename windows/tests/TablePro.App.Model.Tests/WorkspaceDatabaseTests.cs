using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class WorkspaceDatabaseTests
{
    [Fact]
    public void ThePickedDatabaseIsCurrentOnlyWhereDatabasesAreSchemas()
    {
        var database = new WorkspaceDatabase();
        database.Connect(DatabaseLayout.AsSchemas, "shop");
        database.Pick("crm");
        Assert.Equal("crm", database.Current);

        database.Connect(DatabaseLayout.WithSchemas, "shop");
        Assert.Equal("shop", database.Current);
    }

    [Fact]
    public void PickingTheConnectionsOwnDatabaseClearsThePick()
    {
        var database = new WorkspaceDatabase();
        database.Connect(DatabaseLayout.AsSchemas, "shop");
        database.Pick("crm");

        database.Pick("shop");

        Assert.Null(database.Default);
    }

    [Fact]
    public void AConnectionWithNoDatabaseLearnsTheOneTheServerGave()
    {
        var database = new WorkspaceDatabase();
        database.Connect(DatabaseLayout.AsSchemas, null);

        database.Learn("main");
        database.Learn(null);

        Assert.Equal("main", database.Current);
        Assert.True(database.Uses("MAIN"));
    }

    [Fact]
    public void AReconnectKeepsThePickAndForgetsWhatTheServerListed()
    {
        var database = new WorkspaceDatabase();
        database.Connect(DatabaseLayout.AsSchemas, null);
        database.Learn("main");
        database.Pick("crm");

        database.Disconnect();
        database.Connect(DatabaseLayout.AsSchemas, null);

        Assert.Equal("crm", database.Current);
        Assert.Null(database.Listed);
    }

    [Fact]
    public void DroppingThePickedDatabaseGoesBackToTheConnections()
    {
        var database = new WorkspaceDatabase();
        database.Connect(DatabaseLayout.AsSchemas, "shop");
        database.Pick("crm");

        Assert.False(database.Dropped("logs"));
        Assert.True(database.Dropped("crm"));
        Assert.Equal("shop", database.Current);
    }
}
