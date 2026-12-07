import Foundation

// The sidebar's groups have no titles; spacing alone separates them, as in System Settings.
enum SettingsSectionID: String, CaseIterable, Sendable {
    case app
    case editing
    case services
    case account
}

struct SettingsSection: Equatable, Sendable {
    let id: SettingsSectionID
    let panes: [SettingsPane]
}

enum SettingsSidebarRow: Hashable, Sendable {
    case pane(SettingsPane)
    case page(title: String, location: SettingsLocation)
    case spacer(before: SettingsSectionID)
}

struct SettingsSearchResult: Hashable, Sendable {
    struct Page: Hashable, Sendable {
        let title: String
        let location: SettingsLocation
    }

    let pane: SettingsPane
    let pages: [Page]
}

// A pane's root matches its pane; a page, or a row with its anchor, lists as a result under it.
struct SettingsSearchEntry: Hashable, Sendable {
    let title: String
    let keywords: [String]
    let location: SettingsLocation

    init(title: String, keywords: [String] = [], location: SettingsLocation) {
        self.title = title
        self.keywords = keywords
        self.location = location
    }
}

enum SettingsNavigation {
    static let sections: [SettingsSection] = [
        SettingsSection(id: .app, panes: [.general, .appearance, .notifications]),
        SettingsSection(id: .editing, panes: [.editor, .data, .keyboard]),
        SettingsSection(id: .services, panes: [.connections, .ai, .plugins]),
        SettingsSection(id: .account, panes: [.sync, .account]),
    ]

    static let orderedPanes: [SettingsPane] = sections.flatMap(\.panes)

    static let defaultPane: SettingsPane = .general

    static func pane(forURLIdentifier identifier: String) -> SettingsPane? {
        SettingsPane(urlIdentifier: identifier)
    }

    // Dynamic entries are names only the running app knows: plugin names, AI provider names. Hidden rows are the ones a
    // pane does not draw right now, so a result never points at a row that is not there.
    static func results(
        matching query: String,
        adding dynamicEntries: [SettingsSearchEntry] = [],
        hiding hiddenRows: Set<SettingsRowID> = []
    ) -> [SettingsSearchResult] {
        index(adding: dynamicEntries).results(matching: query, hiding: hiddenRows)
    }

    static func panes(matching query: String, adding dynamicEntries: [SettingsSearchEntry] = []) -> [SettingsPane] {
        results(matching: query, adding: dynamicEntries).map(\.pane)
    }

    static func rows(
        matching query: String,
        adding dynamicEntries: [SettingsSearchEntry] = [],
        hiding hiddenRows: Set<SettingsRowID> = []
    ) -> [SettingsSidebarRow] {
        guard SettingsSearchIndex.isFiltering(query) else {
            return sections.enumerated().flatMap { offset, section -> [SettingsSidebarRow] in
                let spacer: [SettingsSidebarRow] = offset == 0 ? [] : [.spacer(before: section.id)]
                return spacer + section.panes.map { .pane($0) }
            }
        }
        return results(matching: query, adding: dynamicEntries, hiding: hiddenRows).flatMap { result -> [SettingsSidebarRow] in
            [.pane(result.pane)] + result.pages.map { .page(title: $0.title, location: $0.location) }
        }
    }

    // Rows come from the same definitions the panes draw, so search finds what is on screen and lands on it.
    static var standardEntries: [SettingsSearchEntry] {
        let panes = SettingsPane.allCases.map {
            SettingsSearchEntry(title: $0.title, keywords: $0.searchKeywords, location: .root($0))
        }
        let pages = SettingsPage.allCases.map {
            SettingsSearchEntry(title: $0.title, keywords: $0.searchKeywords, location: SettingsLocation(page: $0))
        }
        let rows = SettingsRow.all.map { row in
            SettingsSearchEntry(
                title: row.title,
                keywords: [row.detail].compactMap { $0 } + row.keywords + row.aliases,
                location: SettingsLocation(row: row)
            )
        }
        return panes + pages + rows
    }

    private static let standardIndex = SettingsSearchIndex(entries: standardEntries)

    private static func index(adding dynamicEntries: [SettingsSearchEntry]) -> SettingsSearchIndex {
        dynamicEntries.isEmpty ? standardIndex : standardIndex.adding(dynamicEntries)
    }
}

// Each term must start a word of one entry, so "date" never finds "Update".
struct SettingsSearchIndex: Sendable {
    private struct Prepared: Sendable {
        let entry: SettingsSearchEntry
        let wordStarts: [String]

        func matches(_ terms: [String]) -> Bool {
            terms.allSatisfy { term in wordStarts.contains { $0.hasPrefix(term) } }
        }
    }

    private let locale: Locale
    private let prepared: [Prepared]

    init(entries: [SettingsSearchEntry], locale: Locale = .current) {
        self.locale = locale
        self.prepared = entries.map { Self.prepare($0, locale: locale) }
    }

    private init(locale: Locale, prepared: [Prepared]) {
        self.locale = locale
        self.prepared = prepared
    }

    func adding(_ entries: [SettingsSearchEntry]) -> SettingsSearchIndex {
        SettingsSearchIndex(locale: locale, prepared: prepared + entries.map { Self.prepare($0, locale: locale) })
    }

    func results(matching query: String, hiding hiddenRows: Set<SettingsRowID> = []) -> [SettingsSearchResult] {
        let terms = Self.terms(in: query, locale: locale)
        guard !terms.isEmpty else {
            return SettingsNavigation.orderedPanes.map { SettingsSearchResult(pane: $0, pages: []) }
        }
        var matchedPanes: Set<SettingsPane> = []
        var pages: [SettingsPane: [SettingsSearchResult.Page]] = [:]
        for item in prepared where item.matches(terms) {
            let location = item.entry.location
            if let anchor = location.anchor, hiddenRows.contains(anchor) { continue }
            if location.isRoot, location.anchor == nil {
                matchedPanes.insert(location.pane)
            } else if pages[location.pane]?.contains(where: { $0.location == location }) != true {
                pages[location.pane, default: []].append(.init(title: item.entry.title, location: location))
            }
        }
        return SettingsNavigation.orderedPanes.compactMap { pane in
            let panePages = pages[pane] ?? []
            guard matchedPanes.contains(pane) || !panePages.isEmpty else { return nil }
            return SettingsSearchResult(pane: pane, pages: panePages)
        }
    }

    static func isFiltering(_ query: String, locale: Locale = .current) -> Bool {
        !terms(in: query, locale: locale).isEmpty
    }

    static func terms(in query: String, locale: Locale) -> [String] {
        query.split(whereSeparator: \.isWhitespace)
            .map { fold(String($0).trimmingCharacters(in: .punctuationCharacters), locale: locale) }
            .filter { term in term.contains { $0.isLetter || $0.isNumber } }
    }

    static func fold(_ text: String, locale: Locale) -> String {
        // Vietnamese đ is a letter of its own, not d with a diacritic, so folding keeps it.
        text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: locale)
            .replacingOccurrences(of: "đ", with: "d")
    }

    private static func prepare(_ entry: SettingsSearchEntry, locale: Locale) -> Prepared {
        let texts = [entry.title] + entry.keywords
        return Prepared(entry: entry, wordStarts: texts.flatMap { wordStarts(in: fold($0, locale: locale)) })
    }

    // Han text has no spaces, so each ideograph also starts a word.
    private static func wordStarts(in text: String) -> [String] {
        var starts: Set<String.Index> = []
        text.enumerateSubstrings(in: text.startIndex..<text.endIndex, options: [.byWords, .substringNotRequired]) { _, range, _, _ in
            starts.insert(range.lowerBound)
        }
        for index in text.indices where text[index].unicodeScalars.first?.properties.isIdeographic == true {
            starts.insert(index)
        }
        return starts.map { String(text[$0...]) }
    }
}

extension SettingsPane {
    // Panes drawn from row definitions are found through their rows. These are the words of the rest, earlier names in
    // the user's language, then English terms that stay searchable in every language.
    var searchKeywords: [String] {
        localizedSearchKeywords + searchAliases
    }

    private var localizedSearchKeywords: [String] {
        switch self {
        case .general:
            [String(localized: "Sidebar & Tabs"), String(localized: "Privacy")]
        case .appearance, .notifications, .editor, .data:
            []
        case .keyboard:
            [String(localized: "Restore Defaults…")]
        case .connections:
            [String(localized: "Profiles")]
        case .ai:
            ["MCP", String(localized: "Add Provider"), String(localized: "Outside MCP Servers")]
        case .plugins:
            [
                String(localized: "Extensions"),
                String(localized: "Modules"),
                String(localized: "Database Drivers"),
                String(localized: "Export Formats"),
                String(localized: "Import Formats"),
                String(localized: "Install from File…"),
                String(localized: "Couldn't Load"),
            ] + AppModule.allCases.map(\.title)
        case .sync:
            [
                String(localized: "Sync this Mac with"),
                "TablePro Sync",
                String(localized: "Delete iCloud Data…"),
                String(localized: "Last synced"),
                String(localized: "Sync Now"),
                String(localized: "What Syncs"),
                String(localized: "Connections"),
                String(localized: "Passwords"),
                String(localized: "Groups & Tags"),
                String(localized: "SSH Profiles"),
                String(localized: "Credential Profiles"),
                String(localized: "Table Favorites"),
                String(localized: "Table Folders"),
                String(localized: "Database Favorites"),
                String(localized: "Saved Queries"),
            ]
        case .account:
            [
                String(localized: "Plan"),
                String(localized: "Sign In"),
                String(localized: "Sign Out…"),
                String(localized: "Upgrade…"),
            ]
        }
    }

    // A term listed on one pane only (theme, license, shortcut, MCP, SQL) stays off every other pane.
    private var searchAliases: [String] {
        switch self {
        case .general:
            ["general", "sidebar and tabs", "sidebar", "tabs", "relaunch"]
        case .appearance:
            ["theme", "themes", "dark", "light", "font", "fonts", "import theme", "export theme", "custom theme", "vs code"]
        case .notifications:
            ["alert", "notify", "notification", "permission"]
        case .keyboard:
            ["shortcut", "shortcuts", "key", "keys", "binding", "bindings", "hotkey", "key equivalent", "chord", "menu"]
        case .connections:
            ["connection", "profiles", "credential", "credentials", "ssh", "password", "bastion", "tunnel", "jump host"]
        case .editor:
            ["sql", "code", "formatter", "formatting"]
        case .data:
            ["grid", "results", "rows", "filters", "history"]
        case .ai:
            ["assistant", "model", "provider", "mcp", "model context protocol", "claude", "cursor", "api key", "agent"]
        case .plugins:
            [
                "extension", "extensions", "plugin", "plugins", "driver", "drivers", "module", "install", "uninstall",
                "registry", "tableplugin",
            ]
        case .sync:
            [
                "icloud", "apple account", "keychain", "password", "connections", "saved queries", "favorites", "folders",
                "credential", "device", "last synced", "sync now", "cloudkit", "tablepro sync", "provider", "move",
                "end-to-end",
            ]
        case .account:
            [
                "license", "license key", "plan", "subscription", "team", "teams", "pro", "sign in", "sign out",
                "devices", "device", "billing", "payment", "offline", "machine id", "verify", "refresh", "features",
                "upgrade", "account",
            ]
        }
    }
}

extension SettingsPage {
    var searchKeywords: [String] {
        localizedSearchKeywords + searchAliases
    }

    // Pages drawn from row definitions are found through their rows; these list the words of the rest.
    private var localizedSearchKeywords: [String] {
        switch self {
        case .softwareUpdate: [String(localized: "What's New")]
        case .commandLineTool, .manageThemes, .filters, .queryHistory, .dataRewind, .mcpApprovals: []
        case .credentialProfiles: [String(localized: "Add Credential Profile…")]
        case .sshProfiles: [String(localized: "Add SSH Profile…")]
        case .linkedFolders: [String(localized: "Add Folder…"), String(localized: "Show in Finder")]
        case .trustedLinks: [String(localized: "Forget All…")]
        case .sqlFormatting:
            [
                String(localized: "Indentation"),
                String(localized: "Line Breaks"),
                String(localized: "Rules file"),
                String(localized: "Commas"),
                String(localized: "Line width"),
                String(localized: "Join condition"),
                String(localized: "Align column aliases"),
            ]
        case .slashCommands: [String(localized: "Add Command…")]
        case .mcpTokens: [String(localized: "Generate Token")]
        case .mcpOutsideServers: [String(localized: "Add Server…")]
        case .accountFeatures, .accountDevices, .accountTeams, .accountOffline: []
        case .accountEncryption:
            [String(localized: "Recovery key"), String(localized: "Replace…"), String(localized: "Devices With Your Keys")]
        }
    }

    private var searchAliases: [String] {
        switch self {
        case .softwareUpdate: ["update", "updates", "version", "sparkle"]
        case .commandLineTool: ["cli", "command line", "terminal", "tablepro command", "shell"]
        case .manageThemes: ["theme library", "import theme", "export theme", "custom theme", "theme editor", "vs code"]
        case .credentialProfiles: ["credential", "credentials", "password", "profile", "vault", "keychain", "pgpass"]
        case .sshProfiles: ["ssh", "ssh servers", "profile", "bastion", "tunnel", "jump host", "totp", "private key"]
        case .linkedFolders: ["linked folders", "watched folder", "shared connections", "shared folder", "team folder"]
        case .trustedLinks: ["trusted", "links", "url", "deep link", "forget"]
        case .sqlFormatting: ["formatter", "format", "beautify", "pretty print", "indent", "uppercase", "lowercase"]
        case .filters: ["filter", "filter bar", "where"]
        case .queryHistory: ["history", "cleanup", "retention"]
        case .dataRewind: ["rewind", "undo", "saved changes", "restore"]
        case .slashCommands: ["slash command", "command", "prompt", "template"]
        case .mcpApprovals: ["approved", "approval", "grants", "forget", "mcp"]
        case .mcpTokens: ["token", "tokens", "access token", "revoke", "bearer", "mcp"]
        case .mcpOutsideServers: ["outside servers", "remote server", "mcp", "tools"]
        case .accountFeatures: ["pro features", "plan features"]
        case .accountDevices: ["device", "this mac", "machine", "activation"]
        case .accountTeams: ["team", "organization", "members"]
        case .accountEncryption: ["e2e", "encryption", "recovery key", "approve device", "keys", "sign out"]
        case .accountOffline: ["license key", "offline", "machine id", "activation file"]
        }
    }
}
