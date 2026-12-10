import Foundation

// The server a connection reached, as a person reads it: "MariaDB" and "11.4.5" from a MySQL-typed connection.
// `PluginDatabaseDriver.serverVersion` stays the raw string the app's version checks parse.
public struct PluginServerIdentity: Sendable, Equatable {
    public enum Kind: String, Sendable {
        case server
        // The engine runs inside TablePro, so the version is the library's: SQLite, a local DuckDB file.
        case library
    }

    // The product the server says it is, which can differ from the connection type.
    public let product: String
    // The release alone, without a leading "v", a build suffix or a distribution tag. Nil when the server did not
    // say, or a service has no version.
    public let version: String?
    // The full string the server reported, when it says more than `version`.
    public let report: String?
    public let kind: Kind

    public init(product: String, version: String? = nil, report: String? = nil, kind: Kind = .server) {
        self.product = product
        self.version = version.flatMap { $0.isEmpty ? nil : $0 }
        self.report = report.flatMap { $0.isEmpty ? nil : $0 }
        self.kind = kind
    }
}
