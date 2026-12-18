using TablePro.App.Model.QuickSwitcher;

namespace TablePro.App.Services;

internal static class PaletteSettings
{
    private static readonly (string CardKey, string SectionKey)[] Entries =
    [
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
        ("McpServerCard", "McpHeader"),
        ("McpPortCard", "McpHeader"),
        ("UpdateChannelCard", "UpdatesHeader"),
        ("SyncProviderCard", "SyncHeader"),
    ];

    public static IReadOnlyList<PaletteItem> Build()
    {
        var items = new List<PaletteItem>();
        foreach (var (cardKey, sectionKey) in Entries)
        {
            var header = Strings.Get(cardKey + ".Header");
            if (header.Length == 0)
            {
                continue;
            }

            var section = Strings.Get(sectionKey + ".Text");
            var description = Strings.Get(cardKey + ".Description");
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
}
