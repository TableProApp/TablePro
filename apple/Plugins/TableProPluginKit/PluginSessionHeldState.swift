import Foundation

/// What the driver's session holds that the host cannot read from the statements' text, such as rows a statement
/// wrote into a temporary table it reached through the catalog. A host that replaces the driver's session reports
/// these as lost.
public struct PluginSessionHeldState: OptionSet, Sendable, Hashable {
    public let rawValue: Int

    public init(rawValue: Int) {
        self.rawValue = rawValue
    }

    /// Rows of a global temporary table that last for the session.
    public static let temporaryTableRows = PluginSessionHeldState(rawValue: 1 << 0)
}

public extension PluginDatabaseDriver {
    var sessionHeldState: PluginSessionHeldState { [] }

    func startupCommandsFinished() {}
}
