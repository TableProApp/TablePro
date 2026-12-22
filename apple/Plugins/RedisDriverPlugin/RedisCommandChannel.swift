//
//  RedisCommandChannel.swift
//  RedisDriverPlugin
//
//  Everything the driver needs from "a way to run Redis commands".
//
//  Every command site in the driver already funnels into executeCommand and executePipeline, so
//  making those two a protocol is what lets Sentinel resolution and Cluster slot routing exist
//  without touching the sixty-odd places that build a command.
//

import Foundation
import TableProPluginKit
import TableProRedisCore

struct RedisKeyspacePage: Sendable {
    let cursor: String
    // A command naming a key that is not UTF-8 as text would name another key, so `keys` leaves it out.
    let keys: [String]
    let keyBytes: [Data]
    // The walk restarted a node because the topology moved under it, so the caller cannot claim it saw every key.
    let isIncomplete: Bool

    init(cursor: String, keys: [String], isIncomplete: Bool, keyBytes: [Data]? = nil) {
        self.cursor = cursor
        self.keys = keys
        self.keyBytes = keyBytes ?? keys.map { Data($0.utf8) }
        self.isIncomplete = isIncomplete
    }

    var isFinished: Bool { cursor == RedisClusterCursor.start }

    var nextCursorNotice: String? {
        guard !isFinished else { return nil }
        return String(format: String(localized: "Next cursor: %@. The scan has not finished."), cursor)
    }
}

struct RedisScanPageOutcome: Equatable, Sendable {
    let keys: [String]
    let isTruncated: Bool
    let statusMessage: String?

    init(page: RedisKeyspacePage, rowLimit: Int) {
        keys = Array(page.keys.prefix(rowLimit))
        isTruncated = page.isIncomplete || page.keys.count > rowLimit
        statusMessage = page.nextCursorNotice
    }
}

protocol RedisCommandChannel: AnyObject, Sendable {
    var isConnected: Bool { get }
    var supportsDatabaseSelection: Bool { get }
    var supportsTransactions: Bool { get }
    /// True when keys live on different nodes by hash slot, so one command over several keys can
    /// be applied on some nodes and refused on others.
    var partitionsKeyspace: Bool { get }
    // The user's MULTI block is open, so the next command the session sends is queued rather than run.
    var holdsOpenBlock: Bool { get }

    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws
    /// Adopts the provisionally opened channel after all required bootstrap probes have consumed
    /// the same absolute deadline. Normal query/session timeouts begin only after this returns.
    func finishConnecting() async throws
    func disconnect()
    func cancelCurrentQuery()

    func serverRelease() -> RedisServerRelease?
    /// The `INFO server` reply the connect read for the version, so the mode check reads it again only from a
    /// channel that did not keep one.
    var connectServerInfo: String? { get }
    func currentDatabase() -> Int
    /// The database the next command runs on: a SELECT queued in an open block has not moved the
    /// session yet, but everything after it in the block runs there.
    func databaseForNextCommand() -> Int
    /// Where the session belongs: the database the user or the app's navigation last selected.
    func homeDatabase() -> Int
    /// Moves the session for one read the app makes, without moving where it belongs.
    func visitDatabase(_ index: Int) async throws
    /// How many numbered databases the server says it has, or nil when it would not say.
    func reportedDatabaseCount() async throws -> Int?
    /// Keys per database, or nil when the server declined to count them.
    func keyCountsByDatabase() async throws -> [Int: Int]?
    /// Both of the above for a listing that wants both, in one round trip where one node answers them.
    func databaseCountAndKeyCounts() async throws -> (reported: Int?, keyCounts: [Int: Int]?)

    func executeCommand(_ args: [Data], scope: RedisCommandScope) async throws -> RedisReply
    func executePipeline(_ commands: [[Data]], scope: RedisCommandScope) async throws -> [RedisReply]
    func selectDatabase(_ index: Int, scope: RedisCommandScope) async throws

    func scanKeyspace(
        cursor: String,
        pattern: String?,
        type: String?,
        count: Int,
        scope: RedisCommandScope
    ) async throws -> RedisKeyspacePage

    /// Confirms the channel still points at a node that accepts writes, re-pointing it if not.
    /// Sentinel needs this because a demoted primary keeps answering `role:master` and keeps
    /// accepting writes for several seconds after the quorum has moved on.
    func verifyStillPrimary() async throws

    /// The one node connection a dedicated driver subscribes on; nil when the channel has none.
    func pubSubConnection() -> RedisPluginConnection?
}

extension RedisCommandChannel {
    func pubSubConnection() -> RedisPluginConnection? { nil }

    func serverVersion() -> String? { serverRelease()?.redisVersion }

    var connectServerInfo: String? { nil }
    var supportsDatabaseSelection: Bool { true }
    var supportsTransactions: Bool { true }
    var partitionsKeyspace: Bool { false }
    var holdsOpenBlock: Bool { false }

    func databaseForNextCommand() -> Int { currentDatabase() }

    func homeDatabase() -> Int { currentDatabase() }

    func visitDatabase(_ index: Int) async throws {
        try await selectDatabase(index, scope: .outsideBlock)
    }

    func connect() async throws {
        try await connect(reportingStage: { _ in })
    }

    func finishConnecting() async throws {}

    func executeCommand(_ args: [Data]) async throws -> RedisReply {
        try await executeCommand(args, scope: .session)
    }

    func executeCommand(_ args: [String], scope: RedisCommandScope = .session) async throws -> RedisReply {
        try await executeCommand(args.map { Data($0.utf8) }, scope: scope)
    }

    func executePipeline(_ commands: [[Data]]) async throws -> [RedisReply] {
        try await executePipeline(commands, scope: .session)
    }

    func executePipeline(_ commands: [[String]], scope: RedisCommandScope = .session) async throws -> [RedisReply] {
        try await executePipeline(commands.map { $0.map { Data($0.utf8) } }, scope: scope)
    }

    func selectDatabase(_ index: Int) async throws {
        try await selectDatabase(index, scope: .session)
    }

    func scanKeyspace(cursor: String, pattern: String?, type: String?, count: Int) async throws -> RedisKeyspacePage {
        try await scanKeyspace(cursor: cursor, pattern: pattern, type: type, count: count, scope: .session)
    }

    func verifyStillPrimary() async throws {}

    /// Runs a command and turns anything that is not its own answer into a thrown error.
    ///
    /// hiredis hands `-READONLY`, `-WRONGTYPE`, `-NOPERM` and the rest back as ordinary replies,
    /// so a caller that ignores the reply reports success for a command the server refused. A
    /// `+QUEUED` is the second such reply: it acknowledges an open `MULTI` block rather than
    /// answering, and reading a value out of it gave the sidebar a key count of zero and the grid
    /// "QUEUED" as a stored value. Every command site goes through here rather than reading the
    /// reply straight.
    @discardableResult
    func run(_ args: [String], scope: RedisCommandScope = .session) async throws -> RedisReply {
        let name = args.first ?? ""
        return try await executeCommand(args, scope: scope).throwIfError(name).throwIfQueued(name)
    }

    @discardableResult
    func run(_ args: [Data], scope: RedisCommandScope = .session) async throws -> RedisReply {
        let name = args.first.flatMap { String(data: $0, encoding: .utf8) } ?? ""
        return try await executeCommand(args, scope: scope).throwIfError(name).throwIfQueued(name)
    }

    /// The health monitor's question. Only a session with no identity fails it, because a
    /// reconnect is what the monitor does with a no. A user's open block holds the probe back
    /// rather than queueing a PING into it, which for a user without `+ping` would abort the block.
    func probeHealth() async throws {
        let reply: RedisReply
        do {
            reply = try await executeCommand(RedisConnectProbe.command, scope: .outsideBlock)
        } catch is RedisHeldBackCommand {
            return
        }
        guard RedisConnectProbe.outcome(errorMessage: reply.errorMessage) == .unauthenticated else { return }
        throw RedisPluginError(
            code: 3,
            message: RedisConnectProbe.unauthenticatedMessage,
            detail: RedisConnectProbe.unauthenticatedHint
        )
    }

    /// The single-node walk. A cluster channel replaces this with one that visits every master.
    func scanKeyspace(
        cursor: String,
        pattern: String?,
        type: String?,
        count: Int,
        scope: RedisCommandScope
    ) async throws -> RedisKeyspacePage {
        var args = ["SCAN", cursor == RedisClusterCursor.start ? "0" : cursor]
        if let pattern { args += ["MATCH", pattern] }
        args += ["COUNT", String(count)]
        if let type { args += ["TYPE", type] }

        let reply = try await executeCommand(args, scope: scope).throwIfError().throwIfQueued("SCAN")
        let page = RedisScanReply.parse(reply)
        return RedisKeyspacePage(
            cursor: page.cursor, keys: page.keys, isIncomplete: false, keyBytes: RedisScanReply.keyBytes(reply)
        )
    }

    /// The keys a scan with this glob and type scope visits, walked to the end and each counted
    /// once: SCAN may return a key twice while the keyspace rehashes, so the pages are
    /// deduplicated rather than tallied. A cluster that lost or replaced a node mid-walk cannot
    /// say it visited every key, so that walk throws rather than report a total as exact.
    func countKeys(pattern: String?, type: String?) async throws -> Int {
        var seen = Set<String>()
        var cursor = RedisClusterCursor.start

        repeat {
            try Task.checkCancellation()
            let page = try await scanKeyspace(
                cursor: cursor, pattern: pattern, type: type, count: 1_000, scope: .outsideBlock
            )
            guard !page.isIncomplete else {
                throw RedisPluginError(
                    code: 0,
                    message: String(localized: "The cluster changed while its keys were being counted. Count again.")
                )
            }
            cursor = page.cursor
            seen.formUnion(page.keys)
        } while cursor != RedisClusterCursor.start

        return seen.count
    }
}

enum RedisScanReply {
    // A SCAN answer is always [cursor, [keys...]]; anything else means the server refused and the caller should
    // already have thrown.
    static func parse(_ reply: RedisReply) -> (cursor: String, keys: [String]) {
        guard case .array(let parts) = reply, parts.count == 2 else { return ("0", []) }
        let cursor: String
        switch parts[0] {
        case .string(let value), .status(let value): cursor = value
        case .data(let value): cursor = RedisWireText.decode(value) ?? "0"
        case .integer(let value): cursor = String(value)
        default: cursor = "0"
        }
        guard case .array(let keyReplies) = parts[1] else { return (cursor, []) }
        let keys = keyReplies.compactMap { item -> String? in
            switch item {
            case .string(let key), .status(let key): return key
            case .data(let value): return RedisWireText.decode(value)
            default: return nil
            }
        }
        return (cursor, keys)
    }

    // Every key `parse` lists, and one that is not UTF-8 too, as its bytes.
    static func keyBytes(_ reply: RedisReply) -> [Data] {
        guard case .array(let parts) = reply, parts.count == 2, case .array(let keyReplies) = parts[1] else { return [] }
        return keyReplies.compactMap { item -> Data? in
            switch item {
            case .string(let key), .status(let key): return Data(key.utf8)
            case .data(let value): return value
            default: return nil
            }
        }
    }
}
