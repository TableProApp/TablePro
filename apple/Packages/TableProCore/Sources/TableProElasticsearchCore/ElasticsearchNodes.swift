import Foundation

// The app compiles this file too, so its review knows whether the driver reaches every node over TLS.
public struct ElasticsearchNode: Equatable, Sendable {
    public let baseURL: URL
    public let name: String

    public var usesTLS: Bool { baseURL.scheme == "https" }
}

public enum ElasticsearchNodes {
    public static let hostsField = "esHosts"
    public static let defaultPort = 9_200

    public static func nodes(hostList: String?, host: String, port: Int, useTLS: Bool) -> [ElasticsearchNode] {
        let listed = (hostList ?? "")
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        guard listed.isEmpty else {
            return listed.compactMap { node(from: $0, defaultPort: defaultPort, useTLS: useTLS) }
        }
        let fallback = node(
            from: host.isEmpty ? "localhost" : host,
            defaultPort: port > 0 ? port : defaultPort,
            useTLS: useTLS
        )
        return fallback.map { [$0] } ?? []
    }

    // The connection form's host-list grammar. An app that predates the plugin stores the rows as typed, so a pasted URL
    // reaches this parser too, and its `https://` always means TLS.
    public static func node(from entry: String, defaultPort: Int, useTLS: Bool) -> ElasticsearchNode? {
        var rest = Substring(entry.trimmingCharacters(in: .whitespaces))
        var port = defaultPort
        var tls = useTLS
        if let schemeEnd = rest.range(of: "://") {
            switch rest[..<schemeEnd.lowerBound].lowercased() {
            case "https":
                tls = true
                port = 443
            case "http":
                port = 80
            default:
                return nil
            }
            rest = rest[schemeEnd.upperBound...]
        }
        if rest.hasSuffix("/") {
            rest = rest.dropLast()
        }
        guard !rest.contains("/"), !rest.contains("@") else { return nil }
        var host = rest
        if rest.hasPrefix("[") {
            guard let closing = rest.firstIndex(of: "]") else { return nil }
            host = rest[rest.index(after: rest.startIndex) ..< closing]
            let tail = rest[rest.index(after: closing)...]
            if !tail.isEmpty {
                guard tail.hasPrefix(":"), let explicit = Int(tail.dropFirst()) else { return nil }
                port = explicit
            }
        } else if let lastColon = rest.lastIndex(of: ":"), !rest[..<lastColon].contains(":") {
            host = rest[..<lastColon]
            guard let explicit = Int(rest[rest.index(after: lastColon)...]) else { return nil }
            port = explicit
        }
        guard !host.isEmpty, (1 ... 65_535).contains(port) else { return nil }
        let name = host.contains(":") ? "[\(host)]:\(port)" : "\(host):\(port)"
        guard let url = URL(string: "\(tls ? "https" : "http")://\(name)") else { return nil }
        return ElasticsearchNode(baseURL: url, name: name)
    }
}
