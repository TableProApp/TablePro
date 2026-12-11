using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// A table's highlight rules are kept per connection, database, schema and table in the core's file, and go with a
// dropped table, schema, database or deleted connection, as its filter does.
public sealed class HighlightRuleMemoryTests : IDisposable
{
    private readonly DirectoryInfo _folder = Directory.CreateTempSubdirectory("tablepro-rules-");

    private string FilePath => Path.Combine(_folder.FullName, "highlight-rules.json");

    private static readonly string Connection = TableFilterMemory.ConnectionKey(Guid.Parse("4f9e0d36-0c8e-4b27-9a4e-6b8f2ad4c5e1"), null);

    [Fact]
    public void RulesComeBackPerDatabaseSchemaAndTable()
    {
        var rule = HighlightRule.New("status") with { Value = new FilterValue.One("error") };
        using (var memory = Open())
        {
            memory.For(Connection, "main").Remember(new TableName("public", "orders"), [rule]);
        }

        using var again = Open();
        var scope = again.For(Connection, "main");
        Assert.True(Assert.Single(scope.Recall(new TableName("public", "orders"))).SameAs(rule));
        Assert.Empty(scope.Recall(new TableName("audit", "orders")));
        Assert.Empty(again.For(Connection, "main2").Recall(new TableName("public", "orders")));
        Assert.Empty(again.For(Connection, null).Recall(new TableName("public", "orders")));
    }

    [Fact]
    public void ADropOrADeleteTakesTheRulesWithIt()
    {
        using var memory = Open();
        var rule = HighlightRule.New("status") with { Value = new FilterValue.One("x") };
        var orders = new TableName("public", "orders");
        var users = new TableName("public", "users");
        var other = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
        memory.Remember(Connection, "main", orders, [rule]);
        memory.Remember(Connection, "main", users, [rule]);
        memory.Remember(Connection, "logs", orders, [rule]);
        memory.Remember(other, "main", orders, [rule]);

        Assert.Equal(["public"], memory.SchemasWithRules(Connection, "main"));
        memory.ForgetMissing(Connection, "main", "public", new HashSet<string> { "users" });
        Assert.Empty(memory.Recall(Connection, "main", orders));
        Assert.Single(memory.Recall(Connection, "main", users));
        memory.ForgetTable(Connection, "main", users);
        Assert.Empty(memory.Recall(Connection, "main", users));
        memory.ForgetDatabase(Connection, "logs");
        Assert.Empty(memory.Recall(Connection, "logs", orders));
        memory.Remember(Connection, "main", orders, [rule]);
        memory.ForgetConnection(Connection);
        Assert.Empty(memory.Recall(Connection, "main", orders));
        Assert.Single(memory.Recall(other, "main", orders));
    }

    public void Dispose() => _folder.Delete(recursive: true);

    private HighlightRuleMemory Open() => new(HighlightRuleFile.Open(FilePath));
}
