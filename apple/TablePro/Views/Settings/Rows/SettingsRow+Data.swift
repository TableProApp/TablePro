import Foundation

extension SettingsRow {
    static let rowHeight = SettingsRow(
        "data.row-height", .root(.data), String(localized: "Row height"), keywords: [String(localized: "Grid")],
        aliases: ["grid", "density"]
    )
    static let alternateRows = SettingsRow(
        "data.alternate-rows", .root(.data), String(localized: "Show alternate row backgrounds"), aliases: ["zebra", "alternating"]
    )
    static let rowNumbers = SettingsRow("data.row-numbers", .root(.data), String(localized: "Show row numbers"))
    static let wrapText = SettingsRow(
        "data.wrap-text",
        .root(.data),
        String(localized: "Wrap text in cells"),
        detail: String(localized: "Long values wrap onto up to 10 lines in new tabs. View > Wrap Text changes the open grid."),
        aliases: ["wrap"]
    )
    static let gridInvisibles = SettingsRow(
        "data.show-invisibles",
        .root(.data),
        String(localized: "Show invisible characters"),
        detail: String(localized: "Marks zero-width, control and special space characters in cells and value fields."),
        aliases: ["invisible", "whitespace"]
    )
    static let autoInspector = SettingsRow(
        "data.auto-inspector", .root(.data), String(localized: "Show inspector when a row is selected"), aliases: ["inspector"]
    )
    static let dateFormat = SettingsRow(
        "data.date-format", .root(.data), String(localized: "Date format"), keywords: [String(localized: "Values")],
        aliases: ["date", "timestamp"]
    )
    static let nullDisplay = SettingsRow("data.null-display", .root(.data), String(localized: "NULL display"), aliases: ["null"])
    static let colorValuesByType = SettingsRow(
        "data.color-values-by-type",
        .root(.data),
        String(localized: "Color values by type"),
        detail: String(localized: "Draws strings, numbers, dates and other typed values in the theme's Values colors."),
        aliases: ["colour", "syntax"]
    )
    static let smartDetection = SettingsRow(
        "data.smart-detection",
        .root(.data),
        String(localized: "Smart value detection"),
        detail: String(localized: "Shows UUIDs, Unix timestamps, JSON and serialized values in a readable form, judged from the first rows."),
        aliases: ["uuid", "timestamp", "json"]
    )
    static let defaultJSONView = SettingsRow("data.json-view", .root(.data), String(localized: "Default JSON view"), aliases: ["json"])
    static let defaultSort = SettingsRow(
        "data.default-sort",
        .root(.data),
        String(localized: "Default sort"),
        detail: String(localized: "Applied when a table first opens."),
        keywords: [String(localized: "Sorting")],
        aliases: ["sort", "order"]
    )
    static let sortDirection = SettingsRow(
        "data.sort-direction",
        .root(.data),
        String(localized: "Sort direction"),
        detail: String(localized: "Also the direction of the first click on a column header."),
        aliases: ["sort", "ascending", "descending"]
    )
    static let copyRowsAs = SettingsRow(
        "data.copy-rows-as",
        .root(.data),
        String(localized: "Copy rows as"),
        detail: String(localized: "A single cell still copies its value. Edit > Copy Special offers every format."),
        keywords: [String(localized: "Copying")],
        aliases: ["copy", "csv", "tsv", "markdown"]
    )
    static let pageSize = SettingsRow(
        "data.page-size", .root(.data), String(localized: "Page size"), keywords: [String(localized: "Pages and Limits")],
        aliases: ["pagination", "rows"]
    )
    static let exactRowCount = SettingsRow(
        "data.exact-row-count",
        .root(.data),
        String(localized: "Exact row count"),
        detail: String(localized: "Larger tables show an estimated count, which avoids a slow COUNT(*)."),
        aliases: ["count"]
    )
    static let queryResultLimit = SettingsRow(
        "data.query-result-limit",
        .root(.data),
        String(localized: "Query result limit"),
        detail: String(
            localized: """
            SELECT queries without their own LIMIT stop at this many rows. The editor text never changes. \
            Fetch All and Execute Without Limit skip it once.
            """
        ),
        aliases: ["limit", "cap"]
    )
    static let resultsKeptPerRun = SettingsRow(
        "data.results-kept",
        .root(.data),
        String(localized: "Results kept per run"),
        detail: String(localized: "A run that returns more keeps only the newest. Pinned results always stay."),
        aliases: ["results"]
    )

    static let filterDefaultColumn = SettingsRow(
        "data.filters.default-column", SettingsLocation(page: .filters), String(localized: "Default column"),
        keywords: [String(localized: "New Rows")], aliases: ["filter"]
    )
    static let filterDefaultOperator = SettingsRow(
        "data.filters.default-operator", SettingsLocation(page: .filters), String(localized: "Default operator"),
        aliases: ["filter", "where"]
    )
    static let filterColumnOrder = SettingsRow(
        "data.filters.column-order", SettingsLocation(page: .filters), String(localized: "Column order"),
        keywords: [String(localized: "Column Picker")], aliases: ["filter"]
    )
    static let savedFilters = SettingsRow(
        "data.filters.saved-filters", SettingsLocation(page: .filters), String(localized: "Saved filters"),
        keywords: [String(localized: "Reopening a Table")], aliases: ["restore filters"]
    )
    static let alwaysShowFilterBar = SettingsRow(
        "data.filters.always-show-bar", SettingsLocation(page: .filters), String(localized: "Always show the filter bar"),
        aliases: ["filter bar"]
    )

    static let historyAutoCleanup = SettingsRow(
        "data.history.auto-cleanup",
        SettingsLocation(page: .queryHistory),
        String(localized: "Remove old entries automatically"),
        detail: String(
            localized: """
            Removes entries past these limits at launch, every 100 queries and when a limit changes. \
            Removed entries can't be recovered.
            """
        ),
        aliases: ["cleanup", "retention"]
    )
    static let historyMaxEntries = SettingsRow(
        "data.history.max-entries", SettingsLocation(page: .queryHistory), String(localized: "Maximum entries"),
        aliases: ["max entries"]
    )
    static let historyMaxDays = SettingsRow(
        "data.history.max-days",
        SettingsLocation(page: .queryHistory),
        String(localized: "Keep entries for"),
        detail: String(localized: "Earlier versions of query tabs are kept this long too, up to 30 days."),
        aliases: ["retention"]
    )
    static let clearHistory = SettingsRow(
        "data.history.clear",
        SettingsLocation(page: .queryHistory),
        String(localized: "Clear query history"),
        detail: String(localized: "Also deletes saved changes kept for Data Rewind and earlier versions of query tabs."),
        aliases: ["clear history"]
    )

    static let keepSavedChanges = SettingsRow(
        "data.rewind.keep",
        SettingsLocation(page: .dataRewind),
        String(localized: "Keep saved changes for restoring"),
        detail: String(localized: "Keeps what rows looked like before each save, for 7 days, on this Mac only. Encrypted and never synced."),
        aliases: ["rewind", "undo"]
    )
    static let clearSavedChanges = SettingsRow(
        "data.rewind.clear",
        SettingsLocation(page: .dataRewind),
        String(localized: "Clear saved changes"),
        detail: String(localized: "Committed saves stay committed. Their previous values can no longer be restored."),
        aliases: ["rewind"]
    )

    static let dataRows: [SettingsRow] = [
        rowHeight, alternateRows, rowNumbers, wrapText, gridInvisibles, autoInspector, dateFormat, nullDisplay,
        colorValuesByType, smartDetection, defaultJSONView, defaultSort, sortDirection, copyRowsAs, pageSize, exactRowCount,
        queryResultLimit, resultsKeptPerRun, filterDefaultColumn, filterDefaultOperator, filterColumnOrder, savedFilters,
        alwaysShowFilterBar, historyAutoCleanup, historyMaxEntries, historyMaxDays, clearHistory, keepSavedChanges,
        clearSavedChanges,
    ]
}
