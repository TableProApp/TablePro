using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App.Services;

internal static class PaletteSettings
{
    private const string DataFolder = "DataFolderCard";

    // Each card with the string of the section it is under, or of its page where the page has only one.
    private static readonly (string CardKey, string SectionKey)[] Entries =
    [
        ("AccountCard", "AccountPage/Content"),
        ("ThemeCard", "AppearancePage/Content"),
        ("ReopenCard", "StartupHeader/Text"),
        ("FontSizeCard", "EditorPage/Content"),
        ("FontFamilyCard", "EditorPage/Content"),
        ("WordWrapCard", "EditorPage/Content"),
        ("StatementCard", "EditorPage/Content"),
        ("FoldingCard", "EditorPage/Content"),
        ("VimCard", "EditorPage/Content"),
        ("ShortcutsCard", "EditorPage/Content"),
        ("LightSchemeCard", "EditorPage/Content"),
        ("DarkSchemeCard", "EditorPage/Content"),
        ("TerminalCard", "TerminalHeader/Text"),
        ("GridFontCard", "GridHeader/Text"),
        ("GridFontSizeCard", "GridHeader/Text"),
        ("GridRowHeightCard", "GridHeader/Text"),
        ("GridAlternateRowsCard", "GridHeader/Text"),
        ("GridWrapCard", "GridHeader/Text"),
        ("GridDateFormatCard", "GridHeader/Text"),
        ("NullDisplayCard", "GridHeader/Text"),
        ("RowLimitCard", "QueriesHeader/Text"),
        ("ResultsKeptCard", "QueriesHeader/Text"),
        ("ScriptErrorCard", "QueriesHeader/Text"),
        ("TimeoutCard", "QueriesHeader/Text"),
        ("PageSizeCard", "PaginationHeader/Text"),
        ("CountThresholdCard", "PaginationHeader/Text"),
        ("HistoryRetentionCard", "HistoryHeader/Text"),
        ("HistoryMaxCard", "HistoryHeader/Text"),
        ("ClearHistoryCard", "HistoryHeader/Text"),
        ("NotifyCard", "NotificationsPage/Content"),
        ("NotifyAfterCard", "NotificationsPage/Content"),
        ("AiProviderCard", "AssistantPage/Content"),
        ("AiAddressCard", "AssistantPage/Content"),
        ("AiKeyCard", "AssistantPage/Content"),
        ("AiModelCard", "AssistantPage/Content"),
        ("McpServerCard", "McpPage/Content"),
        ("McpPortCard", "McpPage/Content"),
        ("UpdateChannelCard", "UpdatesHeader/Text"),
        ("SyncProviderCard", "SyncPage/Content"),
        (DataFolder, "AboutHeader/Text"),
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

            var section = Strings.Get(sectionKey);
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
        // Its card is in an expander that starts closed.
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
