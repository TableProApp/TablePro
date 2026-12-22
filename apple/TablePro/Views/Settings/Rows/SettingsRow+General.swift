import Foundation

extension SettingsRow {
    static let language = SettingsRow("general.language", .root(.general), String(localized: "Language"), aliases: ["language"])
    static let startup = SettingsRow(
        "general.startup", .root(.general), String(localized: "When TablePro starts"), aliases: ["startup", "launch"]
    )
    static let showConnections = SettingsRow(
        "general.show-connections",
        .root(.general),
        String(localized: "Show connections"),
        detail: String(localized: "A strip on the window's leading edge with each open connection and database. It appears once more than one is open."),
        keywords: [String(localized: "Sidebar")],
        aliases: ["sidebar", "strip", "rail"]
    )
    // The id and aliases outlive the old "Default layout" title, so saved searches and deep links still land here.
    static let sidebarLayout = SettingsRow(
        "general.sidebar-layout",
        .root(.general),
        String(localized: "Show all databases"),
        detail: String(localized: "Used when a connection opens, unless you changed it for that connection in the sidebar's View Options. For servers with a database tree."),
        keywords: [String(localized: "Default layout")],
        aliases: ["tree", "list", "layout", "all databases"]
    )
    static let showObjectIcons = SettingsRow(
        "general.show-object-icons", .root(.general), String(localized: "Show icons"), aliases: ["object icons", "view options"]
    )
    static let showObjectComments = SettingsRow(
        "general.show-object-comments",
        .root(.general),
        String(localized: "Show comments"),
        detail: String(localized: "In the sidebar, the inspector and data grid column header tooltips."),
        aliases: ["object comments"]
    )
    static let showSystemContainers = SettingsRow(
        "general.show-system-containers",
        .root(.general),
        String(localized: "Show system databases and schemas"),
        detail: String(localized: "Such as mysql and information_schema, in the sidebar and its database filter. The database switcher always lists them."),
        aliases: ["system databases", "schemas"]
    )
    static let showPartitions = SettingsRow(
        "general.show-partitions", .root(.general), String(localized: "Show partitions"), aliases: ["partitions"]
    )
    static let showRowCounts = SettingsRow(
        "general.show-row-counts",
        .root(.general),
        String(localized: "Show row counts"),
        detail: String(localized: "Beside each table, when the server reports one. Most servers report an estimate."),
        aliases: ["row counts"]
    )
    static let sidebarRowSize = SettingsRow(
        "general.sidebar-row-size",
        .root(.general),
        String(localized: "Row size"),
        detail: String(localized: "Match System follows Sidebar icon size in System Settings."),
        aliases: ["density"]
    )
    static let tableClick = SettingsRow(
        "general.table-click",
        .root(.general),
        String(localized: "Click a table to"),
        detail: String(localized: "A preview tab is reused by the next table you click. Double-click a table or press Return to open it in a tab that stays."),
        keywords: [String(localized: "Tabs")],
        aliases: ["tabs", "preview tabs", "single click", "double-click"]
    )
    static let shareUsageData = SettingsRow(
        "general.share-usage-data",
        .root(.general),
        String(localized: "Share usage data"),
        detail: String(
            localized: """
            Sent to PostHog: app and macOS versions, Mac model, screen size, architecture, language, \
            time zone, database types, connection count, first connection and query, plan prompts, \
            sign-in and sign-out, and your account ID once you sign in. Never hostnames, credentials, \
            queries, or rows.
            """
        ),
        keywords: [String(localized: "Privacy")],
        aliases: ["privacy", "analytics", "telemetry"]
    )
    static let resetAll = SettingsRow(
        "general.reset-all",
        .root(.general),
        String(localized: "Reset all settings"),
        detail: String(localized: "Returns every section to its defaults."),
        aliases: ["reset", "defaults"]
    )

    static let automaticUpdateChecks = SettingsRow(
        "general.software-update.automatic-checks",
        SettingsLocation(page: .softwareUpdate),
        String(localized: "Automatically check for updates"),
        keywords: [String(localized: "Automatic Updates")],
        aliases: ["update", "updates", "sparkle"]
    )
    static let automaticUpdateDownloads = SettingsRow(
        "general.software-update.automatic-downloads",
        SettingsLocation(page: .softwareUpdate),
        String(localized: "Download and install updates automatically"),
        detail: String(localized: "A new version downloads in the background and installs the next time you quit TablePro."),
        aliases: ["automatic updates"]
    )
    static let updateChannel = SettingsRow(
        "general.software-update.channel",
        SettingsLocation(page: .softwareUpdate),
        String(localized: "Update channel"),
        detail: String(localized: "Betas get new features first. Switching back to Stable keeps the beta you have until a newer release ships."),
        aliases: ["beta", "channel", "stable"]
    )

    static let generalRows: [SettingsRow] = [
        language, startup, showConnections, sidebarLayout, showObjectIcons, showObjectComments,
        showSystemContainers, showPartitions, showRowCounts, sidebarRowSize, tableClick, shareUsageData, resetAll,
        automaticUpdateChecks, automaticUpdateDownloads, updateChannel,
    ]
}
