import Foundation

public struct Neo4jServerRelease: Equatable, Sendable {
    public let product: String
    public let version: String?
    public let report: String?

    // The Bolt `server` agent: "Neo4j/5.20.0", "Neo4j/5.27-aura" on Aura. Memgraph answers
    // "Neo4j/v5.11.0 compatible graph database server - Memgraph", which names the Bolt release it speaks, not its own.
    public init(agent: String?) {
        let agent = agent?.trimmingCharacters(in: .whitespaces) ?? ""
        report = agent.isEmpty ? nil : agent
        if agent.range(of: "memgraph", options: .caseInsensitive) != nil {
            product = "Memgraph"
            version = nil
            return
        }
        product = "Neo4j"
        let parts = agent.split(separator: "/", maxSplits: 1)
        guard parts.count == 2, parts[0].caseInsensitiveCompare("Neo4j") == .orderedSame else {
            version = nil
            return
        }
        var release = parts[1].prefix { !$0.isWhitespace }
        if release.first == "v" || release.first == "V" { release = release.dropFirst() }
        let number = release.prefix { $0 != "-" }
        version = number.isEmpty ? nil : String(number)
    }
}
