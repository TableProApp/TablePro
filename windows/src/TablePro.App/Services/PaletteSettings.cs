using TablePro.App.Model;
using TablePro.App.Model.QuickSwitcher;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App.Services;

internal static class PaletteSettings
{
    private const string DataFolder = "DataFolderCard";

    // Each card with its page, and the string of the section it is under, or of its page where the page has only one.
    private static readonly (string CardKey, SettingsPage Page, string SectionKey)[] Entries =
    [
        ("AccountCard", SettingsPage.Account, "AccountPage/Content"),
        ("ThemeCard", SettingsPage.Appearance, "AppearancePage/Content"),
        ("ReopenCard", SettingsPage.General, "StartupHeader/Text"),
        ("FontSizeCard", SettingsPage.Editor, "EditorPage/Content"),
        ("FontFamilyCard", SettingsPage.Editor, "EditorPage/Content"),
        ("WordWrapCard", SettingsPage.Editor, "EditorPage/Content"),
        ("StatementCard", SettingsPage.Editor, "EditorPage/Content"),
        ("FoldingCard", SettingsPage.Editor, "EditorPage/Content"),
        ("VimCard", SettingsPage.Editor, "EditorPage/Content"),
        ("ShortcutsCard", SettingsPage.Editor, "EditorPage/Content"),
        ("LightSchemeCard", SettingsPage.Editor, "EditorPage/Content"),
        ("DarkSchemeCard", SettingsPage.Editor, "EditorPage/Content"),
        ("TerminalCard", SettingsPage.General, "TerminalHeader/Text"),
        ("ShareUsageDataCard", SettingsPage.General, "PrivacyHeader/Text"),
        ("GridFontCard", SettingsPage.Data, "GridHeader/Text"),
        ("GridFontSizeCard", SettingsPage.Data, "GridHeader/Text"),
        ("GridRowHeightCard", SettingsPage.Data, "GridHeader/Text"),
        ("GridAlternateRowsCard", SettingsPage.Data, "GridHeader/Text"),
        ("GridWrapCard", SettingsPage.Data, "GridHeader/Text"),
        ("GridDateFormatCard", SettingsPage.Data, "GridHeader/Text"),
        ("NullDisplayCard", SettingsPage.Data, "GridHeader/Text"),
        ("RowLimitCard", SettingsPage.Data, "QueriesHeader/Text"),
        ("ResultsKeptCard", SettingsPage.Data, "QueriesHeader/Text"),
        ("ScriptErrorCard", SettingsPage.Data, "QueriesHeader/Text"),
        ("TimeoutCard", SettingsPage.Data, "QueriesHeader/Text"),
        ("PageSizeCard", SettingsPage.Data, "PaginationHeader/Text"),
        ("CountThresholdCard", SettingsPage.Data, "PaginationHeader/Text"),
        ("HistoryRetentionCard", SettingsPage.Data, "HistoryHeader/Text"),
        ("HistoryMaxCard", SettingsPage.Data, "HistoryHeader/Text"),
        ("ClearHistoryCard", SettingsPage.Data, "HistoryHeader/Text"),
        ("NotifyCard", SettingsPage.Notifications, "NotificationsPage/Content"),
        ("NotifyAfterCard", SettingsPage.Notifications, "NotificationsPage/Content"),
        ("AiProviderCard", SettingsPage.Assistant, "AssistantPage/Content"),
        ("AiAddressCard", SettingsPage.Assistant, "AssistantPage/Content"),
        ("AiKeyCard", SettingsPage.Assistant, "AssistantPage/Content"),
        ("AiModelCard", SettingsPage.Assistant, "AssistantPage/Content"),
        ("McpServerCard", SettingsPage.Mcp, "McpPage/Content"),
        ("McpPortCard", SettingsPage.Mcp, "McpPage/Content"),
        ("UpdateChannelCard", SettingsPage.Updates, "UpdatesHeader/Text"),
        ("SyncProviderCard", SettingsPage.Sync, "SyncPage/Content"),
        (DataFolder, SettingsPage.Updates, "AboutHeader/Text"),
    ];

    public static IReadOnlyList<PaletteItem> Build(AppSettings settings, bool hasUsageData)
    {
        ArgumentNullException.ThrowIfNull(settings);
        var items = new List<PaletteItem>();
        foreach (var (cardKey, _, sectionKey) in Entries)
        {
            // A string for x:Uid, whose property the resource map keeps after a slash. The account card words its header as it signs in and out.
            var header = Strings.Get(cardKey == "AccountCard" ? "AccountTitle" : cardKey + "/Header");
            if (header.Length == 0 || !IsShown(cardKey, settings.AiProvider, hasUsageData))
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

        settings.ShowCard(Entries.First(entry => entry.CardKey == cardKey).Page, cardKey);
    }

    // Settings hides the cards the chosen provider has no use for, the channel of an app the Store updates, and
    // the usage data of a build that sends none.
    private static bool IsShown(string cardKey, AiProvider? provider, bool hasUsageData) => cardKey switch
    {
        "AiAddressCard" => provider == AiProvider.OpenAICompatible,
        "AiKeyCard" or "AiModelCard" => provider is not null,
        "ShareUsageDataCard" => hasUsageData,
        "UpdateChannelCard" => !AppStorage.IsFromStore,
        _ => true,
    };
}
