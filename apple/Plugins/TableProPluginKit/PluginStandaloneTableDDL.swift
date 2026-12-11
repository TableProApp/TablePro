import Foundation

public struct PluginStandaloneTableDDL: Sendable, Equatable {
    public let before: [String]
    public let after: [String]

    public init(before: [String] = [], after: [String] = []) {
        self.before = before
        self.after = after
    }
}
