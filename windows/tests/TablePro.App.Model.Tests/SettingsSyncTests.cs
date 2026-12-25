using System.Text.Json.Nodes;
using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class SettingsSyncTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-settings-sync-").FullName;
    private readonly FakeSettings _app = new();

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    private string KeptPath => Path.Combine(_directory, "sync-settings-kept.json");

    private SyncSettingsHost Host(string build = "0.1.0.1") => new(_app, new SettingsKeptFile(KeptPath), build);

    [Fact]
    public async Task EachCategoryGoesUpAndWhatStaysOnThisPcIsInNone()
    {
        _app.Settings = new AppSettings
        {
            Theme = AppTheme.Dark,
            EditorFontSize = 18,
            McpServerEnabled = true,
            VimMode = true,
            AiProvider = AiProvider.OpenAICompatible,
            CompatibleAddress = "http://gpu.example.com/v1",
        };

        var documents = await Host().CategoriesAsync();

        Assert.Equal(SettingsCatalog.Categories, documents.Select(document => document.Category));
        var all = string.Join('\n', documents.Select(document => document.Document));
        Assert.DoesNotContain("theme", all, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("FontSize", all, StringComparison.Ordinal);
        Assert.DoesNotContain("mcp", all, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("sync", all, StringComparison.OrdinalIgnoreCase);
        Assert.Equal(true, (bool?)Doc(documents, "editor")["vimMode"]);
        Assert.Equal("OpenAICompatible", (string?)Doc(documents, "ai")["aiProvider"]);
        Assert.Equal("http://gpu.example.com/v1", (string?)Doc(documents, "ai")["compatibleAddress"]);
    }

    // Core ADR 0091's On the device list: an option added to settings.json goes in a category or here.
    private static readonly string[] DeviceOptions =
    [
        "theme", "editorFontSize", "editorFontFamily", "gridFontFamily", "gridFontSize", "mcpServerEnabled",
        "mcpServerPort", "activeProjectId", "updateChannel", "lastLaunchedVersion", "usageDays", "lastUsageDay",
        "licenseAskDay", "licenseAskDays", "usageDaysAtLastAsk", "completedQueries", "setupGuideSeen", "sync",
        "terminalEnabled", "csvSanitizeFormulas", "shareUsageData", "usageDataNoticeSeen",
    ];

    [Fact]
    public void EveryOptionInSettingsJsonIsInOneCategoryOrStaysOnThisPc()
    {
        var full = new AppSettings
        {
            ShortcutPreset = "datagrip",
            EditorLightScheme = "light",
            EditorDarkScheme = "dark",
            AiProvider = AiProvider.Anthropic,
        };

        var synced = SettingsCatalog.Categories
            .SelectMany(category => SettingsCatalog.Document(full, category).Select(option => option.Key))
            .ToList();
        var store = new SettingsStore(Path.Combine(_directory, "settings.json"));
        store.Save(full);
        var written = JsonNode.Parse(File.ReadAllText(store.Path))!.AsObject().Select(option => option.Key);

        Assert.Equal(synced.Count, synced.Distinct(StringComparer.Ordinal).Count());
        Assert.Empty(synced.Intersect(DeviceOptions, StringComparer.Ordinal));
        Assert.Equal(written.Order(StringComparer.Ordinal), synced.Concat(DeviceOptions).Order(StringComparer.Ordinal));
    }

    [Fact]
    public async Task APullWritesItsOptionsAndAnOptionLeftOutTakesTheDefault()
    {
        _app.Settings = new AppSettings { WordWrap = true, CodeFolding = false, AiProvider = AiProvider.Anthropic };
        var host = Host();

        await host.ApplyAsync("editor", """{"wordWrap":false,"highlightCurrentStatement":false,"vimMode":true}""");
        await host.ApplyAsync("ai", """{"compatibleAddress":"http://localhost:11434/v1","anthropicModel":"claude"}""");

        Assert.False(_app.Settings.WordWrap);
        Assert.False(_app.Settings.HighlightCurrentStatement);
        Assert.True(_app.Settings.VimMode);
        Assert.True(_app.Settings.CodeFolding);
        Assert.Null(_app.Settings.AiProvider);
        Assert.Equal("claude", _app.Settings.AnthropicModel);
        Assert.Equal(2, _app.Applied);
    }

    [Fact]
    public async Task AValueThisBuildReadsAnotherWayGoesBackAsSentUntilAnEditHere()
    {
        _app.Settings = new AppSettings();
        var host = Host();

        await host.ApplyAsync("dataGrid", """{"pageSize":5,"nullDisplay":"∅","rowLimit":"many","future":1}""");
        var clamped = _app.Settings.PageSize;
        var reported = Doc(await host.CategoriesAsync(), "dataGrid");
        var again = Doc(await Host().CategoriesAsync(), "dataGrid");
        _app.Settings = _app.Settings with { PageSize = 500 };
        var edited = Doc(await Host().CategoriesAsync(), "dataGrid");

        Assert.Equal(10, clamped);
        Assert.Equal(5, (int?)reported["pageSize"]);
        Assert.Equal("many", (string?)reported["rowLimit"]);
        Assert.Equal(1, (int?)reported["future"]);
        Assert.Equal("∅", (string?)reported["nullDisplay"]);
        Assert.Equal(5, (int?)again["pageSize"]);
        Assert.Equal(500, (int?)edited["pageSize"]);
        Assert.Equal("many", (string?)edited["rowLimit"]);
    }

    [Fact]
    public async Task APullKeepsAnOptionEditedHereSinceTheEngineReadIt()
    {
        _app.Settings = new AppSettings { VimMode = false, WordWrap = false, ShortcutPreset = "vscode" };
        var host = Host();

        await host.CategoriesAsync();
        _app.Settings = _app.Settings with { VimMode = true, ShortcutPreset = "datagrip" };
        await host.ApplyAsync("editor", """{"wordWrap":true,"highlightCurrentStatement":true,"codeFolding":true,"vimMode":false}""");
        await host.ApplyAsync("keyboard", """{"shortcutPreset":"vscode","shortcutOverrides":{"refresh":"ctrl+f5"}}""");
        var reported = await host.CategoriesAsync();

        Assert.True(_app.Settings.VimMode);
        Assert.True(_app.Settings.WordWrap);
        Assert.Equal("datagrip", _app.Settings.ShortcutPreset);
        Assert.Empty(_app.Settings.ShortcutOverrides);
        Assert.Equal(true, (bool?)Doc(reported, "editor")["vimMode"]);
        Assert.Equal("datagrip", (string?)Doc(reported, "keyboard")["shortcutPreset"]);
    }

    [Fact]
    public async Task AnEditHereEndsAKeptValueEvenOneSetBackBeforeTheNextRead()
    {
        _app.Settings = new AppSettings();
        var host = Host();

        await host.ApplyAsync("dataGrid", """{"pageSize":5}""");
        var pulled = _app.Settings;
        var edited = pulled with { PageSize = 500 };
        host.Edited(pulled, edited);
        host.Edited(edited, pulled);
        var reported = Doc(await host.CategoriesAsync(), "dataGrid");
        var reread = Doc(await Host().CategoriesAsync(), "dataGrid");

        Assert.Equal(10, pulled.PageSize);
        Assert.Equal(10, (int?)reported["pageSize"]);
        Assert.Equal(10, (int?)reread["pageSize"]);
    }

    [Fact]
    public async Task APullUnderWayLeavesEndedAKeptValueAnEditSetBack()
    {
        _app.Settings = new AppSettings();
        var host = Host();

        await host.ApplyAsync("dataGrid", """{"pageSize":5}""");
        await host.CategoriesAsync();
        var pulled = _app.Settings;
        var edited = pulled with { PageSize = 500 };
        host.Edited(pulled, edited);
        host.Edited(edited, pulled);
        await host.ApplyAsync("dataGrid", """{"pageSize":5}""");
        var reported = Doc(await host.CategoriesAsync(), "dataGrid");

        Assert.Equal(10, _app.Settings.PageSize);
        Assert.Equal(10, (int?)reported["pageSize"]);
    }

    [Fact]
    public async Task ACategoryOfANewerBuildIsKeptWholeAndGoesWithItsDeletion()
    {
        _app.Settings = new AppSettings();
        var host = Host();

        await host.ApplyAsync("tabs", """{"previewTabs":true}""");
        var kept = await Host().CategoriesAsync();
        await host.ApplyAsync("tabs", null);
        var gone = await host.CategoriesAsync();

        Assert.Equal("""{"previewTabs":true}""", kept.Single(document => document.Category == "tabs").Document);
        Assert.DoesNotContain(gone, document => document.Category == "tabs");
        Assert.Equal(0, _app.Applied);
    }

    [Fact]
    public async Task TheKeyboardGoesWholeSoAnOverrideLeftOutIsGone()
    {
        _app.Settings = new AppSettings
        {
            ShortcutPreset = "vscode",
            ShortcutOverrides = new ShortcutOverrideMap { ["refresh"] = "ctrl+r", ["find"] = "" },
        };
        var host = Host();

        var before = Doc(await host.CategoriesAsync(), "keyboard");
        await host.ApplyAsync("keyboard", """{"shortcutOverrides":{"refresh":"ctrl+f5"}}""");

        Assert.Equal("vscode", (string?)before["shortcutPreset"]);
        Assert.Equal(string.Empty, (string?)before["shortcutOverrides"]!["find"]);
        Assert.Null(_app.Settings.ShortcutPreset);
        Assert.Equal(
            Keymap.NormalizeOverrides(new ShortcutOverrideMap { ["refresh"] = "ctrl+f5" }),
            _app.Settings.ShortcutOverrides);
    }

    [Fact]
    public async Task AKeptFileThatDoesNotReadFailsThePassRatherThanDropAKeptCategory()
    {
        File.WriteAllText(KeptPath, "{ not json");

        await Assert.ThrowsAnyAsync<Exception>(() => Host().CategoriesAsync());
    }

    [Fact]
    public async Task AKeptValueThatCouldNotBeWrittenFailsEveryPassUntilItIs()
    {
        _app.Settings = new AppSettings();
        var blocked = Path.Combine(_directory, "blocked");
        Directory.CreateDirectory(blocked);
        var host = new SyncSettingsHost(_app, new SettingsKeptFile(blocked), "0.1.0.1");
        const string Document = """{"pageSize":5}""";

        await Assert.ThrowsAnyAsync<SystemException>(() => host.ApplyAsync("dataGrid", Document));
        await Assert.ThrowsAnyAsync<SystemException>(() => host.ApplyAsync("dataGrid", Document));
        var reported = Doc(await host.CategoriesAsync(), "dataGrid");

        Assert.Equal(10, (int?)reported["pageSize"]);
    }

    [Fact]
    public async Task ADocumentOverItsBudgetIsRefusedAndNothingIsWritten()
    {
        _app.Settings = new AppSettings();
        var huge = "{\"nullDisplay\":\"" + new string('x', SyncSettingsHost.MaximumDocumentBytes) + "\"}";

        await Assert.ThrowsAsync<InvalidDataException>(() => Host().ApplyAsync("dataGrid", huge));

        Assert.Equal(0, _app.Applied);
    }

    [Fact]
    public async Task TheScriptErrorPolicyGoesByNameAndOneThisBuildDoesNotKnowLeavesItAsHeld()
    {
        _app.Settings = new AppSettings { ScriptErrorPolicy = ScriptErrorPolicy.Stop };
        var host = Host();

        var sent = Doc(await host.CategoriesAsync(), "general");
        await host.ApplyAsync("general", """{"scriptErrorPolicy":"Continue"}""");
        var pulled = _app.Settings.ScriptErrorPolicy;
        await host.ApplyAsync("general", """{"scriptErrorPolicy":"AskEachTime"}""");

        Assert.Equal("Stop", (string?)sent["scriptErrorPolicy"]);
        Assert.Equal(ScriptErrorPolicy.Continue, pulled);
        Assert.Equal(ScriptErrorPolicy.Continue, _app.Settings.ScriptErrorPolicy);
        Assert.Equal(
            ["general"],
            SettingsCatalog.Changed(new AppSettings(), new AppSettings { ScriptErrorPolicy = ScriptErrorPolicy.Continue }));
    }

    // As the Mac's dataGrid holds rowHeight, dateFormat and showAlternateRows (core ADR 0091).
    [Fact]
    public async Task TheGridsRowHeightDateFormatAndStripesSyncWithTheDataGridByName()
    {
        _app.Settings = new AppSettings { GridRowHeight = GridRowHeight.Compact, GridDateFormat = GridDateFormat.UsLong };
        var host = Host();

        var sent = Doc(await host.CategoriesAsync(), "dataGrid");
        await host.ApplyAsync(
            "dataGrid", """{"gridRowHeight":"Spacious","gridDateFormat":"EuShort","gridAlternateRows":false}""");
        var pulled = _app.Settings;
        await host.ApplyAsync("dataGrid", """{"gridRowHeight":"Huge","gridDateFormat":"Julian"}""");

        Assert.Equal("Compact", (string?)sent["gridRowHeight"]);
        Assert.Equal("UsLong", (string?)sent["gridDateFormat"]);
        Assert.Equal(true, (bool?)sent["gridAlternateRows"]);
        Assert.Equal(
            (GridRowHeight.Spacious, GridDateFormat.EuShort, false),
            (pulled.GridRowHeight, pulled.GridDateFormat, pulled.GridAlternateRows));
        Assert.Equal(GridRowHeight.Spacious, _app.Settings.GridRowHeight);
        Assert.Equal(GridDateFormat.EuShort, _app.Settings.GridDateFormat);
        Assert.True(_app.Settings.GridAlternateRows);
        Assert.Equal(
            ["dataGrid"],
            SettingsCatalog.Changed(new AppSettings(), new AppSettings { GridAlternateRows = false }));
    }

    // The CSV export options, as Linux keeps them in GSettings, except the formula prefix, which stays on this PC.
    [Fact]
    public async Task TheCsvExportOptionsSyncWithTheExportCategoryAndTheFormulaPrefixStaysHere()
    {
        _app.Settings = new AppSettings
        {
            CsvDelimiter = CsvExportDelimiter.Semicolon,
            CsvQuote = CsvExportQuote.Never,
            CsvLineBreak = CsvExportLineBreak.CrLf,
            CsvDecimal = CsvExportDecimal.Comma,
            CsvNullToEmpty = false,
            CsvLineBreakToSpace = true,
            CsvHeaderRow = false,
            CsvSanitizeFormulas = true,
        };
        var host = Host();

        var sent = Doc(await host.CategoriesAsync(), "export");
        await host.ApplyAsync(
            "export",
            """{"csvDelimiter":"Pipe","csvQuote":"Always","csvLineBreak":"Cr","csvDecimal":"Period","csvNullToEmpty":true,"csvLineBreakToSpace":false,"csvHeaderRow":true}""");
        var pulled = _app.Settings;
        await host.ApplyAsync("export", """{"csvDelimiter":"Tab"}""");
        var leftOut = _app.Settings;

        Assert.Equal("Semicolon", (string?)sent["csvDelimiter"]);
        Assert.Equal("Never", (string?)sent["csvQuote"]);
        Assert.Equal("CrLf", (string?)sent["csvLineBreak"]);
        Assert.Equal("Comma", (string?)sent["csvDecimal"]);
        Assert.Equal(false, (bool?)sent["csvNullToEmpty"]);
        Assert.Equal(true, (bool?)sent["csvLineBreakToSpace"]);
        Assert.Equal(false, (bool?)sent["csvHeaderRow"]);
        Assert.False(sent.ContainsKey("csvSanitizeFormulas"));
        Assert.Equal(
            (CsvExportDelimiter.Pipe, CsvExportQuote.Always, CsvExportLineBreak.Cr, CsvExportDecimal.Period),
            (pulled.CsvDelimiter, pulled.CsvQuote, pulled.CsvLineBreak, pulled.CsvDecimal));
        Assert.Equal((true, false, true), (pulled.CsvNullToEmpty, pulled.CsvLineBreakToSpace, pulled.CsvHeaderRow));
        Assert.True(pulled.CsvSanitizeFormulas);
        Assert.Equal(CsvExportDelimiter.Tab, leftOut.CsvDelimiter);
        Assert.Equal(CsvExportQuote.IfNeeded, leftOut.CsvQuote);
        Assert.Equal(
            ["export"],
            SettingsCatalog.Changed(new AppSettings(), new AppSettings { CsvDelimiter = CsvExportDelimiter.Tab }));
        Assert.Empty(SettingsCatalog.Changed(new AppSettings(), new AppSettings { CsvSanitizeFormulas = true }));
    }

    [Fact]
    public void OnlyTheCategoriesALocalEditChangedAreTold()
    {
        var before = new AppSettings();

        var changed = SettingsCatalog.Changed(
            before, before with { VimMode = true, Theme = AppTheme.Dark, NotifyAfterSeconds = 60 });

        Assert.Equal(["editor", "notifications"], changed);
        Assert.Empty(SettingsCatalog.Changed(before, before with { McpServerPort = 30000, EditorFontSize = 20 }));
    }

    [Fact]
    public void TheSettingsSwitchLeavesOutTheWindowsSettingsKind()
    {
        Assert.True(new SyncSettings().Settings);
        Assert.Equal(["windows_settings"], new SyncSettings { Settings = false }.Categories().OffKinds);
    }

    [Fact]
    public async Task AChangeHereReachesTheOpenServiceAsItsCategories()
    {
        var app = new FakeSyncApp { Sync = new SyncSettings { Provider = SyncProvider.TableProSync } };
        using var host = new SyncHost(app);
        host.Start();
        var engine = (FakeSyncEngine)(await host.GetEngineAsync())!;

        await host.RecordSettingsChangesAsync(["editor", "ai"]);
        await host.RecordSettingsChangesAsync([]);

        Assert.Equal(["host changes windows_settings editor,ai"], engine.Calls);
    }

    private static JsonObject Doc(IReadOnlyList<SettingsDocument> documents, string category) =>
        JsonNode.Parse(documents.Single(document => document.Category == category).Document)!.AsObject();

    private sealed class FakeSettings : ISettingsAccess
    {
        public AppSettings Settings { get; set; } = new();

        public int Applied { get; private set; }

        public Task<T> OnAppThreadAsync<T>(Func<T> work) => Task.FromResult(work());

        public void ApplySynced(AppSettings settings)
        {
            Settings = settings.Normalized();
            Applied++;
        }
    }
}
