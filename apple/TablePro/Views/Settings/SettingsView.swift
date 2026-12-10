import Foundation

// The rawValue is the stored last-used pane, so it never follows a title.
enum SettingsPane: String, CaseIterable, Sendable {
    case general, appearance, notifications, editor, data, keyboard, connections, ai, plugins, sync, account

    // Earlier builds stored the panes that folded into another one.
    init?(storedValue: String) {
        switch storedValue {
        case "sidebar": self = .general
        case "profiles": self = .connections
        case "mcp": self = .ai
        default: self.init(rawValue: storedValue)
        }
    }

    var title: String {
        switch self {
        case .general: String(localized: "General")
        case .appearance: String(localized: "Appearance")
        case .notifications: String(localized: "Notifications")
        case .editor: String(localized: "Editor")
        case .data: String(localized: "Data")
        case .keyboard: String(localized: "Keyboard")
        case .connections: String(localized: "Connections")
        case .ai: String(localized: "AI")
        case .plugins: String(localized: "Plugins")
        case .sync: String(localized: "Sync")
        case .account: String(localized: "Account")
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .appearance: "circle.lefthalf.filled"
        case .notifications: "bell"
        case .editor: "square.and.pencil"
        case .data: "tablecells"
        case .keyboard: "keyboard"
        case .connections: "cylinder.split.1x2"
        case .ai: "sparkles"
        case .plugins: "puzzlepiece.extension"
        case .sync: "arrow.triangle.2.circlepath"
        case .account: "person.crop.circle"
        }
    }
}
