using System.Globalization;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;
using TablePro.Testing;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void ACellsValueFiltersTheTableAndTheTableOpensAgainWithIt(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");
        app.Click(app.FindByName("Genre", tree), () => app.TryFind("TableStatus") is not null);
        Assert.True(ShowsRows(app.Find("TableStatus"), 25));
        var grid = app.Find("ResultsGrid");
        Assert.Equal("Rock", app.WaitForCell(grid, 0, 1, value => value == "Rock"));

        app.RightClick(CellOf(grid, 0, 1), () => app.TryFindMenuItem("Filter") is not null);
        var equal = app.OpenSubmenu("Filter", "Name = “Rock”");
        Assert.NotNull(app.TryFindMenuItem("Name != “Rock”"));
        app.Screenshot("98-filter-by-cell-menu");
        app.Click(equal);
        Assert.True(ShowsRows(app.Find("TableStatus"), 1));
        Assert.Equal("Rock", app.Find("FilterValue0").AsTextBox().Text);
        app.Screenshot("99-filter-by-cell");

        var tabs = app.Find("Tabs");
        bool Open() => tabs.FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.TabItem).And(condition.ByName("Genre"))) is not null;
        app.Chord(() => !Open(), VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_W);
        app.Click(app.FindByName("Genre", tree), () => app.TryFind("TableStatus") is not null);

        Assert.True(ShowsRows(app.Find("TableStatus"), 1));
        Assert.Equal("Rock", app.Find("FilterValue0").AsTextBox().Text);
        app.Screenshot("100-filter-kept-for-table");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void TruncateAndDropWaitForSaveAndRunAsOneReviewedChange(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");

        // Track's foreign key points at Genre, so emptying it is refused before anything is asked.
        app.RightClick(app.FindByName("Genre", tree), () => app.TryFindMenuItem("Truncate...") is not null);
        app.Click(
            app.FindMenuItem("Truncate..."),
            () => app.Window.FindFirstDescendant(condition => condition.ByName("Cannot truncate table")) is not null);
        Assert.NotNull(app.Window.FindFirstDescendant(condition =>
            condition.ByAutomationId("CloseButton").And(condition.ByName("Close"))));
        app.Screenshot("101-truncate-refused");
        app.CloseDialog();

        app.RightClick(app.FindByName("PlaylistTrack", tree), () => app.TryFindMenuItem("Truncate...") is not null);
        app.Click(app.FindMenuItem("Truncate..."), () => app.TryFind("CatalogStatements") is not null);
        Assert.Equal("DELETE FROM \"PlaylistTrack\";", app.Find("CatalogStatements").Name);
        app.Screenshot("102-truncate-question");
        app.PressDialogButton("Truncate");

        // Nothing ran yet: the row says it waits, and the bar offers Save.
        app.FindByName("PlaylistTrack, truncated on save", tree);
        app.Find("PendingSaveButton");
        app.Screenshot("262-truncate-waits-for-save");

        // A drop takes the place of the truncate waiting on the same table.
        app.RightClick(app.FindByName("PlaylistTrack", tree), () => app.TryFindMenuItem("Cancel truncate") is not null);
        app.Click(app.FindMenuItem("Drop..."), () => app.TryFind("CatalogStatements") is not null);
        Assert.Equal("DROP TABLE \"PlaylistTrack\";", app.Find("CatalogStatements").Name);
        app.Screenshot("103-drop-question");
        app.PressDialogButton("Drop");
        app.FindByName("PlaylistTrack, dropped on save", tree);

        app.Click(app.Find("PendingSaveButton"), () => app.TryFind("SaveReviewStatements") is not null);
        Assert.Equal("DROP TABLE \"PlaylistTrack\";", app.Find("SaveReviewStatements").Name);
        app.Screenshot("263-pending-save-review");
        app.PressDialogButton("Execute");

        Assert.True(Retry.WhileFalse(
            () => tree.FindFirstDescendant(condition => condition.ByName("PlaylistTrack")) is null
                && app.TryFind("PendingSaveButton") is not { IsOffscreen: false },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Screenshot("104-table-dropped");

        // A dropped view waits the same way, and Discard takes every waiting change back.
        app.TypeInto("Query 1", "CREATE VIEW RockTracks AS SELECT Name FROM Track WHERE GenreId = 1");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Done", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        app.Chord(
            () => tree.FindFirstDescendant(condition => condition.ByName("Views, 1")) is not null,
            VirtualKeyShort.F5);
        app.FindByName("Views, 1", tree).Patterns.ExpandCollapse.Pattern.Expand();
        app.RightClick(app.FindByName("RockTracks", tree), () => app.TryFindMenuItem("Drop...") is not null);
        app.Click(app.FindMenuItem("Drop..."), () => app.TryFind("CatalogStatements") is not null);
        Assert.Equal("DROP VIEW \"RockTracks\";", app.Find("CatalogStatements").Name);
        app.Screenshot("264-drop-view-question");
        app.PressDialogButton("Drop");
        app.FindByName("RockTracks, dropped on save", tree);
        app.Click(
            app.Find("PendingDiscardButton"),
            () => app.Window.FindFirstDescendant(condition => condition.ByAutomationId("PrimaryButton")) is not null);
        app.PressDialogButton("Discard changes");
        Assert.True(Retry.WhileFalse(
            () => tree.FindFirstDescendant(condition => condition.ByName("RockTracks, dropped on save")) is null
                && tree.FindFirstDescendant(condition => condition.ByName("RockTracks")) is not null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ATableRowOpensIntoItsColumnsIndexesAndForeignKeys(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        var tree = app.Find("ObjectTree");

        app.FindByName("Track", tree).Patterns.ExpandCollapse.Pattern.Expand();
        var columns = app.FindByNamePrefix("Columns,", tree);
        columns.Patterns.ExpandCollapse.Pattern.Expand();
        app.FindByName("TrackId", tree);
        app.FindByNamePrefix("Indexes,", tree).Patterns.ExpandCollapse.Pattern.Expand();
        app.FindByNamePrefix("Foreign keys,", tree).Patterns.ExpandCollapse.Pattern.Expand();
        Assert.NotNull(app.FindByNamePrefix("TrackId, INTEGER", tree));
        app.Screenshot("265-table-structure-in-tree");

        // A column opens its table on Structure.
        app.Click(app.FindByName("TrackId", tree), () => app.TryFind("StructureSections") is { IsOffscreen: false });
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AConnectTimeoutIsCheckedSavedAndShownAgain(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_postgres", form), () => app.TryFind("HostBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = "Slow link";
        app.Find("HostBox", form).AsTextBox().Text = "db.example.com";
        var timeout = OpenConnectTimeout(app, form);

        timeout.Text = "0";
        app.Find("SaveButton", form).AsButton().Invoke();
        Assert.True(Retry.WhileFalse(
            () => app.Find("ConnectTimeoutBox", form).Properties.FullDescription.ValueOrDefault == "Enter 1 to 600 seconds",
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.Screenshot("266-connect-timeout-refused", form);

        timeout.Text = "45";
        app.Find("SaveButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        app.RightClick(app.FindByNamePrefix("Slow link,", app.Find("ConnectionTree")));
        app.FindMenuItem("Edit...").Patterns.Invoke.Pattern.Invoke();
        var edit = app.WaitForWindow("Edit connection");
        Assert.Equal("45", OpenConnectTimeout(app, edit).Text);
        app.Screenshot("267-connect-timeout", edit);
        app.Find("CancelButton", edit).AsButton().Invoke();
        app.WaitForClose("Edit connection");
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AQueryResultExportsAsSqlInsert(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.TypeInto("Query 1", "SELECT GenreId, Name FROM Genre");
        app.Chord(
            () => app.Find("QueryStatus").Name.StartsWith("Rows: ", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        var grid = app.Find("ResultsGrid");
        app.WaitForCell(grid, 0, 1, value => value == "Rock");

        app.RightClick(CellOf(grid, 0, 1), () => app.TryFindMenuItem("Export results...") is not null);
        Assert.Null(app.TryFindMenuItem("Filter"));
        app.Click(app.FindMenuItem("Export results..."), () => app.TryFind("ExportFormats") is not null);
        var sqlInsert = app.FindByName("SQL INSERT", app.Find("ExportFormats"));
        app.Click(sqlInsert);
        app.Screenshot("105-export-result-as-sql-insert");
        app.CloseDialog();
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void ASchemaIsCreatedFromTheDatabaseMenuAndItsDropWaitsForSave(string theme)
    {
        Assert.SkipUnless(SshTestEnvironment.Available, "Requires the Windows PostgreSQL fixture.");
        using var app = AppSession.Launch(theme);
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_postgres", form), () => app.TryFind("HostBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = "PostgreSQL schemas";
        app.Find("HostBox", form).AsTextBox().Text = "127.0.0.1";
        app.Find("PortBox", form).AsTextBox().Text = SshTestEnvironment.DatabasePort.ToString(CultureInfo.InvariantCulture);
        app.Find("UserBox", form).AsTextBox().Text = "tablepro_ssh";
        app.Find("DatabaseBox", form).AsTextBox().Text = "tablepro_ssh";
        app.Find("PasswordInput", form).Patterns.Value.Pattern.SetValue(SshTestEnvironment.DatabasePassword);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");
        var tree = app.Find("ObjectTree");
        app.FindByName("ssh_proof", tree);

        // The dialog shows the options PostgreSQL names for a new database, each starting on the server's own.
        app.Click(app.Find("DatabaseMenu"), () => app.TryFindMenuItem("New database...") is not null);
        app.Click(app.FindMenuItem("New database..."), () => app.TryFind("CatalogName") is not null);
        Assert.NotNull(app.TryFind("CatalogOwner"));
        Assert.NotNull(app.TryFind("CatalogEncoding"));
        app.Find("CatalogName").AsTextBox().Text = "tablepro_shop";
        Assert.Equal(
            "CREATE DATABASE \"tablepro_shop\";",
            AppSession.WaitForText(app.Find("CatalogStatements"), text => text.Length > 0));
        app.Screenshot("106-new-database");
        app.CloseDialog();
        Assert.True(Retry.WhileTrue(() => app.TryFind("CatalogName") is not null, AppSession.Wait, throwOnTimeout: false).Success);

        app.Click(app.Find("DatabaseMenu"), () => app.TryFindMenuItem("New schema...") is not null);
        app.Click(app.FindMenuItem("New schema..."), () => app.TryFind("CatalogName") is not null);
        // PostgreSQL keeps 63 bytes of a name, so nothing is planned and a bar says so in place of the statement.
        app.Find("CatalogName").AsTextBox().Text = new string('x', 64);
        app.Find("CatalogPlanError");
        Assert.False(app.Find("PrimaryButton").IsEnabled);
        Assert.True(app.TryFind("CatalogStatements") is not { } empty || AppSession.TextOf(empty).Length == 0);
        app.Find("CatalogName").AsTextBox().Text = "tablepro_sales";
        Assert.Equal(
            "CREATE SCHEMA \"tablepro_sales\";",
            AppSession.WaitForText(app.Find("CatalogStatements"), text => text.Length > 0));
        Assert.True(app.TryFind("CatalogPlanError") is null or { IsOffscreen: true });
        app.Screenshot("107-new-schema");
        // Enter creates, from the name it was typed in.
        app.Find("CatalogName").Focus();
        app.Chord(() => app.TryFind("CatalogName") is null, VirtualKeyShort.RETURN);
        var sales = Retry.WhileNull(
                () => tree.FindFirstDescendant(condition => condition.ByName("tablepro_sales")),
                AppSession.Wait,
                throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The new schema did not show.");

        app.RightClick(sales, () => app.TryFindMenuItem("Drop schema “tablepro_sales”...") is not null);
        app.Click(app.FindMenuItem("Drop schema “tablepro_sales”..."), () => app.TryFind("CatalogStatements") is not null);
        Assert.Equal("DROP SCHEMA \"tablepro_sales\";", app.Find("CatalogStatements").Name);
        app.Screenshot("108-drop-schema");
        app.PressDialogButton("Drop");

        // Nothing ran yet: the row says it waits, and its menu takes the drop back.
        var waiting = app.FindByName("tablepro_sales, dropped on save", tree);
        app.RightClick(waiting, () => app.TryFindMenuItem("Cancel drop of “tablepro_sales”") is not null);
        app.Click(app.FindMenuItem("Cancel drop of “tablepro_sales”"));
        app.RightClick(
            app.FindByName("tablepro_sales", tree),
            () => app.TryFindMenuItem("Drop schema “tablepro_sales”...") is not null);
        app.Click(app.FindMenuItem("Drop schema “tablepro_sales”..."), () => app.TryFind("CatalogStatements") is not null);
        app.PressDialogButton("Drop");
        app.FindByName("tablepro_sales, dropped on save", tree);

        app.Click(app.Find("PendingSaveButton"), () => app.TryFind("SaveReviewStatements") is not null);
        Assert.Equal("DROP SCHEMA \"tablepro_sales\";", app.Find("SaveReviewStatements").Name);
        app.PressDialogButton("Execute");
        Assert.True(Retry.WhileFalse(
            () => tree.FindFirstDescendant(condition => condition.ByName("tablepro_sales, dropped on save")) is null
                && tree.FindFirstDescendant(condition => condition.ByName("tablepro_sales")) is null,
            AppSession.Wait,
            throwOnTimeout: false).Success);
    }

    // A second click folds the expander, and on a server's form its cards open past the fold, realized only in view.
    private static TextBox OpenConnectTimeout(AppSession app, Window form)
    {
        var header = app.Find("OptionsExpander", form)
            .FindAllDescendants(condition => condition.ByControlType(ControlType.Button))
            .FirstOrDefault(button => button.Patterns.ExpandCollapse.IsSupported);
        Assert.NotNull(header);
        header.Patterns.ExpandCollapse.Pattern.Expand();
        var page = app.Find("DetailsPage", form).Patterns.Scroll.Pattern;
        // The page grows while the cards open, so its end moves until they have.
        Assert.True(
            Retry.WhileFalse(
                () =>
                {
                    page.SetScrollPercent(-1, 100);
                    return app.TryFind("ConnectTimeoutBox", form) is { IsOffscreen: false };
                },
                AppSession.Wait,
                throwOnTimeout: false).Success,
            "The connect timeout box stayed out of view.");
        return app.Find("ConnectTimeoutBox", form).AsTextBox();
    }
}
