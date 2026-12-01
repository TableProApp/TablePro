import Foundation
import Testing

@testable import TableProRedisCore

struct RedisConnectionModeTests {
    @Test("An unset mode is standalone, so an existing connection keeps working")
    func defaultsToStandalone() {
        #expect(RedisConnectionMode.resolve(additionalFields: [:]) == .standalone)
        #expect(RedisConnectionMode.resolve(additionalFields: ["redisMode": ""]) == .standalone)
    }

    @Test("Each mode round-trips through its stored value")
    func parsesEachMode() {
        #expect(RedisConnectionMode.resolve(additionalFields: ["redisMode": "sentinel"]) == .sentinel)
        #expect(RedisConnectionMode.resolve(additionalFields: ["redisMode": "cluster"]) == .cluster)
        #expect(RedisConnectionMode.resolve(additionalFields: ["redisMode": "standalone"]) == .standalone)
    }

    @Test("An unrecognised value falls back to standalone rather than failing to connect")
    func unknownFallsBack() {
        #expect(RedisConnectionMode.resolve(additionalFields: ["redisMode": "galaxy"]) == .standalone)
    }

    @Test("Only standalone uses the plain Host and Port fields")
    func hostListUsage() {
        #expect(!RedisConnectionMode.standalone.usesHostList)
        #expect(RedisConnectionMode.sentinel.usesHostList)
        #expect(RedisConnectionMode.cluster.usesHostList)
    }
}

struct RedisHostListParserTests {
    @Test("A comma-separated list becomes one address per entry")
    func parsesList() {
        let parsed = RedisHostListParser.parse("10.0.0.1:26379, 10.0.0.2:26379", defaultPort: 26_379)
        #expect(parsed == [
            RedisNodeAddress(host: "10.0.0.1", port: 26_379),
            RedisNodeAddress(host: "10.0.0.2", port: 26_379),
        ])
    }

    @Test("An entry with no port takes the field's default")
    func appliesDefaultPort() {
        #expect(RedisHostListParser.parse("redis.internal", defaultPort: 26_379)
            == [RedisNodeAddress(host: "redis.internal", port: 26_379)])
    }

    @Test("A bracketed IPv6 literal keeps its address and reads its port")
    func parsesBracketedIPv6() {
        #expect(RedisHostListParser.parse("[fe80::1]:6380", defaultPort: 6_379)
            == [RedisNodeAddress(host: "fe80::1", port: 6_380)])
    }

    @Test("A bracketed IPv6 literal with no port takes the default")
    func parsesBracketedIPv6WithoutPort() {
        #expect(RedisHostListParser.parse("[::1]", defaultPort: 6_379)
            == [RedisNodeAddress(host: "::1", port: 6_379)])
    }

    @Test("A bare IPv6 literal is not mistaken for host:port")
    func parsesBareIPv6() {
        #expect(RedisHostListParser.parse("fe80::1", defaultPort: 6_379)
            == [RedisNodeAddress(host: "fe80::1", port: 6_379)])
    }

    @Test("Blank entries are skipped rather than becoming empty hosts")
    func skipsBlanks() {
        #expect(RedisHostListParser.parse("10.0.0.1:26379,,  ,", defaultPort: 26_379).count == 1)
    }

    @Test("An out-of-range port is rejected")
    func rejectsBadPort() {
        #expect(RedisHostListParser.parse("10.0.0.1:70000", defaultPort: 26_379).isEmpty)
        #expect(RedisHostListParser.parse("10.0.0.1:0", defaultPort: 26_379).isEmpty)
    }

    @Test("An empty list yields no addresses")
    func emptyYieldsNothing() {
        #expect(RedisHostListParser.parse("", defaultPort: 26_379).isEmpty)
    }
}

struct RedisServerInfoTests {
    private let clusterInfo = "# Server\r\nredis_version:8.10.1\r\nredis_mode:cluster\r\n"
    private let sentinelInfo = "# Server\r\nredis_version:8.10.1\r\nredis_mode:sentinel\r\n"

    @Test("Reads the version")
    func readsVersion() {
        #expect(RedisServerInfo.version(from: clusterInfo) == "8.10.1")
    }

    @Test("Redis names itself by its redis_version")
    func redisRelease() {
        #expect(RedisServerInfo.release(from: clusterInfo)
            == RedisServerRelease(product: "Redis", version: "8.10.1", redisVersion: "8.10.1"))
    }

    @Test("Valkey names itself by valkey_version and keeps the Redis release it is compatible with for the checks")
    func valkeyRelease() {
        let info = "# Server\r\nredis_version:7.2.4\r\nserver_name:valkey\r\nvalkey_version:8.1.0\r\nredis_mode:standalone\r\n"
        #expect(RedisServerInfo.release(from: info)
            == RedisServerRelease(product: "Valkey", version: "8.1.0", redisVersion: "7.2.4"))
    }

    @Test("Without both Valkey lines the server is taken for Redis")
    func partialValkeyLinesReadAsRedis() {
        let nameOnly = "# Server\r\nredis_version:7.2.4\r\nserver_name:valkey\r\n"
        let versionOnly = "# Server\r\nredis_version:7.2.4\r\nvalkey_version:8.1.0\r\n"
        let redis = RedisServerRelease(product: "Redis", version: "7.2.4", redisVersion: "7.2.4")
        #expect(RedisServerInfo.release(from: nameOnly) == redis)
        #expect(RedisServerInfo.release(from: versionOnly) == redis)
        #expect(RedisServerInfo.release(from: "# Server\r\n")
            == RedisServerRelease(product: "Redis", version: nil, redisVersion: nil))
    }

    @Test("Reads the server mode, which is how a mode mismatch is spotted")
    func readsMode() {
        #expect(RedisServerInfo.mode(from: clusterInfo) == .cluster)
        #expect(RedisServerInfo.mode(from: sentinelInfo) == .sentinel)
        #expect(RedisServerInfo.mode(from: "redis_mode:standalone") == .standalone)
    }

    /// Valkey 8 and later name the line `server_mode` unless `extended-redis-compatibility` is on.
    @Test("Reads Valkey's server_mode when redis_mode is absent")
    func readsValkeyServerMode() {
        #expect(RedisServerInfo.mode(from: "# Server\r\nserver_mode:sentinel\r\n") == .sentinel)
        #expect(RedisServerInfo.mode(from: "# Server\r\nserver_mode:cluster\r\n") == .cluster)
        #expect(RedisServerInfo.mode(from: "# Server\r\nserver_mode:standalone\r\n") == .standalone)
    }

    @Test("redis_mode wins when a server reports both")
    func redisModeWinsOverServerMode() {
        let info = "# Server\r\nredis_mode:cluster\r\nserver_mode:standalone\r\n"
        #expect(RedisServerInfo.mode(from: info) == .cluster)
    }

    @Test("A field is read by its whole name, not by a longer one it begins")
    func readsAFieldByItsWholeName() {
        let info = "# Memory\r\nused_memory_human:1.70M\r\nused_memory:1778512\r\n"
        #expect(RedisServerInfo.value("used_memory", in: info) == "1778512")
        #expect(RedisServerInfo.value("used_memory_human", in: info) == "1.70M")
        #expect(RedisServerInfo.value("used_memory_peak", in: info) == nil)
    }

    @Test("An absent key is absent, not a wrong answer")
    func missingKeyIsNil() {
        #expect(RedisServerInfo.mode(from: "# Server\r\n") == nil)
        #expect(RedisServerInfo.version(from: "") == nil)
    }

    @Test("Reads every database's key count out of INFO keyspace")
    func readsKeyspace() {
        let info = "# Keyspace\r\ndb0:keys=100,expires=0,avg_ttl=0\r\ndb3:keys=7,expires=1\r\ndb20:keys=1\r\n"
        #expect(RedisServerInfo.keyspace(from: info) == [0: 100, 3: 7, 20: 1])
    }

    @Test("An empty keyspace section names no database")
    func emptyKeyspace() {
        #expect(RedisServerInfo.keyspace(from: "# Keyspace\r\n").isEmpty)
        #expect(RedisServerInfo.keyspace(from: "").isEmpty)
    }

    @Test("A line that is not a database, or has no key count, is skipped")
    func skipsMalformedKeyspaceLines() {
        let info = "# Keyspace\r\ndbx:keys=1\r\ndb-1:keys=4\r\ndb2:expires=1\r\nfoo:keys=9\r\ndb5:keys=2\r\n"
        #expect(RedisServerInfo.keyspace(from: info) == [5: 2])
    }
}

struct RedisTopologyDiagnosticsTests {
    @Test("Standalone pointed at a cluster member says to switch to Cluster")
    func standaloneAtCluster() throws {
        let message = try #require(RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .cluster))
        #expect(message.contains("Cluster"))
    }

    @Test("A data mode pointed at a Sentinel says to switch to Sentinel")
    func dataModeAtSentinel() throws {
        #expect(RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .sentinel) != nil)
        let message = try #require(RedisTopologyDiagnostics.mismatch(expected: .cluster, actual: .sentinel))
        #expect(message.contains("Sentinel"))
    }

    @Test("Cluster pointed at a standalone server says so")
    func clusterAtStandalone() throws {
        let message = try #require(RedisTopologyDiagnostics.mismatch(expected: .cluster, actual: .standalone))
        #expect(message.contains("cluster mode"))
    }

    /// A tunnel forwards one address and rewrites the mode to Standalone, so a Sentinel connection
    /// lands on a Sentinel. Telling the user to choose Sentinel mode would repeat what they did.
    @Test("Sentinel through a tunnel explains the tunnel, not the mode")
    func sentinelThroughTunnel() throws {
        let message = try #require(
            RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .sentinel, isTunneled: true)
        )
        #expect(message == RedisTopologyDiagnostics.sentinelThroughTunnelMessage)
        #expect(!message.contains("Set Connection Mode to Sentinel"))
    }

    @Test("A cluster seed through a tunnel is left alone, because it is a data node")
    func clusterThroughTunnelIsFine() {
        #expect(RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .cluster, isTunneled: true) == nil)
    }

    @Test("A standalone server through a tunnel is left alone")
    func standaloneThroughTunnelIsFine() {
        #expect(RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .standalone, isTunneled: true) == nil)
    }

    @Test("A matching mode reports nothing")
    func matchingModesAreSilent() {
        #expect(RedisTopologyDiagnostics.mismatch(expected: .standalone, actual: .standalone) == nil)
        #expect(RedisTopologyDiagnostics.mismatch(expected: .cluster, actual: .cluster) == nil)
    }

    @Test("Sentinel resolving to a standalone node is the expected outcome, not a mismatch")
    func sentinelResolvingToDataNodeIsFine() {
        #expect(RedisTopologyDiagnostics.mismatch(expected: .sentinel, actual: .standalone) == nil)
    }
}
