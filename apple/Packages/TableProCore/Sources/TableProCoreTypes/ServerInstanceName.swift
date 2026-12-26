import Foundation

// `HOST\NAME`, as SQL Server names one of several servers on a host.
public struct ServerInstanceName: Sendable, Equatable {
    private static let defaultPort = 1_433
    // The default instance by its own name. It listens on the default port, and needs no SQL Server Browser.
    private static let defaultInstance = "mssqlserver"

    public let host: String
    public let instance: String?

    public init(_ text: String) {
        let parts = text.split(separator: "\\", maxSplits: 1, omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        instance = parts.count > 1 ? parts[1] : nil
        let named = parts.first ?? ""
        // SQL Server's own names for this machine, which no resolver or certificate knows.
        if named == "." || named.lowercased() == "(local)" {
            host = "localhost"
        } else if instance != nil, named.hasPrefix("["), named.hasSuffix("]") {
            host = String(named.dropFirst().dropLast())
        } else {
            host = named
        }
    }

    // Forms and older builds store the default port for one nobody chose, so that port leaves the instance's own to be
    // looked up. Any other port is the instance's.
    public func instanceToFind(port: Int) -> String? {
        guard port == Self.defaultPort || port == 0, instance?.lowercased() != Self.defaultInstance else { return nil }
        return instance
    }
}
