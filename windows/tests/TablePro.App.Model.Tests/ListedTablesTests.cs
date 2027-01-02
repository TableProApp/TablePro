using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ListedTablesTests : IDisposable
{
    private static readonly TableFilter Open = new(
        FilterCombinator.And,
        [new FilterRule("status", FilterOperator.Equal, new FilterValue.One("open"))],
        null);

    private readonly DirectoryInfo _folder = Directory.CreateTempSubdirectory("tablepro-listed-");

    [Fact]
    public void ADropTakesWhatWentWithItAndLeavesATableThatWasMissingBefore()
    {
        var memory = new TableFilterMemory(Path.Combine(_folder.FullName, "table-filters.json"));
        // A query tab renamed orders to sales, then events was dropped with its partition.
        foreach (var name in new[] { "orders", "events", "events_2026", "users" })
        {
            memory.Remember("id:a", "shop", new TableName("public", name), Open);
        }

        var before = new ListedTables();
        before.Add("public", ["sales", "events", "events_2026", "users"]);
        foreach (var table in before.Gone("public", ["sales", "users"]))
        {
            memory.ForgetTable("id:a", "shop", table);
        }

        Assert.NotNull(memory.Recall("id:a", "shop", new TableName("public", "orders")));
        Assert.NotNull(memory.Recall("id:a", "shop", new TableName("public", "users")));
        Assert.Null(memory.Recall("id:a", "shop", new TableName("public", "events")));
        Assert.Null(memory.Recall("id:a", "shop", new TableName("public", "events_2026")));
    }

    [Fact]
    public void ASchemaThatWasNotReadBeforeLosesNothing()
    {
        var before = new ListedTables();
        before.Add(null, ["orders"]);

        Assert.Empty(before.Gone("audit", []));
        Assert.Equal([new TableName(null, "orders")], before.Gone(null, []));
    }

    public void Dispose() => _folder.Delete(recursive: true);
}
