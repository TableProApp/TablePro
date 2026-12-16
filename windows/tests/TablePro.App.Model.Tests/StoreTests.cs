using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class StoreTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-model-").FullName;

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    private string File(string name) => Path.Combine(_directory, name);

    [Fact]
    public void TheActiveProjectIsKeptAndAFileWithoutOneShowsAllConnections()
    {
        var path = File("settings.json");
        Assert.Null(new SettingsStore(path).Load().ActiveProjectId);
        var project = Guid.NewGuid();

        var store = new SettingsStore(path);
        store.Save(new AppSettings { ActiveProjectId = project });

        Assert.Equal(project, store.Load().ActiveProjectId);
        Assert.Contains("\"activeProjectId\"", System.IO.File.ReadAllText(path), StringComparison.Ordinal);
        store.Save(store.Load() with { ActiveProjectId = null });
        Assert.Null(store.Load().ActiveProjectId);
    }

    [Fact]
    public void ShortcutOverridesRoundTripAsAMapAndDropBadEntries()
    {
        var path = File("settings.json");
        var store = new SettingsStore(path);
        store.Save(new AppSettings
        {
            ShortcutOverrides = new ShortcutOverrideMap
            {
                ["newTab"] = "ctrl+shift+j",
                ["refresh"] = string.Empty,
                ["addRow"] = "ctrl+alt+x",
            },
        });

        Assert.Contains("\"shortcutOverrides\"", System.IO.File.ReadAllText(path), StringComparison.Ordinal);
        var loaded = store.Load().ShortcutOverrides;
        Assert.Equal("ctrl+shift+j", loaded["newTab"]);
        Assert.Equal(string.Empty, loaded["refresh"]);
        Assert.False(loaded.ContainsKey("addRow"));
    }

    [Fact]
    public void SettingsComeBackAsSaved()
    {
        var store = new SettingsStore(File("settings.json"));
        var saved = new AppSettings { Theme = AppTheme.Dark, ReopenSession = false, RowLimit = 500, QueryTimeoutSeconds = 30 };

        store.Save(saved);

        Assert.Equal(saved, store.Load());
    }

    [Fact]
    public void TheCountThresholdComesBackAsSavedAndAFileWithoutOneCountsBelowAHundredThousand()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark", "pageSize": 500 }""");
        Assert.Equal(100_000, new SettingsStore(path).Load().CountRowsIfEstimateLessThan);

        var store = new SettingsStore(path);
        store.Save(new AppSettings { CountRowsIfEstimateLessThan = AppSettings.AlwaysCount });
        Assert.Equal(AppSettings.AlwaysCount, store.Load().CountRowsIfEstimateLessThan);

        System.IO.File.WriteAllText(path, """{ "countRowsIfEstimateLessThan": -5 }""");
        Assert.Equal(0, new SettingsStore(path).Load().CountRowsIfEstimateLessThan);
    }

    [Fact]
    public void ResultsKeptPerRunComeBackAsSavedAndAFileWithoutThemKeepsEveryResult()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark" }""");
        Assert.Equal(0, new SettingsStore(path).Load().ResultSetsKeptPerRun);

        var store = new SettingsStore(path);
        store.Save(new AppSettings { ResultSetsKeptPerRun = 200 });
        Assert.Equal(200, store.Load().ResultSetsKeptPerRun);
        Assert.Contains("\"resultSetsKeptPerRun\": 200", System.IO.File.ReadAllText(path), StringComparison.Ordinal);

        System.IO.File.WriteAllText(path, """{ "resultSetsKeptPerRun": -3 }""");
        Assert.Equal(0, new SettingsStore(path).Load().ResultSetsKeptPerRun);
    }

    [Fact]
    public void TheSetupGuideStartsUnseenOnTableProKeysAndBothComeBackAsSaved()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark" }""");
        var before = new SettingsStore(path).Load();
        Assert.False(before.SetupGuideSeen);
        Assert.Null(before.ShortcutPreset);

        var store = new SettingsStore(path);
        store.Save(new AppSettings { SetupGuideSeen = true, ShortcutPreset = " dbeaver " });
        var after = store.Load();

        Assert.True(after.SetupGuideSeen);
        Assert.Equal("dbeaver", after.ShortcutPreset);
        var json = System.IO.File.ReadAllText(path);
        Assert.Contains("\"setupGuideSeen\": true", json, StringComparison.Ordinal);
        Assert.Contains("\"shortcutPreset\": \"dbeaver\"", json, StringComparison.Ordinal);

        System.IO.File.WriteAllText(path, """{ "shortcutPreset": "   " }""");
        Assert.Null(new SettingsStore(path).Load().ShortcutPreset);
    }

    [Fact]
    public void AMissingOrBrokenSettingsFileGivesTheDefaults()
    {
        var path = File("settings.json");
        var missing = new SettingsStore(path).Load();
        System.IO.File.WriteAllText(path, "{ not json");
        var broken = new SettingsStore(path).Load();

        Assert.Equal(new AppSettings(), missing);
        Assert.Equal(new AppSettings(), broken);
        Assert.True(missing.ReopenSession);
    }

    [Fact]
    public void AFileThatNamesSomeValuesKeepsTheDefaultsForTheRest()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark" }""");

        var settings = new SettingsStore(path).Load();

        Assert.Equal(new AppSettings { Theme = AppTheme.Dark }, settings);
    }

    [Fact]
    public void ValuesOutOfRangeAreBroughtBackIn()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(
            path,
            """{ "theme": "Dark", "rowLimit": 0, "editorFontSize": 400, "queryTimeoutSeconds": -5, "pageSize": 1 }""");

        var settings = new SettingsStore(path).Load();

        Assert.Equal(AppTheme.Dark, settings.Theme);
        Assert.Equal(1, settings.RowLimit);
        Assert.Equal(36, settings.EditorFontSize);
        Assert.Equal(0, settings.QueryTimeoutSeconds);
        Assert.Equal(10, settings.PageSize);
    }

    [Fact]
    public void ARowLimitPastAMillionIsKeptUpToTheCoresLargest()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "rowLimit": 5000000 }""");
        var kept = new SettingsStore(path).Load();
        System.IO.File.WriteAllText(path, """{ "rowLimit": 2147483647 }""");
        var largest = new SettingsStore(path).Load();

        Assert.Equal(5_000_000, kept.RowLimit);
        Assert.Equal(AppSettings.MaxRowLimit, largest.RowLimit);
    }

    [Fact]
    public void DisplayAndHistorySettingsComeBackAsSavedAndStartAsMacOSStartsThem()
    {
        var path = File("settings.json");
        var fresh = new SettingsStore(path).Load();
        var store = new SettingsStore(path);
        store.Save(new AppSettings
        {
            EditorFontFamily = "Consolas",
            GridFontFamily = "Segoe UI",
            GridFontSize = 12,
            NullDisplay = "(null)",
            HistoryRetentionDays = 30,
            HistoryMaxEntries = 1_000,
        });
        var saved = store.Load();

        Assert.Null(fresh.EditorFontFamily);
        Assert.Null(fresh.GridFontFamily);
        Assert.Equal(14, fresh.GridFontSize);
        Assert.Equal("NULL", fresh.NullDisplay);
        Assert.Equal(90, fresh.HistoryRetentionDays);
        Assert.Equal(10_000, fresh.HistoryMaxEntries);
        Assert.Equal(("Consolas", "Segoe UI", 12.0), (saved.EditorFontFamily, saved.GridFontFamily, saved.GridFontSize));
        Assert.Equal(("(null)", 30, 1_000), (saved.NullDisplay, saved.HistoryRetentionDays, saved.HistoryMaxEntries));
    }

    [Fact]
    public void WrappingTextInCellsStartsOffAndComesBackAsSaved()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark" }""");
        var store = new SettingsStore(path);
        var older = store.Load();

        store.Save(older with { GridWrapText = true });

        Assert.False(new AppSettings().GridWrapText);
        Assert.False(older.GridWrapText);
        Assert.True(store.Load().GridWrapText);
        Assert.False(store.Load().WordWrap);
    }

    [Fact]
    public void TheGridsRowHeightDateFormatAndStripesStartAsMacOSStartsThemAndComeBackAsSaved()
    {
        var path = File("settings.json");
        var store = new SettingsStore(path);
        var fresh = new AppSettings();

        store.Save(fresh with
        {
            GridRowHeight = GridRowHeight.Spacious,
            GridDateFormat = GridDateFormat.EuShort,
            GridAlternateRows = false,
        });
        var saved = store.Load();
        var written = System.IO.File.ReadAllText(path);
        System.IO.File.WriteAllText(path, """{ "gridRowHeight": 9, "gridDateFormat": 42 }""");
        var unknown = store.Load();

        Assert.Equal(
            (GridRowHeight.Normal, GridDateFormat.Iso, true),
            (fresh.GridRowHeight, fresh.GridDateFormat, fresh.GridAlternateRows));
        Assert.Equal(
            (GridRowHeight.Spacious, GridDateFormat.EuShort, false),
            (saved.GridRowHeight, saved.GridDateFormat, saved.GridAlternateRows));
        Assert.Contains("\"gridRowHeight\": \"Spacious\"", written, StringComparison.Ordinal);
        Assert.Contains("\"gridDateFormat\": \"EuShort\"", written, StringComparison.Ordinal);
        Assert.Equal(
            (GridRowHeight.Normal, GridDateFormat.Iso, true),
            (unknown.GridRowHeight, unknown.GridDateFormat, unknown.GridAlternateRows));
    }

    [Fact]
    public void CsvExportOptionsStartAsTheCoresDefaultsAndComeBackAsSaved()
    {
        var path = File("settings.json");
        var store = new SettingsStore(path);
        var fresh = new AppSettings();
        var saved = new AppSettings
        {
            CsvNullToEmpty = false,
            CsvLineBreakToSpace = true,
            CsvHeaderRow = false,
            CsvSanitizeFormulas = true,
            CsvDelimiter = CsvExportDelimiter.Pipe,
            CsvQuote = CsvExportQuote.Always,
            CsvLineBreak = CsvExportLineBreak.CrLf,
            CsvDecimal = CsvExportDecimal.Comma,
        };

        store.Save(saved);
        var loaded = store.Load();
        var json = System.IO.File.ReadAllText(path);
        var unknown = new AppSettings
        {
            CsvDelimiter = (CsvExportDelimiter)9,
            CsvQuote = (CsvExportQuote)9,
            CsvLineBreak = (CsvExportLineBreak)9,
            CsvDecimal = (CsvExportDecimal)9,
        }.Normalized();

        Assert.Equal(CsvExportOptions.Default, fresh.CsvExport());
        Assert.Equal(saved.CsvExport(), loaded.CsvExport());
        Assert.Contains("\"csvDelimiter\": \"Pipe\"", json, StringComparison.Ordinal);
        Assert.Equal(CsvExportOptions.Default, unknown.CsvExport());
    }

    [Fact]
    public void ATabsWrapChoiceComesBackAndASessionWrittenBeforeItHasNone()
    {
        var path = File("session.json");
        var store = new SessionStore(path);
        store.Save(new SessionState
        {
            Connections =
            [
                new SessionConnection
                {
                    FilePath = @"C:\data\app.sqlite",
                    Name = "app",
                    EngineId = "sqlite",
                    Tabs =
                    [
                        new SessionTab { Kind = TabKind.Query, Title = "Query 1", Sql = "SELECT 1", WrapText = true },
                        new SessionTab { Kind = TabKind.Table, Title = "orders", Table = "orders", WrapText = false },
                        new SessionTab { Kind = TabKind.Table, Title = "people", Table = "people" },
                    ],
                },
            ],
        });

        var tabs = store.Load().Connections[0].Tabs;

        Assert.True(tabs[0].WrapText);
        Assert.False(tabs[1].WrapText);
        Assert.Null(tabs[2].WrapText);
        Assert.Equal(3, System.IO.File.ReadAllText(path).Split("wrapText").Length);
    }

    [Fact]
    public void TheEditorSettingsStartAsMacOSStartsThemAndComeBackAsSaved()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "theme": "Dark" }""");
        var older = new SettingsStore(path).Load();
        var store = new SettingsStore(path);
        var saved = new AppSettings
        {
            WordWrap = true,
            HighlightCurrentStatement = false,
            CodeFolding = false,
            VimMode = true,
            EditorLightScheme = "tablepro.github-light",
            EditorDarkScheme = "tablepro.dracula",
        };

        store.Save(saved);

        foreach (var fresh in new[] { new AppSettings(), older })
        {
            Assert.False(fresh.WordWrap);
            Assert.True(fresh.HighlightCurrentStatement);
            Assert.True(fresh.CodeFolding);
            Assert.False(fresh.VimMode);
            Assert.Null(fresh.EditorLightScheme);
            Assert.Null(fresh.EditorDarkScheme);
        }

        Assert.Equal(saved, store.Load());
        var json = System.IO.File.ReadAllText(path);
        Assert.Contains("\"wordWrap\": true", json, StringComparison.Ordinal);
        Assert.Contains("\"vimMode\": true", json, StringComparison.Ordinal);
        Assert.Contains("\"editorDarkScheme\": \"tablepro.dracula\"", json, StringComparison.Ordinal);
    }

    [Fact]
    public void ABlankColorSchemeKeepsTheDefaultColorsAndANamedOneIsTrimmed()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(path, """{ "editorLightScheme": " ", "editorDarkScheme": " tablepro.dracula " }""");

        var settings = new SettingsStore(path).Load();

        Assert.Null(settings.EditorLightScheme);
        Assert.Equal("tablepro.dracula", settings.EditorDarkScheme);
        Assert.Null(new AppSettings { EditorDarkScheme = string.Empty }.Normalized().EditorDarkScheme);
    }

    [Fact]
    public void ANullTextPastTwentyCharactersIsCutAndAnEmptyOneReadsAsNull()
    {
        var path = File("settings.json");
        System.IO.File.WriteAllText(
            path,
            """{ "nullDisplay": "", "gridFontSize": 99, "editorFontFamily": "  ", "historyRetentionDays": -1 }""");

        var settings = new SettingsStore(path).Load();
        var cut = new AppSettings { NullDisplay = new string('x', 30) }.Normalized();

        Assert.Equal("NULL", settings.NullDisplay);
        Assert.Equal(36, settings.GridFontSize);
        Assert.Null(settings.EditorFontFamily);
        Assert.Equal(0, settings.HistoryRetentionDays);
        Assert.Equal(20, cut.NullDisplay.Length);
    }

    // The tablepro command reads these two names from the file (core/crates/ffi/src/command_line/app_files.rs).
    [Fact]
    public void TheMcpServerStartsOffOnItsPortAndKeepsTheNamesTheCommandReads()
    {
        var path = File("settings.json");
        var store = new SettingsStore(path);
        var defaults = store.Load();

        store.Save(new AppSettings { McpServerEnabled = true, McpServerPort = 24000 });
        var written = System.IO.File.ReadAllText(path);
        System.IO.File.WriteAllText(path, """{ "mcpServerPort": 80 }""");
        var low = store.Load();
        System.IO.File.WriteAllText(path, """{ "mcpServerPort": 70000 }""");

        Assert.False(defaults.McpServerEnabled);
        Assert.Equal(23508, defaults.McpServerPort);
        Assert.Contains("\"mcpServerEnabled\": true", written, StringComparison.Ordinal);
        Assert.Contains("\"mcpServerPort\": 24000", written, StringComparison.Ordinal);
        Assert.Equal(1024, low.McpServerPort);
        Assert.Equal(65535, store.Load().McpServerPort);
    }

    [Fact]
    public void ANewTableTabPagesByAThousandRowsAsOnMacOS()
    {
        var settings = new SettingsStore(File("settings.json")).Load();

        Assert.Equal(1_000, settings.PageSize);
        Assert.Contains(settings.PageSize, AppSettings.PageSizeChoices);
    }

    [Fact]
    public void TheSessionKeepsItsConnectionsTabsAndFront()
    {
        var store = new SessionStore(File("session.json"));
        var id = Guid.NewGuid();
        var state = new SessionState
        {
            Connections =
            [
                new SessionConnection { FilePath = @"C:\data\app.sqlite", Name = "app", EngineId = "sqlite" },
                new SessionConnection
                {
                    ConnectionId = id,
                    Name = "shop",
                    EngineId = "postgres",
                    SelectedTab = 1,
                    Tabs =
                    [
                        new SessionTab { Kind = TabKind.Query, Title = "Query 1", Sql = "SELECT 1" },
                        new SessionTab
                        {
                            Kind = TabKind.Table,
                            Title = "orders",
                            Schema = "public",
                            Table = "orders",
                            PageSize = 100,
                            Offset = 200,
                        },
                    ],
                },
            ],
            Front = 1,
        };

        store.Save(state);
        var loaded = store.Load();

        Assert.Equal(1, loaded.Front);
        Assert.Equal(id, loaded.Connections[1].ConnectionId);
        Assert.Equal(1, loaded.Connections[1].SelectedTab);
        Assert.Equal("SELECT 1", loaded.Connections[1].Tabs[0].Sql);
        Assert.Equal(TabKind.Table, loaded.Connections[1].Tabs[1].Kind);
        Assert.Equal("orders", loaded.Connections[1].Tabs[1].Table);
        Assert.Equal(100, loaded.Connections[1].Tabs[1].PageSize);
        Assert.Equal(200, loaded.Connections[1].Tabs[1].Offset);
        Assert.Null(loaded.Connections[1].Tabs[0].PageSize);
    }

    [Fact]
    public void AWindowATabMovedIntoComesBackWithItsTabsAndPlace()
    {
        var store = new SessionStore(File("session.json"));
        var placement = new WindowPlacement { X = 200, Y = 120, Width = 1000, Height = 700 };
        var connection = new SessionConnection
        {
            ConnectionId = Guid.NewGuid(),
            Name = "shop",
            Tabs = [new SessionTab { Kind = TabKind.Table, Title = "orders", Table = "orders" }],
        };

        store.Save(new SessionState { TabWindows = [new TabWindowState { Connection = connection, Placement = placement }] });
        var window = Assert.Single(store.Load().TabWindows);

        Assert.Equal(placement, window.Placement);
        Assert.Equal(connection.ConnectionId, window.Connection.ConnectionId);
        Assert.Equal("orders", Assert.Single(window.Connection.Tabs).Table);
    }

    [Fact]
    public void AWindowWithNoTabOrNoConnectionToReopenIsDropped()
    {
        var tab = new SessionTab { Kind = TabKind.Query, Title = "Query 1" };
        var state = new SessionState
        {
            TabWindows =
            [
                new TabWindowState { Connection = new SessionConnection { Name = "lost", Tabs = [tab] } },
                new TabWindowState { Connection = new SessionConnection { FilePath = @"C:.db", Name = "a" } },
                new TabWindowState
                {
                    Connection = new SessionConnection { FilePath = @"C:.db", Name = "b", Tabs = [tab] },
                    Placement = new WindowPlacement(),
                },
            ],
        };

        var window = Assert.Single(state.Restorable().TabWindows);

        Assert.Equal("b", window.Connection.Name);
        Assert.Null(window.Placement);
    }

    [Fact]
    public void TheWindowPlacementAndThePaneWidthComeBackFromTheFile()
    {
        var store = new SessionStore(File("session.json"));
        var window = new WindowPlacement { X = -1800, Y = 40, Width = 1600, Height = 1000, Maximized = true };

        store.Save(new SessionState { Window = window, ObjectPaneWidth = 344 });
        var loaded = store.Load();

        Assert.Equal(window, loaded.Window);
        Assert.Equal(344, loaded.ObjectPaneWidth);
        Assert.Empty(loaded.Connections);
    }

    [Fact]
    public void AConnectionThatCannotBeReopenedIsDroppedAndTheFrontFollows()
    {
        var kept = new SessionConnection { FilePath = @"C:\a.db", Name = "a" };
        var state = new SessionState
        {
            Connections = [new SessionConnection { Name = "lost" }, kept],
            Front = 1,
        };

        var restorable = state.Restorable();

        Assert.Equal([kept], restorable.Connections);
        Assert.Equal(0, restorable.Front);
    }

    [Fact]
    public void ABrokenSessionFileIsAnEmptySession()
    {
        var path = File("session.json");
        System.IO.File.WriteAllText(path, "[]");

        var loaded = new SessionStore(path).Load();

        Assert.Empty(loaded.Connections);
        Assert.Equal(-1, loaded.Front);
    }
}
