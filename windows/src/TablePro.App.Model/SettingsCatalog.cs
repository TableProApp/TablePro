using System.Text.Json;
using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model;

// The categories of core ADR 0091 by settings.json's names; what stays on this PC is in none of them.
public static class SettingsCatalog
{
    public const string Kind = "windows_settings";

    public static IReadOnlyList<string> Categories { get; } =
    [
        "general", "appearance", "editor", "dataGrid", "history", "export", "notifications", "keyboard", "ai",
    ];

    private static readonly AppSettings Defaults = new();

    public static bool Names(string category) => Categories.Contains(category, StringComparer.Ordinal);

    // An option with no value, as a scheme left on the editor's own colours, is left out rather than sent as null.
    public static JsonObject Document(AppSettings settings, string category)
    {
        ArgumentNullException.ThrowIfNull(settings);
        return category switch
        {
            "general" => Options(
                ("reopenSession", settings.ReopenSession),
                ("queryTimeoutSeconds", settings.QueryTimeoutSeconds),
                ("scriptErrorPolicy", settings.ScriptErrorPolicy.ToString())),
            "appearance" => Options(
                ("editorLightScheme", settings.EditorLightScheme),
                ("editorDarkScheme", settings.EditorDarkScheme)),
            "editor" => Options(
                ("wordWrap", settings.WordWrap),
                ("highlightCurrentStatement", settings.HighlightCurrentStatement),
                ("codeFolding", settings.CodeFolding),
                ("vimMode", settings.VimMode)),
            "dataGrid" => Options(
                ("nullDisplay", settings.NullDisplay),
                ("gridWrapText", settings.GridWrapText),
                ("gridRowHeight", settings.GridRowHeight.ToString()),
                ("gridDateFormat", settings.GridDateFormat.ToString()),
                ("gridAlternateRows", settings.GridAlternateRows),
                ("pageSize", settings.PageSize),
                ("rowLimit", settings.RowLimit),
                ("countRowsIfEstimateLessThan", settings.CountRowsIfEstimateLessThan),
                ("resultSetsKeptPerRun", settings.ResultSetsKeptPerRun)),
            "history" => Options(
                ("historyRetentionDays", settings.HistoryRetentionDays),
                ("historyMaxEntries", settings.HistoryMaxEntries)),
            "export" => Options(
                ("csvDelimiter", settings.CsvDelimiter.ToString()),
                ("csvQuote", settings.CsvQuote.ToString()),
                ("csvLineBreak", settings.CsvLineBreak.ToString()),
                ("csvDecimal", settings.CsvDecimal.ToString()),
                ("csvNullToEmpty", settings.CsvNullToEmpty),
                ("csvLineBreakToSpace", settings.CsvLineBreakToSpace),
                ("csvHeaderRow", settings.CsvHeaderRow)),
            "notifications" => Options(
                ("notifyLongWork", settings.NotifyLongWork),
                ("notifyAfterSeconds", settings.NotifyAfterSeconds)),
            "keyboard" => Keyboard(settings),
            "ai" => Options(
                ("aiProvider", settings.AiProvider?.ToString()),
                ("compatibleAddress", settings.CompatibleAddress),
                ("anthropicModel", settings.AnthropicModel),
                ("openAIModel", settings.OpenAIModel),
                ("compatibleModel", settings.CompatibleModel)),
            _ => throw new ArgumentOutOfRangeException(nameof(category), category, null),
        };
    }

    // An option left out was removed where it was sent from, so it takes the default; one of another type is kept here.
    public static AppSettings Apply(AppSettings settings, string category, JsonObject document)
    {
        ArgumentNullException.ThrowIfNull(settings);
        ArgumentNullException.ThrowIfNull(document);
        var read = new Reader(document);
        var now = settings;
        var fresh = Defaults;
        return category switch
        {
            "general" => now with
            {
                ReopenSession = read.Bool("reopenSession", now.ReopenSession, fresh.ReopenSession),
                QueryTimeoutSeconds =
                    read.Int("queryTimeoutSeconds", now.QueryTimeoutSeconds, fresh.QueryTimeoutSeconds),
                ScriptErrorPolicy =
                    read.Choice("scriptErrorPolicy", now.ScriptErrorPolicy, fresh.ScriptErrorPolicy),
            },
            "appearance" => now with
            {
                EditorLightScheme = read.Text("editorLightScheme", now.EditorLightScheme, null),
                EditorDarkScheme = read.Text("editorDarkScheme", now.EditorDarkScheme, null),
            },
            "editor" => now with
            {
                WordWrap = read.Bool("wordWrap", now.WordWrap, fresh.WordWrap),
                HighlightCurrentStatement =
                    read.Bool(
                        "highlightCurrentStatement", now.HighlightCurrentStatement, fresh.HighlightCurrentStatement),
                CodeFolding = read.Bool("codeFolding", now.CodeFolding, fresh.CodeFolding),
                VimMode = read.Bool("vimMode", now.VimMode, fresh.VimMode),
            },
            "dataGrid" => now with
            {
                NullDisplay = read.Text("nullDisplay", now.NullDisplay, fresh.NullDisplay)!,
                GridWrapText = read.Bool("gridWrapText", now.GridWrapText, fresh.GridWrapText),
                GridRowHeight = read.Choice("gridRowHeight", now.GridRowHeight, fresh.GridRowHeight),
                GridDateFormat = read.Choice("gridDateFormat", now.GridDateFormat, fresh.GridDateFormat),
                GridAlternateRows = read.Bool("gridAlternateRows", now.GridAlternateRows, fresh.GridAlternateRows),
                PageSize = read.Int("pageSize", now.PageSize, fresh.PageSize),
                RowLimit = read.Int("rowLimit", now.RowLimit, fresh.RowLimit),
                CountRowsIfEstimateLessThan = read.Long(
                    "countRowsIfEstimateLessThan", now.CountRowsIfEstimateLessThan, fresh.CountRowsIfEstimateLessThan),
                ResultSetsKeptPerRun =
                    read.Int("resultSetsKeptPerRun", now.ResultSetsKeptPerRun, fresh.ResultSetsKeptPerRun),
            },
            "history" => now with
            {
                HistoryRetentionDays =
                    read.Int("historyRetentionDays", now.HistoryRetentionDays, fresh.HistoryRetentionDays),
                HistoryMaxEntries = read.Int("historyMaxEntries", now.HistoryMaxEntries, fresh.HistoryMaxEntries),
            },
            "export" => now with
            {
                CsvDelimiter = read.Choice("csvDelimiter", now.CsvDelimiter, fresh.CsvDelimiter),
                CsvQuote = read.Choice("csvQuote", now.CsvQuote, fresh.CsvQuote),
                CsvLineBreak = read.Choice("csvLineBreak", now.CsvLineBreak, fresh.CsvLineBreak),
                CsvDecimal = read.Choice("csvDecimal", now.CsvDecimal, fresh.CsvDecimal),
                CsvNullToEmpty = read.Bool("csvNullToEmpty", now.CsvNullToEmpty, fresh.CsvNullToEmpty),
                CsvLineBreakToSpace =
                    read.Bool("csvLineBreakToSpace", now.CsvLineBreakToSpace, fresh.CsvLineBreakToSpace),
                CsvHeaderRow = read.Bool("csvHeaderRow", now.CsvHeaderRow, fresh.CsvHeaderRow),
            },
            "notifications" => now with
            {
                NotifyLongWork = read.Bool("notifyLongWork", now.NotifyLongWork, fresh.NotifyLongWork),
                NotifyAfterSeconds = read.Int("notifyAfterSeconds", now.NotifyAfterSeconds, fresh.NotifyAfterSeconds),
            },
            "keyboard" => now with
            {
                ShortcutPreset = read.Text("shortcutPreset", now.ShortcutPreset, null),
                ShortcutOverrides = read.Overrides("shortcutOverrides", now.ShortcutOverrides),
            },
            "ai" => now with
            {
                AiProvider = read.Provider("aiProvider", now.AiProvider),
                CompatibleAddress = read.Text("compatibleAddress", now.CompatibleAddress, fresh.CompatibleAddress)!,
                AnthropicModel = read.Text("anthropicModel", now.AnthropicModel, fresh.AnthropicModel)!,
                OpenAIModel = read.Text("openAIModel", now.OpenAIModel, fresh.OpenAIModel)!,
                CompatibleModel = read.Text("compatibleModel", now.CompatibleModel, fresh.CompatibleModel)!,
            },
            _ => throw new ArgumentOutOfRangeException(nameof(category), category, null),
        };
    }

    // A shortcut has to stay unique, so the keyboard goes whole (core ADR 0091, Merge).
    public static bool MergesWhole(string category) => category == "keyboard";

    // The options whose values differ, one a document leaves out included.
    public static IReadOnlyList<string> ChangedOptions(JsonObject before, JsonObject after)
    {
        ArgumentNullException.ThrowIfNull(before);
        ArgumentNullException.ThrowIfNull(after);
        return [.. before.Select(option => option.Key)
            .Union(after.Select(option => option.Key), StringComparer.Ordinal)
            .Where(key => !JsonNode.DeepEquals(before[key], after[key]))];
    }

    // The categories whose documents differ, which the engine's journal is told after a local write.
    public static IReadOnlyList<string> Changed(AppSettings before, AppSettings after)
    {
        ArgumentNullException.ThrowIfNull(before);
        ArgumentNullException.ThrowIfNull(after);
        return [.. Categories.Where(category =>
            !JsonNode.DeepEquals(Document(before, category), Document(after, category)))];
    }

    private static JsonObject Keyboard(AppSettings settings)
    {
        var overrides = new JsonObject();
        foreach (var (action, chord) in settings.ShortcutOverrides.OrderBy(entry => entry.Key, StringComparer.Ordinal))
        {
            overrides[action] = chord;
        }

        var document = Options(("shortcutPreset", settings.ShortcutPreset));
        document["shortcutOverrides"] = overrides;
        return document;
    }

    private static JsonObject Options(params (string Key, object? Value)[] options)
    {
        var document = new JsonObject();
        foreach (var (key, value) in options)
        {
            JsonNode? node = value switch
            {
                bool flag => flag,
                int number => number,
                long number => number,
                string text => text,
                _ => null,
            };
            if (node is not null)
            {
                document[key] = node;
            }
        }

        return document;
    }

    private readonly struct Reader(JsonObject document)
    {
        public bool Bool(string key, bool held, bool fallback) => Find(key) switch
        {
            (false, _) => fallback,
            (_, JsonValue value) when value.GetValueKind() is JsonValueKind.True or JsonValueKind.False =>
                value.GetValue<bool>(),
            _ => held,
        };

        public int Int(string key, int held, int fallback) => Find(key) switch
        {
            (false, _) => fallback,
            (_, JsonValue value)
                when value.GetValueKind() == JsonValueKind.Number && value.TryGetValue(out int number) => number,
            _ => held,
        };

        public long Long(string key, long held, long fallback) => Find(key) switch
        {
            (false, _) => fallback,
            (_, JsonValue value)
                when value.GetValueKind() == JsonValueKind.Number && value.TryGetValue(out long number) => number,
            _ => held,
        };

        public string? Text(string key, string? held, string? fallback) => Find(key) switch
        {
            (false, _) => fallback,
            (_, JsonValue value) when value.GetValueKind() == JsonValueKind.String => value.GetValue<string>(),
            _ => held,
        };

        public T Choice<T>(string key, T held, T fallback)
            where T : struct, Enum
        {
            var (found, _) = Find(key);
            if (!found)
            {
                return fallback;
            }

            return Text(key, null, null) is { } text
                && Enum.TryParse<T>(text, ignoreCase: false, out var choice)
                && Enum.IsDefined(choice)
                ? choice
                : held;
        }

        public AiProvider? Provider(string key, AiProvider? held)
        {
            var text = Text(key, held?.ToString(), null);
            if (text is null)
            {
                return null;
            }

            return Enum.TryParse<AiProvider>(text, ignoreCase: false, out var provider) && Enum.IsDefined(provider)
                ? provider
                : held;
        }

        // The whole map, as the category goes whole; an entry that is no text is left out.
        public ShortcutOverrideMap Overrides(string key, ShortcutOverrideMap held)
        {
            var (found, node) = Find(key);
            if (!found)
            {
                return new ShortcutOverrideMap();
            }

            if (node is not JsonObject entries)
            {
                return held;
            }

            var overrides = new ShortcutOverrideMap();
            foreach (var (action, chord) in entries)
            {
                if (chord is JsonValue value && value.GetValueKind() == JsonValueKind.String)
                {
                    overrides[action] = value.GetValue<string>();
                }
            }

            return overrides;
        }

        private (bool Found, JsonNode? Node) Find(string key) =>
            document.TryGetPropertyValue(key, out var node) ? (true, node) : (false, null);
    }
}
