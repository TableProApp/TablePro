import Foundation

// Published ids of tablepro://settings/<id> links, so they never follow a title or rawValue.
extension SettingsPane {
    var urlIdentifier: String {
        switch self {
        case .general: "general"
        case .appearance: "appearance"
        case .notifications: "notifications"
        case .editor: "editor"
        case .data: "data"
        case .keyboard: "keyboard"
        case .connections: "connections"
        case .ai: "ai"
        case .plugins: "plugins"
        case .sync: "sync"
        case .account: "account"
        }
    }

    // Ids earlier builds published for a pane that folded into another or took a new id. A link keeps working forever.
    static let urlAliases: [String: (pane: SettingsPane, anchor: SettingsRowID?)] = [
        "sidebar": (.general, SettingsRow.showConnections.id),
        "profiles": (.connections, SettingsRow.drill(.credentialProfiles).id),
        "mcp": (.ai, SettingsRow.mcpServer.id),
        "license": (.account, nil),
    ]

    init?(urlIdentifier: String) {
        if let pane = Self.allCases.first(where: { $0.urlIdentifier == urlIdentifier }) {
            self = pane
        } else if let alias = Self.urlAliases[urlIdentifier] {
            self = alias.pane
        } else {
            return nil
        }
    }
}
