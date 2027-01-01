using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class CompareRowsTests
{
    private static readonly SchemaEntry Public = new("public", IsDefault: true, IsSystem: false);
    private static readonly SchemaEntry Sales = new("sales", IsDefault: false, IsSystem: false);

    [Fact]
    public void EachTableHasItsStepsAndItsRefusal()
    {
        var comparison = new SchemaComparison(
            [
                Diff("orders", "orders", TableDiffStatus.Differs.Instance),
                Diff("added", null, TableDiffStatus.OnlyInSource.Instance),
                Diff(null, "old", TableDiffStatus.OnlyInTarget.Instance),
                Diff("same", "same", TableDiffStatus.Identical.Instance),
                Diff("broken", "broken", new TableDiffStatus.Unreadable(UnreadableSide.Target)),
            ],
            [
                Step("old", SyncAction.Drop, new DestructiveChange.DropTable("old")),
                Step("added", SyncAction.Create),
                Step("added", SyncAction.AddForeignKeys),
            ],
            [new RefusedTable(new TableName("target", "orders"), SchemaSyncRefusal.Partitioned.Instance)],
            "DROP TABLE old;",
            ScriptUndoesItself: false,
            HasChanges: true,
            RequiresConfirmation: true);

        var rows = CompareRows.Of(comparison);

        Assert.Equal(["orders", "added", "old", "same", "broken"], rows.Select(row => row.Table.Name));
        Assert.Equal(SchemaSyncRefusal.Partitioned.Instance, rows[0].Refusal);
        Assert.Equal([SyncAction.Create, SyncAction.AddForeignKeys], rows[1].Steps.Select(step => step.Action));
        Assert.True(rows[2].LosesData);
        Assert.Equal(new CompareSummary(3, 1, 1, 1, LosesData: true), CompareRows.Summarize(rows));
    }

    [Fact]
    public void AConnectionIsComparedWithItselfOnlyInAnotherSchema()
    {
        Assert.False(CompareRows.CanCompare(sameSession: true, "public", "public"));
        Assert.True(CompareRows.CanCompare(sameSession: true, "sales", "public"));
        Assert.True(CompareRows.CanCompare(sameSession: false, "public", "public"));
    }

    [Fact]
    public void ASideStartsOnItsOwnSchemaUnlessThatIsTheOtherSide()
    {
        Assert.Equal(Public, CompareRows.FirstChoice([Sales, Public], null));
        Assert.Equal(Sales, CompareRows.FirstChoice([Sales, Public], "public"));
        Assert.Equal(Public, CompareRows.FirstChoice([Public], "public"));
        Assert.Null(CompareRows.FirstChoice([], null));
    }

    private static TableDiffEntry Diff(string? source, string? target, TableDiffStatus status) => new(
        source is null ? null : new TableName("source", source),
        target is null ? null : new TableName("target", target),
        status,
        HasChanges: false,
        [],
        []);

    private static SyncStep Step(string table, SyncAction action, params DestructiveChange[] destructive) =>
        new(new TableName("target", table), action, ["SELECT 1"], destructive, 1);
}
