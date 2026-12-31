import Foundation
import TableProPluginKit

// The default an engine inherits until it maps its own. Oracle overrides `notConnectedError()`.
nonisolated enum CoreEngineError: PluginDriverError {
    case notConnected

    var pluginErrorMessage: String {
        switch self {
        case .notConnected: String(localized: "Not connected to database")
        }
    }
}
