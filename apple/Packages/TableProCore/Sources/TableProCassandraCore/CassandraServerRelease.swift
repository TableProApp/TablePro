import Foundation

public struct CassandraServerRelease: Equatable, Sendable {
    public let product: String
    public let version: String?
    public let report: String?

    // ScyllaDB keeps its own release in `system.versions` apart from the Cassandra release `system.local` reports,
    // and Cassandra has no such table. A build such as "2026.1.3-0.20260912.abcdef" shows as its release.
    public init(releaseVersion: String?, scyllaVersion: String?) {
        let scylla = scyllaVersion?.trimmingCharacters(in: .whitespaces) ?? ""
        if scylla.isEmpty {
            let release = releaseVersion?.trimmingCharacters(in: .whitespaces) ?? ""
            product = "Cassandra"
            version = release.isEmpty ? nil : release
            report = nil
            return
        }
        let release = String(scylla.prefix { $0 != "-" })
        product = "ScyllaDB"
        version = release.isEmpty ? nil : release
        report = release == scylla ? nil : scylla
    }
}
