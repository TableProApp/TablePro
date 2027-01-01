using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class FilterPresetTests
{
    private static readonly TableName Orders = new("public", "orders");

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
                Assert.NotNull(first);
                Assert.NotNull(second);
                Assert.Equal("Open (2)", second!.Name);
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
}
