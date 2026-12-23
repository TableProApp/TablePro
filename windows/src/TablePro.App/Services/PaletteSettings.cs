using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App.Services;

internal static class PaletteSettings
{
    private const string DataFolder = "DataFolderCard";

    private static readonly (string CardKey, string SectionKey)[] Entries =
    [
        ("AccountCard", "AccountHeader"),
        ("ThemeCard", "AppearanceHeader"),
        ("ReopenCard", "StartupHeader"),
        ("FontSizeCard", "EditorHeader"),
        ("FontFamilyCard", "EditorHeader"),
        ("WordWrapCard", "EditorHeader"),
        ("StatementCard", "EditorHeader"),
        ("FoldingCard", "EditorHeader"),
        ("VimCard", "EditorHeader"),
        ("ShortcutsCard", "EditorHeader"),
        ("LightSchemeCard", "EditorHeader"),
        ("DarkSchemeCard", "EditorHeader"),
        ("TerminalCard", "TerminalHeader"),
        ("GridFontCard", "GridHeader"),
        ("GridFontSizeCard", "GridHeader"),
        ("GridRowHeightCard", "GridHeader"),
        ("GridAlternateRowsCard", "GridHeader"),
        ("GridWrapCard", "GridHeader"),
        ("GridDateFormatCard", "GridHeader"),
        ("NullDisplayCard", "GridHeader"),
        ("RowLimitCard", "QueriesHeader"),
        ("ResultsKeptCard", "QueriesHeader"),
        ("ScriptErrorCard", "QueriesHeader"),
        ("TimeoutCard", "QueriesHeader"),
        ("PageSizeCard", "PaginationHeader"),
        ("CountThresholdCard", "PaginationHeader"),
        ("HistoryRetentionCard", "HistoryHeader"),
        ("HistoryMaxCard", "HistoryHeader"),
        ("ClearHistoryCard", "HistoryHeader"),
        ("NotifyCard", "NotificationsHeader"),
        ("NotifyAfterCard", "NotificationsHeader"),
        ("AiProviderCard", "AiHeader"),
        ("AiAddressCard", "AiHeader"),
        ("AiKeyCard", "AiHeader"),
        ("AiModelCard", "AiHeader"),
        ("McpServerCard", "McpHeader"),
        ("McpPortCard", "McpHeader"),
        ("UpdateChannelCard", "UpdatesHeader"),
        ("SyncProviderCard", "SyncHeader"),
        (DataFolder, "AboutHeader"),
    ];

    public static IReadOnlyList<PaletteItem> Build(AppSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);
        var items = new List<PaletteItem>();
        foreach (var (cardKey, sectionKey) in Entries)
        {
            // A string for x:Uid, whose property the resource map keeps after a slash. The account card words its header as it signs in and out.
            var header = Strings.Get(cardKey == "AccountCard" ? "AccountTitle" : cardKey + "/Header");
            if (header.Length == 0 || !IsShown(cardKey, settings.AiProvider))
            {
                continue;
            }

            var section = Strings.Get(sectionKey + "/Text");
            var description = Strings.Get(cardKey + "/Description");
            items.Add(new PaletteItem
            {
                FrecencyKey = "setting:" + cardKey,
                Name = header,
                Kind = PaletteItemKind.Setting,
                Subtitle = section,
                Body = description,
                Action = cardKey,
            });
        }

        return items;
    }

    public static void Show(SettingsView settings, string cardKey)
    {
        ArgumentNullException.ThrowIfNull(settings);
        // Its card is in a section that starts closed.
        if (cardKey == DataFolder)
        {
            settings.ShowAbout();
        }

        settings.ShowCard(cardKey);
    }

    // Settings hides the cards the chosen provider has no use for.
    private static bool IsShown(string cardKey, AiProvider? provider) => cardKey switch
    {
        "AiAddressCard" => provider == AiProvider.OpenAICompatible,
        "AiKeyCard" or "AiModelCard" => provider is not null,
        _ => true,
    };
}
