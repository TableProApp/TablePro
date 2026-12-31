import Foundation

enum SettingsPage: CaseIterable, Hashable, Sendable {
    case softwareUpdate
    case commandLineTool
    case manageThemes
    case credentialProfiles
    case sshProfiles
    case linkedFolders
    case trustedLinks
    case sqlFormatting
    case filters
    case queryHistory
    case dataRewind
    case slashCommands
    case mcpApprovals
    case mcpTokens
    case mcpOutsideServers
    case accountFeatures
    case accountDevices
    case accountTeams
    case accountEncryption
    case accountOffline

    var parent: SettingsPane {
        switch self {
        case .softwareUpdate, .commandLineTool: .general
        case .manageThemes: .appearance
        case .credentialProfiles, .sshProfiles, .linkedFolders, .trustedLinks: .connections
        case .sqlFormatting: .editor
        case .filters, .queryHistory, .dataRewind: .data
        case .slashCommands, .mcpApprovals, .mcpTokens, .mcpOutsideServers: .ai
        case .accountFeatures, .accountDevices, .accountTeams, .accountEncryption, .accountOffline: .account
        }
    }

    var title: String {
        switch self {
        case .softwareUpdate: String(localized: "Software Update")
        case .commandLineTool: String(localized: "Command Line Tool")
        case .manageThemes: String(localized: "Manage Themes")
        case .credentialProfiles: String(localized: "Credential Profiles")
        case .sshProfiles: String(localized: "SSH Profiles")
        case .linkedFolders: String(localized: "Linked Folders")
        case .trustedLinks: String(localized: "Trusted Links")
        case .sqlFormatting: String(localized: "SQL Formatting")
        case .filters: String(localized: "Filters")
        case .queryHistory: String(localized: "Query History")
        case .dataRewind: String(localized: "Data Rewind")
        case .slashCommands: String(localized: "Slash Commands")
        case .mcpApprovals: String(localized: "Approved Connections")
        case .mcpTokens: String(localized: "Tokens")
        case .mcpOutsideServers: String(localized: "Outside MCP Servers")
        case .accountFeatures: String(localized: "Features")
        case .accountDevices: String(localized: "Devices")
        case .accountTeams: String(localized: "Teams")
        case .accountEncryption: String(localized: "End-to-End Encryption")
        case .accountOffline: String(localized: "Offline File and License Key")
        }
    }

    // Published in tablepro://settings/<pane>/<page> links, so it never follows a title.
    var urlIdentifier: String {
        switch self {
        case .softwareUpdate: "software-update"
        case .commandLineTool: "command-line-tool"
        case .manageThemes: "themes"
        case .credentialProfiles: "credential-profiles"
        case .sshProfiles: "ssh-profiles"
        case .linkedFolders: "linked-folders"
        case .trustedLinks: "trusted-links"
        case .sqlFormatting: "sql-formatting"
        case .filters: "filters"
        case .queryHistory: "query-history"
        case .dataRewind: "data-rewind"
        case .slashCommands: "slash-commands"
        case .mcpApprovals: "approvals"
        case .mcpTokens: "tokens"
        case .mcpOutsideServers: "outside-servers"
        case .accountFeatures: "features"
        case .accountDevices: "devices"
        case .accountTeams: "teams"
        case .accountEncryption: "encryption"
        case .accountOffline: "offline"
        }
    }

    var drillIdentifier: String { "settings-drill-\(urlIdentifier)" }
    var pageIdentifier: String { "settings-page-\(urlIdentifier)" }

    init?(urlIdentifier: String, in pane: SettingsPane) {
        guard let page = Self.pages(in: pane).first(where: { $0.urlIdentifier == urlIdentifier }) else { return nil }
        self = page
    }

    static func pages(in pane: SettingsPane) -> [SettingsPage] {
        allCases.filter { $0.parent == pane }
    }
}

enum SettingsRoute: Hashable, Sendable {
    case page(SettingsPage)
    case plugin(id: String)
    // A rejected bundle can carry the id of a loaded plugin, so it is told apart by its URL.
    case rejectedPlugin(URL)
    case aiProvider(UUID)
    // A team's keys, by its scope name, with the name the Teams page listed it under.
    case team(id: String, name: String)
    // One of a team's vaults, under the name it had when the page opened.
    case vault(id: String, name: String, team: VaultTeam)

    var pane: SettingsPane {
        switch self {
        case .page(let page): page.parent
        case .plugin, .rejectedPlugin: .plugins
        case .aiProvider: .ai
        case .team, .vault: .account
        }
    }

    var page: SettingsPage? {
        if case .page(let page) = self { return page }
        return nil
    }

    var defaultTitle: String {
        switch self {
        case .page(let page): page.title
        case .plugin: String(localized: "Plugin")
        case .rejectedPlugin(let url): url.deletingPathExtension().lastPathComponent
        case .aiProvider: String(localized: "AI Provider")
        case .team(_, let name), .vault(_, let name, _): name
        }
    }
}

extension SettingsRoute: SettingsDrillIdentifying {
    var settingsDrillIdentifier: String? {
        switch self {
        case .page(let page): page.drillIdentifier
        case .team(let id, _): "settings-drill-team-\(id)"
        case .vault(let id, _, _): "settings-drill-vault-\(id)"
        case .plugin, .rejectedPlugin, .aiProvider: nil
        }
    }
}

struct SettingsLocation: Hashable, Sendable {
    let pane: SettingsPane
    let routes: [SettingsRoute]
    // The row a link or a search result lands on. Only a request carries it: history keeps the page alone.
    let anchor: SettingsRowID?

    // A route of another pane could never be shown under this one, and an anchor lands only on its own page.
    init(pane: SettingsPane, routes: [SettingsRoute] = [], anchor: SettingsRowID? = nil) {
        self.pane = pane
        self.routes = Array(routes.prefix { $0.pane == pane })
        let routes = self.routes
        self.anchor = anchor.flatMap { id in
            SettingsRow.row(for: id)?.location == SettingsLocation(pane: pane, routes: routes) ? id : nil
        }
    }

    init(page: SettingsPage, anchor: SettingsRowID? = nil) {
        self.init(pane: page.parent, routes: [.page(page)], anchor: anchor)
    }

    // Where a row sits, asking to land on it.
    init(row: SettingsRow) {
        self.init(pane: row.location.pane, routes: row.location.routes, anchor: row.id)
    }

    init(route: SettingsRoute) {
        self.init(pane: route.pane, routes: [route])
    }

    static func root(_ pane: SettingsPane) -> SettingsLocation {
        SettingsLocation(pane: pane)
    }

    var isRoot: Bool { routes.isEmpty }

    var root: SettingsLocation { .root(pane) }

    var withoutAnchor: SettingsLocation {
        anchor == nil ? self : SettingsLocation(pane: pane, routes: routes)
    }

    // Never fails on a known pane, so a link to a newer page still opens Settings on an older app.
    init?(urlPathSegments segments: [String]) {
        guard let first = segments.first, let pane = SettingsPane(urlIdentifier: first) else { return nil }
        let landing = SettingsPane.urlAliases[first]?.anchor
        guard segments.count > 1 else {
            self.init(pane: pane, anchor: landing)
            return
        }
        let second = segments[1]
        if pane == .plugins {
            self.init(pane: pane, routes: Self.isPluginIdentifier(second) ? [.plugin(id: second)] : [])
        } else if let page = SettingsPage(urlIdentifier: second, in: pane) {
            self.init(page: page)
        } else {
            self.init(pane: pane, anchor: landing)
        }
    }

    private static func isPluginIdentifier(_ value: String) -> Bool {
        guard !value.isEmpty, value.utf8.count <= 255 else { return false }
        return value.unicodeScalars.allSatisfy { scalar in
            scalar.isASCII && (CharacterSet.alphanumerics.contains(scalar) || scalar == "." || scalar == "-" || scalar == "_")
        }
    }
}
