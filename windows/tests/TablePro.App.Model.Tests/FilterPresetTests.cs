using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class FilterPresetTests
{
    private static readonly TableName Orders = new("public", "orders");

    private static readonly TableFilter Open = new(
        FilterCombinator.And,
        [new FilterRule("status", FilterOperator.Equal, new FilterValue.One("open"))],
        null);

    [Fact]
    public void MemoryPersistsPresetsAndDefaultFilterPerTable()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-presets-").FullName;
        try
        {
            var path = Path.Combine(directory, "filter-presets.json");
            var open = new TableFilter(
                FilterCombinator.And,
                [new FilterRule("status", FilterOperator.Equal, new FilterValue.One("open"))],
                null);
            var urgent = new TableFilter(
                FilterCombinator.And,
                [new FilterRule("priority", FilterOperator.Equal, new FilterValue.One("high"))],
                null);

            using (var memory = new FilterPresetMemory(FilterPresetFile.Open(path)))
            {
                var scope = memory.For("id:1", "app");
                var first = scope.SavePreset(Orders, new FilterPreset(Guid.NewGuid(), "Open", open, 10));
                var second = scope.SavePreset(Orders, new FilterPreset(Guid.NewGuid(), "Open", urgent, 20));
                Assert.Equal("Open", first.Name);
                Assert.Equal("Open (2)", second.Name);
                scope.SetDefaultFilter(Orders, open);
            }

            using (var reopened = new FilterPresetMemory(FilterPresetFile.Open(path)))
            {
                var scope = reopened.For("id:1", "app");
                var presets = scope.Presets(Orders);
                Assert.Equal(["Open (2)", "Open"], presets.Select(preset => preset.Name));
                Assert.True(TableFilters.Same(open, scope.DefaultFilter(Orders)));
                Assert.Equal("Urgent", scope.RenamePreset(Orders, presets[0].Id, "Urgent"));
                Assert.True(scope.DeletePreset(Orders, presets[1].Id));
                scope.SetDefaultFilter(Orders, null);
                Assert.Null(scope.DefaultFilter(Orders));
            }
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }
    [Fact]
    public void ADeletedConnectionTakesItsPresetsAndDefaultsWithIt()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-presets-").FullName;
        try
        {
            using var memory = new FilterPresetMemory(
                FilterPresetFile.Open(Path.Combine(directory, "filter-presets.json")));
            var deleted = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
            var other = TableFilterMemory.ConnectionKey(Guid.NewGuid(), null);
            foreach (var scope in new[] { memory.For(deleted, "app"), memory.For(deleted, "logs"), memory.For(other, "app") })
            {
                scope.SavePreset(Orders, new FilterPreset(Guid.NewGuid(), "Open", Open, 10));
                scope.SetDefaultFilter(Orders, Open);
            }

            memory.ForgetConnections([deleted]);

            Assert.Empty(memory.For(deleted, "app").Presets(Orders));
            Assert.Null(memory.For(deleted, "app").DefaultFilter(Orders));
            Assert.Empty(memory.For(deleted, "logs").Presets(Orders));
            Assert.Single(memory.For(other, "app").Presets(Orders));
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }

    [Fact]
    public void AChangeTheFileRefusesIsSaidAndNotKept()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-presets-").FullName;
        try
        {
            var path = Path.Combine(directory, "filter-presets.json");
            File.WriteAllText(path, "{\"version\":99}");
            using var memory = new FilterPresetMemory(FilterPresetFile.Open(path));
            var scope = memory.For("id:1", "app");

            var refused = Assert.Throws<TableProException>(
                () => scope.SavePreset(Orders, new FilterPreset(Guid.NewGuid(), "Open", Open, 10)));
            Assert.Throws<TableProException>(() => scope.SetDefaultFilter(Orders, Open));
            memory.ForgetConnections(["id:1"]);

            Assert.Equal("storage.document_newer_version", refused.Error.Code);
            Assert.Empty(scope.Presets(Orders));
            Assert.Equal("{\"version\":99}", File.ReadAllText(path));
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }
}
