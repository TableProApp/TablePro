using System.Text.Json;
using System.Text.Json.Serialization;
using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

public enum AppTheme
{
    System,
    Light,
    Dark,
}

// What Run All does after a statement fails (docs/decisions/0037-script-runs.md).
public enum ScriptErrorPolicy
{
    // The engine's own: SQL Server goes on past a failed GO batch as sqlcmd does, every other engine stops.
    EngineDefault,
    Stop,
    Continue,
}

public sealed record AppSettings
{
    public const int DefaultRowLimit = 10_000;

    // The row limit is the user's to set (core ADR 0096); the core's largest, since PostgreSQL reads its FETCH count as an int32.
    public const int MaxRowLimit = int.MaxValue - 1;

    public const int DefaultPageSize = 1_000;

    public const long DefaultCountRowsBelow = 100_000;

    // Counts every table whatever its estimate, as macOS's "Always count".
    public const long AlwaysCount = long.MaxValue;

    // The sizes the Settings page offers for a new table tab, as macOS offers them.
    public static IReadOnlyList<int> PageSizeChoices { get; } = [100, 500, 1_000, 5_000, 10_000];

    // The thresholds the Settings page offers, as macOS offers them.
    public static IReadOnlyList<long> CountThresholdChoices { get; } = [1_000, 10_000, 100_000, 1_000_000, AlwaysCount];

    // As macOS offers them; 0 keeps every result.
    public static IReadOnlyList<int> ResultsKeptChoices { get; } = [0, 10, 20, 50, 100, 200, 500, 1_000];

    public const string DefaultNullDisplay = "NULL";

    // macOS caps the NULL text at 20 characters.
    public const int NullDisplayMaxLength = 20;

    public const double DefaultGridFontSize = 14;

    public const int DefaultHistoryRetentionDays = 90;

    public const int DefaultHistoryMaxEntries = 10_000;

    // As macOS offers them; 0 keeps every age.
    public static IReadOnlyList<int> HistoryRetentionChoices { get; } = [7, 30, 90, 180, 365, 0];

    // As macOS offers them; 0 keeps as many as the store holds.
    public static IReadOnlyList<int> HistoryMaxEntriesChoices { get; } = [100, 500, 1_000, 5_000, 10_000, 0];

    public const int DefaultNotifyAfterSeconds = 20;

    // As macOS offers them, in seconds: 5, 10, 20 or 30 seconds, or 1, 2, 5 or 10 minutes.
    public static IReadOnlyList<int> NotifyAfterChoices { get; } = [5, 10, 20, 30, 60, 120, 300, 600];

    public const string DefaultCompatibleAddress = "http://localhost:11434/v1";

    // The MCP server's, as the other apps listen on: McpServer.DefaultPort.
    public const int DefaultMcpServerPort = 23508;

    // Ports below are the system's, as the Linux app's settings schema keeps them out.
    public const int LowestMcpServerPort = 1024;

    public AppTheme Theme { get; set; } = AppTheme.System;

    // Settings > Notifications' Show notifications: a query that ran at least NotifyAfterSeconds and finished where the
    // user is not looking, and another device asking for the account's keys while the app is away, post one.
    public bool NotifyLongWork { get; set; } = true;

    public int NotifyAfterSeconds { get; set; } = DefaultNotifyAfterSeconds;

    public bool ReopenSession { get; set; } = true;

    public double EditorFontSize { get; set; } = 14;

    // Null keeps the editor's own monospaced family.
    public string? EditorFontFamily { get; set; }

    public bool WordWrap { get; set; }

    public bool HighlightCurrentStatement { get; set; } = true;

    public bool CodeFolding { get; set; } = true;

    // Vim's modes and keys in the SQL editor, off as on macOS.
    public bool VimMode { get; set; }

    // A preset id from the core's keymaps.json; null keeps TablePro's own keys.
    public string? ShortcutPreset { get; set; }

    // Per-command key customs laid over the preset: action -> chord text like "ctrl+alt+r", "" for a removed binding
    // (windows/docs/decisions/0028). Normalized drops unknown or unbindable entries.
    public ShortcutOverrideMap ShortcutOverrides { get; set; } = new();

    // Kept on this device only, so another device with an empty library still shows the guide (core 0057).
    public bool SetupGuideSeen { get; set; }

    // Terminal tabs, off until turned on, and kept on this PC only: each PC has its own shell and clients
    // (docs/decisions/0048-terminal-tabs.md).
    public bool TerminalEnabled { get; set; }

    // On by default, as on macOS and Linux, and kept on this computer only (docs/decisions/0062-usage-data.md).
    public bool ShareUsageData { get; set; } = true;

    // Set once the person has closed the bar that says so.
    public bool UsageDataNoticeSeen { get; set; }

    // A color scheme's id; null keeps the editor's default colors.
    public string? EditorLightScheme { get; set; }

    public string? EditorDarkScheme { get; set; }

    // Null keeps the grid's own family.
    public string? GridFontFamily { get; set; }

    public double GridFontSize { get; set; } = DefaultGridFontSize;

    // What a grid shows in a NULL cell.
    public string NullDisplay { get; set; } = DefaultNullDisplay;

    // Whether a new tab's grid wraps long values; an open tab keeps the choice it started with or was given.
    public bool GridWrapText { get; set; }

    public GridRowHeight GridRowHeight { get; set; } = GridRowHeight.Normal;

    public GridDateFormat GridDateFormat { get; set; } = GridDateFormat.Iso;

    // On by default, as on macOS.
    public bool GridAlternateRows { get; set; } = true;

    // Unpinned history older than this is dropped; 0 keeps every age.
    public int HistoryRetentionDays { get; set; } = DefaultHistoryRetentionDays;

    // The newest unpinned runs the history keeps; 0 keeps as many as the store holds.
    public int HistoryMaxEntries { get; set; } = DefaultHistoryMaxEntries;

    public int RowLimit { get; set; } = DefaultRowLimit;

    // Rows a new table tab shows on each page; a tab can pick its own.
    public int PageSize { get; set; } = DefaultPageSize;

    // Zero leaves the statement to the connection's own limit.
    public int QueryTimeoutSeconds { get; set; }

    // A table tab whose table the engine estimates at this many rows or more counts them only when asked.
    public long CountRowsIfEstimateLessThan { get; set; } = DefaultCountRowsBelow;

    // Results with rows a run keeps, the newest; 0 keeps them all.
    public int ResultSetsKeptPerRun { get; set; }

    public ScriptErrorPolicy ScriptErrorPolicy { get; set; }

    // CSV export choices, as Linux keeps them in GSettings; the options only reach CSV files.
    public bool CsvNullToEmpty { get; set; } = CsvExportOptions.Default.NullToEmpty;

    public bool CsvLineBreakToSpace { get; set; } = CsvExportOptions.Default.LineBreakToSpace;

    public bool CsvHeaderRow { get; set; } = CsvExportOptions.Default.HeaderRow;

    // Kept on this PC only: a prefix an importer reads as part of the value (core ADR 0091).
    public bool CsvSanitizeFormulas { get; set; } = CsvExportOptions.Default.SanitizeFormulas;

    public CsvExportDelimiter CsvDelimiter { get; set; } = CsvExportOptions.Default.Delimiter;

    public CsvExportQuote CsvQuote { get; set; } = CsvExportOptions.Default.Quote;

    public CsvExportLineBreak CsvLineBreak { get; set; } = CsvExportOptions.Default.LineBreak;

    public CsvExportDecimal CsvDecimal { get; set; } = CsvExportOptions.Default.DecimalSeparator;

    public CsvExportOptions CsvExport() => new(
        NullToEmpty: CsvNullToEmpty,
        LineBreakToSpace: CsvLineBreakToSpace,
        HeaderRow: CsvHeaderRow,
        SanitizeFormulas: CsvSanitizeFormulas,
        Delimiter: CsvDelimiter,
        Quote: CsvQuote,
        LineBreak: CsvLineBreak,
        DecimalSeparator: CsvDecimal);

    public AppSettings WithCsvExport(CsvExportOptions options)
    {
        ArgumentNullException.ThrowIfNull(options);
        return this with
        {
            CsvNullToEmpty = options.NullToEmpty,
            CsvLineBreakToSpace = options.LineBreakToSpace,
            CsvHeaderRow = options.HeaderRow,
            CsvSanitizeFormulas = options.SanitizeFormulas,
            CsvDelimiter = options.Delimiter,
            CsvQuote = options.Quote,
            CsvLineBreak = options.LineBreak,
            CsvDecimal = options.DecimalSeparator,
        };
    }

    // The policy Run All sends with a script the engine would run under engineDefault.
    public BatchErrorPolicy BatchErrorPolicyFor(BatchErrorPolicy engineDefault) => ScriptErrorPolicy switch
    {
        ScriptErrorPolicy.Stop => BatchErrorPolicy.StopScript,
        ScriptErrorPolicy.Continue => BatchErrorPolicy.ContinueNextBatch,
        _ => engineDefault,
    };

    // Who answers the AI assistant; null while it is off, which is how it starts, so nothing is sent anywhere.
    public AiProvider? AiProvider { get; set; }

    // Empty until first use, when WithDefaultModel takes the model catalog's default.
    public string AnthropicModel { get; set; } = string.Empty;

    public string OpenAIModel { get; set; } = string.Empty;

    public string CompatibleModel { get; set; } = string.Empty;

    // An Ollama or other OpenAI-compatible server, version path included; the hosted providers' are fixed.
    public string CompatibleAddress { get; set; } = DefaultCompatibleAddress;

    // Off until the user turns it on, as on macOS and Linux. The tablepro command reads both names from this file.
    public bool McpServerEnabled { get; set; }

    public int McpServerPort { get; set; } = DefaultMcpServerPort;

    // The project the Connections page shows, on this PC only; null, and an id no project holds, show all connections.
    public Guid? ActiveProjectId { get; set; }

    // The channel Settings chose; null follows the App Installer file the app was installed from.
    public UpdateChannel? UpdateChannel { get; set; }

    // The package version that last started, so the first start of a newer one says it was updated.
    public string? LastLaunchedVersion { get; set; }

    // The distinct local days the app was in use and the last of them, for the license ask (LicenseAsk).
    public int UsageDays { get; set; }

    public DateOnly? LastUsageDay { get; set; }

    // The day the license ask last showed, null until it does; the previous release reads only this one.
    public DateOnly? LicenseAskDay { get; set; }

    // Every day it showed within the core's yearly cap, oldest first, and the usage days counted at the last.
    public LicenseAskDayList LicenseAskDays { get; set; } = new();

    public int UsageDaysAtLastAsk { get; set; }

    // Queries that finished without an error, which the first ask waits for.
    public int CompletedQueries { get; set; }

    // Off until the person uploads this PC's data to TablePro Sync.
    public SyncSettings Sync { get; set; } = new();

    // What the chosen provider's requests take, or null while the assistant is off.
    [JsonIgnore]
    public AiSettings? Assistant => AiProvider is { } provider ? AssistantFor(provider) : null;

    public AiSettings AssistantFor(AiProvider provider) => new(
        provider,
        ModelOf(provider),
        provider == Interop.AiProvider.OpenAICompatible ? CompatibleAddress : null);

    public string ModelOf(AiProvider provider) => provider switch
    {
        Interop.AiProvider.Anthropic => AnthropicModel,
        Interop.AiProvider.OpenAI => OpenAIModel,
        _ => CompatibleModel,
    };

    public AppSettings WithModel(AiProvider provider, string model) => provider switch
    {
        Interop.AiProvider.Anthropic => this with { AnthropicModel = model },
        Interop.AiProvider.OpenAI => this with { OpenAIModel = model },
        _ => this with { CompatibleModel = model },
    };

    // The chosen provider's empty model takes the catalog's default, so a later catalog never moves a user off the
    // model they started on; a model already saved stays.
    public AppSettings WithDefaultModel(Func<AiProvider, string?> catalogDefault)
    {
        ArgumentNullException.ThrowIfNull(catalogDefault);
        if (AiProvider is not { } provider || !string.IsNullOrWhiteSpace(ModelOf(provider)))
        {
            return this;
        }

        return catalogDefault(provider) is { Length: > 0 } model ? WithModel(provider, model) : this;
    }

    public AppSettings Normalized() => this with
    {
        Theme = Enum.IsDefined(Theme) ? Theme : AppTheme.System,
        EditorFontSize = Math.Clamp(EditorFontSize, 8, 36),
        EditorFontFamily = string.IsNullOrWhiteSpace(EditorFontFamily) ? null : EditorFontFamily.Trim(),
        EditorLightScheme = string.IsNullOrWhiteSpace(EditorLightScheme) ? null : EditorLightScheme.Trim(),
        EditorDarkScheme = string.IsNullOrWhiteSpace(EditorDarkScheme) ? null : EditorDarkScheme.Trim(),
        ShortcutPreset = string.IsNullOrWhiteSpace(ShortcutPreset) ? null : ShortcutPreset.Trim(),
        ShortcutOverrides = Keymap.NormalizeOverrides(ShortcutOverrides ?? new ShortcutOverrideMap()),
        GridFontFamily = string.IsNullOrWhiteSpace(GridFontFamily) ? null : GridFontFamily.Trim(),
        GridFontSize = double.IsFinite(GridFontSize) ? Math.Clamp(GridFontSize, 8, 36) : DefaultGridFontSize,
        NullDisplay = string.IsNullOrEmpty(NullDisplay)
            ? DefaultNullDisplay
            : NullDisplay[..Math.Min(NullDisplay.Length, NullDisplayMaxLength)],
        GridRowHeight = Enum.IsDefined(GridRowHeight) ? GridRowHeight : GridRowHeight.Normal,
        GridDateFormat = Enum.IsDefined(GridDateFormat) ? GridDateFormat : GridDateFormat.Iso,
        HistoryRetentionDays = Math.Max(0, HistoryRetentionDays),
        HistoryMaxEntries = Math.Max(0, HistoryMaxEntries),
        RowLimit = Math.Clamp(RowLimit, 1, MaxRowLimit),
        PageSize = Math.Clamp(PageSize, 10, 100_000),
        QueryTimeoutSeconds = Math.Clamp(QueryTimeoutSeconds, 0, 86_400),
        CountRowsIfEstimateLessThan = Math.Max(0, CountRowsIfEstimateLessThan),
        ResultSetsKeptPerRun = Math.Max(0, ResultSetsKeptPerRun),
        ScriptErrorPolicy = Enum.IsDefined(ScriptErrorPolicy) ? ScriptErrorPolicy : ScriptErrorPolicy.EngineDefault,
        CsvDelimiter = Enum.IsDefined(CsvDelimiter) ? CsvDelimiter : CsvExportOptions.Default.Delimiter,
        CsvQuote = Enum.IsDefined(CsvQuote) ? CsvQuote : CsvExportOptions.Default.Quote,
        CsvLineBreak = Enum.IsDefined(CsvLineBreak) ? CsvLineBreak : CsvExportOptions.Default.LineBreak,
        CsvDecimal = Enum.IsDefined(CsvDecimal) ? CsvDecimal : CsvExportOptions.Default.DecimalSeparator,
        NotifyAfterSeconds = NotifyAfterChoices.Contains(NotifyAfterSeconds) ? NotifyAfterSeconds : DefaultNotifyAfterSeconds,
        AiProvider = AiProvider is { } provider && Enum.IsDefined(provider) ? provider : null,
        AnthropicModel = (AnthropicModel ?? string.Empty).Trim(),
        OpenAIModel = (OpenAIModel ?? string.Empty).Trim(),
        CompatibleModel = (CompatibleModel ?? string.Empty).Trim(),
        CompatibleAddress = string.IsNullOrWhiteSpace(CompatibleAddress)
            ? DefaultCompatibleAddress
            : CompatibleAddress.Trim(),
        McpServerPort = Math.Clamp(McpServerPort, LowestMcpServerPort, ushort.MaxValue),
        UpdateChannel = UpdateChannel is { } channel && Enum.IsDefined(channel) ? channel : null,
        LastLaunchedVersion = ReleaseVersions.TryParse(LastLaunchedVersion, out var launched) ? launched.ToString() : null,
        UsageDays = Math.Max(0, UsageDays),
        LicenseAskDays = LicenseAskDays ?? new LicenseAskDayList(),
        UsageDaysAtLastAsk = Math.Max(0, UsageDaysAtLastAsk),
        CompletedQueries = Math.Max(0, CompletedQueries),
        Sync = (Sync ?? new SyncSettings()).Normalized(),
    };
}

// A file that does not read gives the defaults, and the next save replaces it.
public sealed class SettingsStore(string path)
{
    public string Path { get; } = path;

    public AppSettings Load()
    {
        var settings = JsonFile.Read(Path, ModelJson.Default.AppSettings);
        return (settings ?? new AppSettings()).Normalized();
    }

    public void Save(AppSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);
        JsonFile.Write(Path, settings.Normalized(), ModelJson.Default.AppSettings);
    }
}

[JsonSourceGenerationOptions(
    WriteIndented = true,
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    UseStringEnumConverter = true)]
[JsonSerializable(typeof(AppSettings))]
[JsonSerializable(typeof(SessionState))]
[JsonSerializable(typeof(TableFilterFile))]
[JsonSerializable(typeof(TeamTablesFile))]
[JsonSerializable(typeof(ColumnLayoutFile))]
[JsonSerializable(typeof(ReferenceLabelFile))]
[JsonSerializable(typeof(LocalUseApprovalFile))]
[JsonSerializable(typeof(SettingsKept))]
[JsonSerializable(typeof(UsageDataState))]
internal sealed partial class ModelJson : JsonSerializerContext;

internal static class JsonFile
{
    public static T? Read<T>(string path, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> type)
        where T : class
    {
        try
        {
            using var stream = Open(path);
            return JsonSerializer.Deserialize(stream, type);
        }
        catch (Exception exception) when (exception is IOException or JsonException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    // Not shared with a writer, so a file another program is halfway through writing is waited for, not read cut short.
    public static FileStream Open(string path) => HeldFile.Retry(
        () => new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete));

    // Written beside the file, then moved over it, so a crash mid-write leaves the old file whole.
    public static void Write<T>(string path, T value, System.Text.Json.Serialization.Metadata.JsonTypeInfo<T> type)
    {
        var directory = System.IO.Path.GetDirectoryName(path);
        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }

        var temporary = path + ".tmp";
        using (var stream = HeldFile.Retry(() => File.Create(temporary)))
        {
            JsonSerializer.Serialize(stream, value, type);
            // On disk before the rename is, so a power cut after the move cannot leave a file of zeros.
            stream.Flush(flushToDisk: true);
        }

        HeldFile.Retry(() => File.Move(temporary, path, overwrite: true));
    }
}
