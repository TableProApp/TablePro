//
//  Turns "you pointed TablePro at the wrong kind of node" into a sentence that says which field
//  to change. Issue #1021 opened on exactly this: a Sentinel port accepts the connection and then
//  refuses every data command, and a cluster node answers MOVED, so both read as bugs rather than
//  as a setting the user has not switched on yet.
//

import Foundation

public enum RedisServerMode: String, Sendable {
    case standalone
    case sentinel
    case cluster
}

public struct RedisServerRelease: Sendable, Equatable {
    public let product: String
    public let version: String?
    // What version checks read: Valkey keeps the Redis release it is compatible with here.
    public let redisVersion: String?

    public init(product: String, version: String?, redisVersion: String?) {
        self.product = product
        self.version = version
        self.redisVersion = redisVersion
    }
}

public enum RedisServerInfo {
    public static func value(_ key: String, in info: String) -> String? {
        for line in info.components(separatedBy: .newlines) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard trimmed.hasPrefix("\(key):") else { continue }
            return String(trimmed.dropFirst(key.count + 1)).trimmingCharacters(in: .whitespaces)
        }
        return nil
    }

    public static func version(from info: String) -> String? { value("redis_version", in: info) }

    // Valkey answers with its own name and version beside the Redis release it is compatible with.
    public static func release(from info: String) -> RedisServerRelease {
        let redisVersion = version(from: info).flatMap { $0.isEmpty ? nil : $0 }
        if value("server_name", in: info) == "valkey",
           let valkeyVersion = value("valkey_version", in: info), !valkeyVersion.isEmpty {
            return RedisServerRelease(product: "Valkey", version: valkeyVersion, redisVersion: redisVersion)
        }
        return RedisServerRelease(product: "Redis", version: redisVersion, redisVersion: redisVersion)
    }

    /// Valkey 8 and later write `server_mode` unless `extended-redis-compatibility` is on, so a
    /// Sentinel port or a cluster node reporting only that line would otherwise pass as Standalone.
    public static func mode(from info: String) -> RedisServerMode? {
        (value("redis_mode", in: info) ?? value("server_mode", in: info)).flatMap(RedisServerMode.init(rawValue:))
    }

    /// `INFO keyspace` reports one `dbN:keys=...` line per non-empty database on this node alone,
    /// so a database missing from the answer holds no keys.
    public static func keyspace(from info: String) -> [Int: Int] {
        var counts: [Int: Int] = [:]
        for line in info.components(separatedBy: .newlines) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard trimmed.hasPrefix("db"), let separator = trimmed.firstIndex(of: ":"),
                  let index = RedisDatabaseIndex.parse(String(trimmed[..<separator])), index >= 0,
                  let keys = keyCount(inStats: trimmed[trimmed.index(after: separator)...]) else { continue }
            counts[index] = keys
        }
        return counts
    }

    private static func keyCount(inStats stats: Substring) -> Int? {
        for pair in stats.split(separator: ",") {
            let parts = pair.split(separator: "=", maxSplits: 1)
            if parts.count == 2, parts[0] == "keys", let count = Int(parts[1]) { return count }
        }
        return nil
    }
}

public enum RedisTopologyDiagnostics {
    public static var notAClusterMessage: String {
        String(
            localized: "This server is not running in cluster mode. Set Connection Mode to Standalone, or point Cluster mode at a node started with cluster-enabled yes."
        )
    }

    static var sentinelThroughTunnelMessage: String {
        String(
            // swiftlint:disable:next line_length
            localized: "A tunnel forwards one address, and the node Sentinel names is on the server's own network, so Sentinel mode cannot run through one. Connect to a data node directly, or turn the tunnel off."
        )
    }

    /// Called once the data connection is open, so the connection itself already succeeded and the
    /// only thing left to check is whether this is the kind of node the mode expects.
    ///
    /// `isTunneled` matters because a tunnel rewrites the connection to Standalone against the
    /// first address in the list, whatever mode the user picked. For Cluster that address is a
    /// data node that serves its own slots, and no mode choice can do better through one forwarded
    /// port; for Sentinel it is a Sentinel, and telling the user to pick Sentinel mode would be
    /// advice they have already followed.
    public static func mismatch(
        expected: RedisConnectionMode,
        actual: RedisServerMode,
        isTunneled: Bool = false
    ) -> String? {
        if isTunneled { return tunneledMismatch(actual: actual) }
        switch (expected, actual) {
        case (.standalone, .cluster):
            return String(
                // swiftlint:disable:next line_length
                localized: "This server is part of a Redis Cluster, so requests for keys it does not own will fail. Set Connection Mode to Cluster and list this address under Cluster Seed Nodes."
            )
        case (.standalone, .sentinel), (.cluster, .sentinel):
            return String(
                // swiftlint:disable:next line_length
                localized: "This is a Redis Sentinel, not a data node, so it only answers SENTINEL commands. Set Connection Mode to Sentinel and list this address under Sentinel Nodes."
            )
        case (.sentinel, .sentinel):
            return String(
                localized: "Sentinel resolved to another Sentinel rather than a data node. Check the primary group name in your sentinel configuration."
            )
        case (.cluster, .standalone):
            return notAClusterMessage
        default:
            return nil
        }
    }

    private static func tunneledMismatch(actual: RedisServerMode) -> String? {
        switch actual {
        case .sentinel:
            return sentinelThroughTunnelMessage
        case .standalone, .cluster:
            return nil
        }
    }
}
