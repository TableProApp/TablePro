import Foundation
import TableProPluginKit

struct DamengError: Error, PluginDriverError, Sendable {
    let message: String
    // The failure closed the DM8 connection, so the driver reconnects before its next statement.
    let closedConnection: Bool
    let serverCode: Int32
    // A statement that outlived its timeout may still be running on the server, so it is never replayed.
    let isTimeout: Bool

    init(message: String, closedConnection: Bool = false, serverCode: Int32 = 0, isTimeout: Bool = false) {
        self.message = message
        self.closedConnection = closedConnection
        self.serverCode = serverCode
        self.isTimeout = isTimeout
    }

    var pluginErrorMessage: String { message }
}

// A Stop the server honoured leaves the session usable; one it ignored past the grace period cost the connection.
struct DamengStatementCancelled: Error, Sendable {
    let closedConnection: Bool
}
