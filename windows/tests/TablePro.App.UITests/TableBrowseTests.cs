using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ATableFiltersItsRowsAndShowsItsStructure(string theme)
    {
        using var app = AppSession.Launch(theme);

        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var status = app.Find("TableStatus");
        Assert.Contains(
            " of 3,503 rows",
            AppSession.WaitForText(status, text => text.Contains(" of 3,503", StringComparison.Ordinal)),
            StringComparison.Ordinal);

        // The bar opens on one row, the first column and its first operator; GenreId 5 picks 12 of Track's rows.
        app.Find("FilterButton").Patterns.Toggle.Pattern.Toggle();
        app.Front();
        var column = app.Find("FilterColumn0").AsComboBox();
        column.Select("GenreId");
        column.Collapse();
        Assert.Equal("equals", app.Find("FilterOperator0").AsComboBox().SelectedItem?.Text);
        app.Find("FilterValue0").AsTextBox().Text = "5";
        var apply = app.Find("ApplyFilterButton");
        Assert.True(Retry.WhileFalse(() => apply.IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
        apply.AsButton().Invoke();
        Assert.StartsWith(
            "Rows: 12 ",
            AppSession.WaitForText(status, text => text.StartsWith("Rows: 12 ", StringComparison.Ordinal)),
            StringComparison.Ordinal);
        Assert.Equal("5", app.WaitForCell(app.Find("ResultsGrid"), 0, 4, value => value == "5"));
        app.Screenshot("50-table-filter");

        app.Find("ClearFilterButton").AsButton().Invoke();
        Assert.Contains(
            " of 3,503 rows",
            AppSession.WaitForText(status, text => text.Contains(" of 3,503", StringComparison.Ordinal)),
            StringComparison.Ordinal);

        // A table the sample's connection may change shows its structure in the designer (docs/decisions/0034).
        app.Click(app.Find("TableStructureItem"), () => app.TryFind("DesignColumns") is { IsOffscreen: false });
        var columns = app.Find("DesignColumns");
        var first = app.Find("DesignColumnName").AsTextBox();
        Assert.True(Retry.WhileFalse(() => first.Text == "TrackId", AppSession.Wait, throwOnTimeout: false).Success);

        // SQLite lists a table's indexes in name order, so the album's comes first.
        app.Click(app.Find("StructureIndexesItem"), () => app.TryFind("DesignIndexes") is { IsOffscreen: false });
        var indexes = app.Find("DesignIndexes");
        Assert.NotNull(app.FindByName("IFK_TrackAlbumId", indexes));
        Assert.NotNull(app.FindByName("AlbumId", indexes));
        Assert.NotNull(columns);
        app.Screenshot("51-table-structure");

        app.Click(app.Find("StructureDdlItem"), () => app.TryFind("StructureDdl") is { IsOffscreen: false });
        var ddl = string.Empty;
        Retry.WhileFalse(
            () => (ddl = app.Find("StructureDdl").AsTextBox().Text).Contains("CREATE TABLE", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false);
        Assert.Contains("CREATE TABLE", ddl, StringComparison.Ordinal);
        Assert.True(app.Find("CopyDdlButton").IsEnabled);
        app.Screenshot("52-table-ddl");
    }
    [Theory]
    [MemberData(nameof(Themes))]
    public void AFilterIsSavedAsAPresetAndOpensTheTable(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        AppSession.WaitForText(app.Find("TableStatus"), text => text.Contains(" of 3,503", StringComparison.Ordinal));
        app.Find("FilterButton").Patterns.Toggle.Pattern.Toggle();
        app.Front();
        var column = app.Find("FilterColumn0").AsComboBox();
        column.Select("GenreId");
        column.Collapse();
        app.Find("FilterValue0").AsTextBox().Text = "5";

        OpenFilterPresets(app);
        app.FindMenuItem("Save filter as preset...").Patterns.Invoke.Pattern.Invoke();
        app.Find("FilterPresetNameBox").AsTextBox().Text = "Rock and roll";
        app.Screenshot("54-filter-preset-name");
        app.PressDialogButton();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("FilterPresetNameBox") is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);

        OpenFilterPresets(app);
        app.FindMenuItem("Rock and roll").Patterns.Invoke.Pattern.Invoke();
        AppSession.WaitForText(app.Find("TableStatus"), text => text.StartsWith("Rows: 12 ", StringComparison.Ordinal));
        OpenFilterPresets(app);
        app.FindMenuItem("Open this table with the applied filter").Patterns.Invoke.Pattern.Invoke();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("FilterIsDefault") is { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);

        OpenFilterPresets(app);
        Assert.NotNull(app.FindMenuItem("Rock and roll (default)"));
        app.Screenshot("55-filter-presets");
        app.FindMenuItem("Remove default filter").Patterns.Invoke.Pattern.Invoke();
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("FilterIsDefault") is null or { IsOffscreen: true },
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    // The button is off while a filter is applied.
    private static void OpenFilterPresets(AppSession app)
    {
        var button = app.Find("FilterPresetsButton").AsButton();
        Assert.True(Retry.WhileFalse(() => button.IsEnabled, AppSession.Wait, throwOnTimeout: false).Success);
        button.Invoke();
    }
}
