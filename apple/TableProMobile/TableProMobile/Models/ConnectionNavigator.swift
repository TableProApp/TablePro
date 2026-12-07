import Foundation
import TableProModels

nonisolated enum ConnectionNavigator: String, CaseIterable, Sendable {
    case objects
    case queries
    case history
}

nonisolated enum ConnectionDetail: Hashable, Sendable {
    case table(TableInfo)
    case queryEditor
}

// What the connection showed last, stored under `lastTab.<id>`. Before the split view that key held a tab: tables,
// query, history or info.
nonisolated struct ConnectionPlace: Equatable, Sendable {
    let navigator: ConnectionNavigator
    let opensQueryEditor: Bool

    private static let queryEditorSuffix = ":queryEditor"

    init(navigator: ConnectionNavigator, opensQueryEditor: Bool) {
        self.navigator = navigator
        self.opensQueryEditor = opensQueryEditor
    }

    init?(stored: String?) {
        guard let stored else { return nil }
        switch stored {
        case "tables", "info":
            self.init(navigator: .objects, opensQueryEditor: false)
            return
        case "query":
            self.init(navigator: .queries, opensQueryEditor: true)
            return
        default:
            break
        }
        let opensQueryEditor = stored.hasSuffix(Self.queryEditorSuffix)
        let name = opensQueryEditor ? String(stored.dropLast(Self.queryEditorSuffix.count)) : stored
        guard let navigator = ConnectionNavigator(rawValue: name) else { return nil }
        self.init(navigator: navigator, opensQueryEditor: opensQueryEditor)
    }

    var storedValue: String {
        opensQueryEditor ? navigator.rawValue + Self.queryEditorSuffix : navigator.rawValue
    }
}
