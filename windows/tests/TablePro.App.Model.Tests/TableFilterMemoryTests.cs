using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableFilterMemoryTests : IDisposable
{
    private static readonly TableFilter ByName = new(
        FilterCombinator.Or,
        [
            new FilterRule("Name", FilterOperator.Contains, new FilterValue.One("AC")),
            new FilterRule("Id", FilterOperator.In, new FilterValue.List(["1", "2"])),
        ],
        "Id > 3");

    private static readonly TableName Artist = new("public", "Artist");

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-filters-").FullName;

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    private string Path => System.IO.Path.Combine(_directory, "table-filters.json");

    [Fact]
    public void AFilterComesBackForItsTableAfterARelaunchAndForNoOtherDatabaseOrConnection()
    {
        var connection = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        new TableFilterMemory(Path).For(connection, "shop").Remember(Artist, ByName);

        var memory = new TableFilterMemory(Path);

        Assert.True(TableFilters.Same(ByName, memory.For(connection, "shop").Recall(Artist)));
        Assert.Null(memory.For(connection, "other").Recall(Artist));
        Assert.Null(memory.For(TableFilterMemory.ConnectionKey(null, "C:\\a.sqlite"), "shop").Recall(Artist));
        Assert.Null(memory.For(connection, "shop").Recall(Artist with { Schema = "sales" }));
    }

    // This computer's connection and the team's copy of it share an id, and keep their filters apart.
    [Fact]
    public void ATeamsCopyKeepsItsFiltersApartFromTheSavedConnectionItCameFrom()
    {
        var id = Guid.NewGuid();
        var saved = TableFilterMemory.ConnectionKey(id, null);
        var copy = TableFilterMemory.ConnectionKey(new SessionTeamRow { Team = "team_1", Item = id.ToString().ToUpperInvariant() });
        new TableFilterMemory(Path).For(saved, "shop").Remember(Artist, ByName);

        var memory = new TableFilterMemory(Path);

        Assert.Null(memory.For(copy, "shop").Recall(Artist));
        Assert.Equal(copy, TableFilterMemory.ConnectionKey(new SessionTeamRow { Team = "team_1", Item = id.ToString() }));
    }

    [Fact]
    public void ADotInANameCannotMakeTwoTablesOne()
    {
        var memory = new TableFilterMemory(Path);
        var connection = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);

        memory.Remember(connection, "a.b", new TableName("c", "d"), ByName);

        Assert.Null(memory.Recall(connection, "a", new TableName("b.c", "d")));
    }

    [Fact]
    public void ADroppedTableSchemaOrDatabaseTakesItsFiltersWithIt()
    {
        var memory = new TableFilterMemory(Path);
        var connection = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        var sales = new TableName("sales", "Orders");
        memory.Remember(connection, "shop", Artist, ByName);
        memory.Remember(connection, "shop", sales, ByName);
        memory.Remember(connection, "crm", Artist, ByName);

        memory.ForgetTable(connection, "shop", Artist);
        Assert.Null(memory.Recall(connection, "shop", Artist));

        memory.ForgetSchema(connection, "shop", "sales");
        Assert.Null(memory.Recall(connection, "shop", sales));

        memory.ForgetDatabase(connection, "crm");
        Assert.Null(new TableFilterMemory(Path).Recall(connection, "crm", Artist));
    }

    [Fact]
    public void AFilterOfATableTheSchemaNoLongerListsIsForgotten()
    {
        var memory = new TableFilterMemory(Path);
        var connection = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        var kept = new TableName("sales", "orders");
        var partition = new TableName("sales", "orders.2026");
        memory.Remember(connection, "shop", kept, ByName);
        memory.Remember(connection, "shop", partition, ByName);
        memory.Remember(connection, "shop", Artist, ByName);

        Assert.Equal<string?>(["public", "sales"], [.. memory.SchemasWithFilters(connection, "shop").Order()]);

        memory.ForgetMissing(connection, "shop", "sales", new HashSet<string>(["orders"]));

        Assert.NotNull(memory.Recall(connection, "shop", kept));
        Assert.Null(memory.Recall(connection, "shop", partition));
        Assert.NotNull(memory.Recall(connection, "shop", Artist));
    }
    [Fact]
    public void ADeletedConnectionTakesTheFiltersOfEachOfItsDatabases()
    {
        var memory = new TableFilterMemory(Path);
        var deleted = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        var other = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        memory.Remember(deleted, "shop", Artist, ByName);
        memory.Remember(deleted, null, Artist, ByName);
        memory.Remember(other, "shop", Artist, ByName);

        memory.ForgetConnection(deleted);

        var again = new TableFilterMemory(Path);
        Assert.Null(again.Recall(deleted, "shop", Artist));
        Assert.Null(again.Recall(deleted, null, Artist));
        Assert.NotNull(again.Recall(other, "shop", Artist));
    }
}
