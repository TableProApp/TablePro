using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void AColumnIsAddedAndDroppedInTheDesignerAndANewTableIsCreated(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.Click(app.FindByName("Genre", tree), () => app.TryFind("TableStatus") is not null);
        app.Click(app.Find("TableStructureItem"), () => app.TryFind("DesignColumns") is { IsOffscreen: false });
        var columns = app.Find("DesignColumns");
        Assert.True(Retry.WhileFalse(() => Rows(columns) == 2, AppSession.Wait, throwOnTimeout: false).Success);

        // An added column is marked and counted, and adding only runs straight through the gate.
        app.Click(app.Find("DesignAddColumn"), () => Rows(columns) == 3);
        var name = NameBoxes(columns)[2];
        name.Text = "Origin";
        var pending = app.Find("DesignPending");
        Assert.Equal("1 unsaved change", AppSession.WaitForText(pending, text => text == "1 unsaved change"));
        Assert.Equal("Added", AppSession.WaitForItemStatus(() => RowItems(columns)[2], "Added"));
        app.Screenshot("252-designer-added-column");
        app.Click(app.Find("DesignSave"), () => AppSession.TextOf(app.Find("DesignPending")).Length == 0
            || app.TryFind("DesignReviewStatements") is not null);
        // Safe Mode on the runner can ask before every write.
        if (app.TryFind("DesignReviewStatements") is not null)
        {
            app.PressDialogButton("Apply");
        }

        Assert.True(Retry.WhileFalse(
            () => NameBoxes(app.Find("DesignColumns")).Select(box => box.Text).SequenceEqual(["GenreId", "Name", "Origin"]),
            AppSession.Wait,
            throwOnTimeout: false).Success);

        // Removing it loses data, so the review asks first and names it.
        columns = app.Find("DesignColumns");
        app.Click(RemoveButtons(columns)[2], () => AppSession.TextOf(app.Find("DesignPending")) == "1 unsaved change");
        Assert.Equal("Removed", AppSession.WaitForItemStatus(() => RowItems(app.Find("DesignColumns"))[2], "Removed"));
        app.Click(app.Find("DesignSave"), () => app.TryFind("DesignReviewStatements") is not null);
        Assert.Contains("Origin", app.Find("DesignReviewStatements").Name, StringComparison.Ordinal);
        app.Screenshot("253-designer-review");
        app.PressDialogButton("Apply");
        Assert.True(Retry.WhileFalse(
            () => app.TryFind("DesignReviewStatements") is null && Rows(app.Find("DesignColumns")) == 2,
            AppSession.Wait,
            throwOnTimeout: false).Success);

        // New Table... opens the designer on an empty draft, and the created table takes the tab's place.
        app.RightClick(app.FindByName("Genre", tree), () => app.TryFindMenuItem("New Table...") is not null);
        app.Click(app.FindMenuItem("New Table..."), () => app.TryFind("DesignTableName") is { IsOffscreen: false });
        app.Find("DesignTableName").AsTextBox().Text = "Gadget";
        var fresh = app.Find("DesignColumns");
        app.Click(app.Find("DesignAddColumn"), () => Rows(fresh) == 1);
        app.Click(app.Find("NewTableSqlItem"), () => app.TryFind("DesignSql") is { IsOffscreen: false });
        var sql = app.Find("DesignSql").AsTextBox();
        Assert.True(Retry.WhileFalse(
            () => sql.Text.Contains("CREATE TABLE", StringComparison.Ordinal) && sql.Text.Contains("Gadget", StringComparison.Ordinal),
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Screenshot("254-new-table");
        // The created table's own tab takes the draft's place, shown on its Structure.
        var tabs = app.Find("Tabs");
        app.Click(app.Find("DesignSave"), () => tabs.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("Gadget"))) is not null);
        var createdItem = tabs.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("Gadget")));
        Assert.NotNull(createdItem);
        var created = createdItem.AsTabItem();
        var selected = Retry.WhileFalse(() => created.IsSelected, AppSession.Wait, throwOnTimeout: false).Success;
        var designed = Retry.WhileFalse(
            () => app.Window.FindAllDescendants(condition => condition.ByAutomationId("DesignColumns"))
                .Any(list => !list.IsOffscreen && NameBoxes(list).Select(box => box.Text).SequenceEqual(["column_1"])),
            AppSession.Wait,
            throwOnTimeout: false).Success;
        // Taken before the checks, so the artifact shows what the tab held when one fails.
        app.Screenshot("255-new-table-created");
        Assert.True(selected);
        Assert.True(designed);
        Assert.Null(tabs.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("New Table"))));
    }

    private static AutomationElement[] RowItems(AutomationElement list) =>
        list.FindAllDescendants(condition => condition.ByAutomationId("DesignColumnRow"));

    private static int Rows(AutomationElement list) => RowItems(list).Length;

    private static TextBox[] NameBoxes(AutomationElement list) =>
        [.. list.FindAllDescendants(condition => condition.ByAutomationId("DesignColumnName")).Select(box => box.AsTextBox())];

    private static AutomationElement[] RemoveButtons(AutomationElement list) =>
        list.FindAllDescendants(condition => condition.ByAutomationId("DesignRemoveColumn"));
}
