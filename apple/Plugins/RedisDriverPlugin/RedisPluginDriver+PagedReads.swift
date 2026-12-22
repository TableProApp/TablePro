//
//  RedisPluginDriver+PagedReads.swift
//  RedisDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProRedisCore

struct RedisPieceCollector {
    private(set) var rows: [PluginRow] = []
    private var budget: PluginReadBudget
    private let rowCap: Int?
    private var endsUnread = false

    init(_ bounds: RedisReadBounds) {
        budget = PluginReadBudget(byteLimit: bounds.byteLimit)
        rowCap = bounds.rowCap
    }

    // One past the cap, so the last piece shows whether the collection goes on past it.
    func nextPieceSize(ceiling: Int) -> Int {
        budget.nextPageSize(maximum: rowCap.map { min(ceiling, $0 - rows.count + 1) } ?? ceiling)
    }

    var isFull: Bool {
        budget.isSpent || rowCap.map { rows.count > $0 } ?? false
    }

    var isTruncated: Bool { isFull || endsUnread }

    // False once the rows kept pass the budget or the cap; the row that crosses is kept.
    mutating func keep(_ piece: [PluginRow]) -> Bool {
        for row in piece {
            rows.append(row)
            budget.keep(row)
            if isFull { return false }
        }
        return true
    }

    mutating func markEndUnread() {
        endsUnread = true
    }
}

// Every piece is sent as the user's command: it takes their ticket and reports a session they lost.
extension RedisPluginDriver {
    private static let maxPieceRows = 1_000
    // SCAN names keys only, so a wide COUNT is cheap; the budget sizes the summaries.
    private static let keysScanCount = 1_000

    private enum HashPart {
        case pairs
        case flat
    }

    // The command for a range's leading `count` elements, and whether it is the user's own because `count` covers it.
    private typealias LeadingRun = (_ count: Int) -> (args: [Data], isUsers: Bool)

    // What a sorted-set range takes after its bounds besides LIMIT, which an index range does not take.
    private static let sortedSetRanges: [String: (byIndex: Bool, options: Set<String>)] = [
        "ZREVRANGE": (true, ["WITHSCORES"]),
        "ZRANGEBYSCORE": (false, ["WITHSCORES"]),
        "ZREVRANGEBYSCORE": (false, ["WITHSCORES"]),
        "ZRANGEBYLEX": (false, []),
        "ZREVRANGEBYLEX": (false, []),
    ]

    // Nil reads the command whole: it has no paged form, or the user's open block would queue every piece.
    func readInPieces(
        _ operation: RedisOperation,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel,
        startTime: Date
    ) async throws -> PluginQueryResult? {
        guard !conn.holdsOpenBlock else { return nil }
        switch operation {
        case .lrange(let key, let start, let stop):
            guard RedisRangePieces.hasLeadingRuns(start: start, stop: stop) else { return nil }
            return try await readLeadingRuns(
                name: "LRANGE", within: bounds, connection: conn, startTime: startTime,
                command: { count in
                    let last = RedisRangePieces.leadingStop(start: start, stop: stop, count: count)
                    return (["LRANGE", key, String(start), String(last ?? stop)].asRedisArguments, last == nil)
                },
                grid: { RedisReplyGrid.list($0, startOffset: start) }
            )

        case .zrange(let key, let start, let stop, let flags):
            let withScores = flags.contains("WITHSCORES")
            guard let command = Self.sortedSetRuns(
                head: ["ZRANGE", key, start, stop].asRedisArguments,
                options: flags.asRedisArguments,
                byIndex: !flags.contains("BYSCORE") && !flags.contains("BYLEX"),
                allowed: ["BYSCORE", "BYLEX", "REV", "WITHSCORES"]
            ) else { return nil }
            return try await readLeadingRuns(
                name: "ZRANGE", within: bounds, connection: conn, startTime: startTime,
                command: command, grid: { RedisReplyGrid.sortedSet($0, withScores: withScores) }
            )

        case .xrange(let key, let start, let end, let count):
            let collector = try await readStreamRange(
                key: key, start: start, end: end, count: count, within: bounds, connection: conn
            )
            return collector.map { result($0, shapedAs: RedisReplyGrid.stream(.null), startTime: startTime) }

        case .hgetall(let key):
            return try await readHash(Data(key.utf8), part: .pairs, name: "HGETALL", within: bounds, connection: conn)
                .map { result($0, shapedAs: RedisReplyGrid.hash(.null), startTime: startTime) }

        case .smembers(let key):
            let collector = try await readByCursor(
                "SSCAN", key: Data(key.utf8), name: "SMEMBERS", entryWidth: 1,
                rows: { RedisReplyGrid.set(.array($0)).rows }, within: bounds, connection: conn
            )
            return collector.map { result($0, shapedAs: RedisReplyGrid.set(.null), startTime: startTime) }

        case .keys(let pattern):
            return try await readKeysByScan(pattern: pattern, within: bounds, connection: conn, startTime: startTime)

        case .command(let args):
            return try await readCommandInPieces(args, within: bounds, connection: conn, startTime: startTime)

        default:
            return nil
        }
    }

    private func readCommandInPieces(
        _ args: [RedisArgument],
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel,
        startTime: Date
    ) async throws -> PluginQueryResult? {
        guard let name = args.first?.text else { return nil }
        if let range = Self.sortedSetRanges[name.uppercased()] {
            guard args.count >= 4, let command = Self.sortedSetRuns(
                head: args.prefix(4).map(\.bytes),
                options: args.dropFirst(4).map(\.bytes),
                byIndex: range.byIndex,
                allowed: range.options
            ) else { return nil }
            let withScores = args.dropFirst(4).contains { $0.text.uppercased() == "WITHSCORES" }
            // The generic grid lists a member and its score as two rows.
            return try await readLeadingRuns(
                name: name, rowsPerElement: withScores ? 2 : 1, within: bounds, connection: conn, startTime: startTime,
                command: command, grid: RedisReplyGrid.generic
            )
        }
        let shape = RedisReplyGrid.generic(.array([]))
        let collector: RedisPieceCollector?
        switch name.uppercased() {
        // A key that is not UTF-8 parses as a plain command, whose reply shows as one column.
        case "HGETALL" where args.count == 2:
            collector = try await readHash(args[1].bytes, part: .flat, name: name, within: bounds, connection: conn)
        case "SMEMBERS" where args.count == 2:
            collector = try await readByCursor(
                "SSCAN", key: args[1].bytes, name: name, entryWidth: 1,
                rows: { RedisReplyGrid.generic(.array($0)).rows }, within: bounds, connection: conn
            )
        // NOVALUES (Redis 7.4) leaves the values on the server; an older server refuses it and HKEYS runs as typed.
        case "HKEYS" where args.count == 2:
            collector = try await readByCursor(
                "HSCAN", key: args[1].bytes, options: ["NOVALUES"], name: name, entryWidth: 1,
                rows: { RedisReplyGrid.generic(.array($0)).rows }, within: bounds, connection: conn
            )
        default:
            return nil
        }
        return collector.map { result($0, shapedAs: shape, startTime: startTime) }
    }

    // MARK: - Ranges

    // Every run starts again from the range's first element, so a write between runs cannot repeat or skip one, and
    // only the last run is kept. Nil when the server refuses a first run that is not the user's own command.
    private func readLeadingRuns(
        name: String,
        rowsPerElement: Int = 1,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel,
        startTime: Date,
        command: LeadingRun,
        grid: (RedisReply) -> RedisReplyGrid
    ) async throws -> PluginQueryResult? {
        var refused = false
        var isFirst = true
        var whole: PluginQueryResult?
        let kept = try await PluginBoundedStream.collectRerunning(rowCap: bounds.rowCap, byteLimit: bounds.byteLimit) { limit in
            // The user's own command already named their whole range, so a longer run would read the same elements.
            if let whole { return whole }
            let elements = limit / rowsPerElement + (limit % rowsPerElement == 0 ? 0 : 1)
            let (args, isUsers) = command(elements)
            let answer = try await sendPiece(args, name: name, isFirst: isFirst && !isUsers, connection: conn)
            isFirst = false
            guard let reply = answer else {
                refused = true
                return .empty
            }
            let run = grid(reply).queryResult(startTime: startTime)
            if isUsers { whole = run }
            return run
        }
        return refused ? nil : kept
    }

    // A run is the user's range cut to its length: an index range by its stop, a score or lex range by a LIMIT from the
    // user's offset. Nil sends the range whole.
    private static func sortedSetRuns(
        head: [Data],
        options: [Data],
        byIndex: Bool,
        allowed: Set<String>
    ) -> LeadingRun? {
        guard head.count == 4, let parsed = rangeOptions(options, allowed: allowed) else { return nil }
        let users = head + options
        if byIndex {
            guard parsed.limit == nil, let start = canonicalInteger(head[2]), let stop = canonicalInteger(head[3]),
                  RedisRangePieces.hasLeadingRuns(start: start, stop: stop)
            else { return nil }
            return { count in
                guard let last = RedisRangePieces.leadingStop(start: start, stop: stop, count: count) else {
                    return (users, true)
                }
                return ([head[0], head[1], head[2], String(last).redisArgument] + parsed.others, false)
            }
        }
        // No LIMIT reads from the first element, and a negative count reads to the last.
        let offset = parsed.limit?.offset ?? 0
        let total = parsed.limit.flatMap { $0.count < 0 ? nil : $0.count }
        guard offset >= 0, total != 0 else { return nil }
        return { count in
            if let total, count >= total { return (users, true) }
            return (head + parsed.others + ["LIMIT", String(offset), String(count)].asRedisArguments, false)
        }
    }

    // The options after a range's bounds with LIMIT taken out. Nil when one is not in `allowed`, or LIMIT comes twice or
    // without two integers.
    private static func rangeOptions(
        _ words: [Data],
        allowed: Set<String>
    ) -> (others: [Data], limit: (offset: Int, count: Int)?)? {
        var others: [Data] = []
        var limit: (offset: Int, count: Int)?
        var index = 0
        while index < words.count {
            guard RedisArgument(words[index]).text.uppercased() == "LIMIT" else {
                guard allowed.contains(RedisArgument(words[index]).text.uppercased()) else { return nil }
                others.append(words[index])
                index += 1
                continue
            }
            guard limit == nil, index + 2 < words.count,
                  let offset = canonicalInteger(words[index + 1]), let count = canonicalInteger(words[index + 2])
            else { return nil }
            limit = (offset, count)
            index += 3
        }
        return (others, limit)
    }

    // Redis refuses an integer spelled "+5" or "07", which Int reads, so a run never sends one the user's command fails on.
    private static func canonicalInteger(_ word: Data) -> Int? {
        let text = RedisArgument(word).text
        return Int(text).flatMap { String($0) == text ? $0 : nil }
    }

    // MARK: - Streams

    private func readStreamRange(
        key: String,
        start: String,
        end: String,
        count: Int?,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        if let count, count <= 0 { return nil }
        var collector = RedisPieceCollector(bounds)
        var from = start
        var remaining = count
        var isFirst = true
        while remaining != 0 {
            try Task.checkCancellation()
            let size = min(collector.nextPieceSize(ceiling: Self.maxPieceRows), remaining ?? Int.max)
            let args = ["XRANGE", key, from, end, "COUNT", String(size)]
            guard let reply = try await sendPiece(args.asRedisArguments, name: "XRANGE", isFirst: isFirst, connection: conn)
            else { return nil }
            isFirst = false
            let entries = reply.arrayValue ?? []
            let wantsMore = collector.keep(RedisReplyGrid.stream(reply).rows)
            guard wantsMore, entries.count == size else { break }
            remaining = remaining.map { $0 - entries.count }
            guard remaining != 0 else { break }
            guard let lastID = entries.last?.arrayValue?.first?.stringValue,
                  let after = RedisRangePieces.streamID(after: lastID)
            else {
                collector.markEndUnread()
                break
            }
            from = after
        }
        return collector
    }

    // MARK: - Cursors

    private func readHash(
        _ key: Data,
        part: HashPart,
        name: String,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        try await readByCursor("HSCAN", key: key, name: name, entryWidth: 2, rows: { entries in
            switch part {
            case .pairs:
                return RedisReplyGrid.hash(.array(entries)).rows
            case .flat:
                return RedisReplyGrid.generic(.array(entries)).rows
            }
        }, within: bounds, connection: conn)
    }

    // HSCAN and SSCAN may return an element twice while the collection rehashes, so each is kept once, the first time.
    private func readByCursor(
        _ command: String,
        key: Data,
        options: [String] = [],
        name: String,
        entryWidth: Int,
        rows: ([RedisReply]) -> [PluginRow],
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        var collector = RedisPieceCollector(bounds)
        var seen = Set<Data>()
        var cursor = RedisClusterCursor.start
        var isFirst = true
        repeat {
            try Task.checkCancellation()
            let count = collector.nextPieceSize(ceiling: Self.maxPieceRows)
            let args = [command.redisArgument, key] + ([cursor, "COUNT", String(count)] + options).asRedisArguments
            guard let reply = try await sendPiece(args, name: name, isFirst: isFirst, connection: conn) else { return nil }
            isFirst = false
            cursor = Self.scanCursor(of: reply)
            let items = scanElements(from: reply)
            var fresh: [RedisReply] = []
            for first in stride(from: 0, to: items.count - entryWidth + 1, by: entryWidth)
            where seen.insert(Self.identity(of: items[first])).inserted {
                fresh += items[first ..< first + entryWidth]
            }
            guard collector.keep(rows(fresh)) else { break }
        } while cursor != RedisClusterCursor.start
        return collector
    }

    private static func scanCursor(of reply: RedisReply) -> String {
        guard case .array(let parts) = reply, parts.count == 2 else { return RedisClusterCursor.start }
        return parts[0].stringValue ?? parts[0].intValue.map(String.init) ?? RedisClusterCursor.start
    }

    private static func identity(of element: RedisReply) -> Data {
        if case .data(let bytes) = element { return bytes }
        return Data(element.displayText.utf8)
    }

    // MARK: - Keys

    // KEYS names every match in one reply; SCAN walks them a page at a time and may name a key twice.
    private func readKeysByScan(
        pattern: String,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel,
        startTime: Date
    ) async throws -> PluginQueryResult? {
        let cap = bounds.rowCap ?? PluginRowLimits.emergencyMax
        var budget = PluginReadBudget(byteLimit: bounds.byteLimit)
        var rows: [PluginRow] = []
        // Keys are byte strings, and String equality would merge a composed and a decomposed spelling.
        var seen = Set<Data>()
        var cursor = RedisClusterCursor.start
        var isFirst = true
        var isCut = false
        // A cluster walk that restarted a node cannot claim it named every key.
        var missedKeys = false
        repeat {
            try Task.checkCancellation()
            let page: RedisKeyspacePage
            do {
                page = try await conn.scanKeyspace(cursor: cursor, pattern: pattern, type: nil, count: Self.keysScanCount)
            } catch let refused as RedisPluginError where isFirst && refused.code == 0 {
                // The server's answer, not a lost connection: KEYS may be allowed where SCAN is not.
                return nil
            }
            isFirst = false
            cursor = page.cursor
            missedKeys = missedKeys || page.isIncomplete
            // A key that is not UTF-8 shows as the whole KEYS reply shows it.
            let fresh = page.keyBytes.filter { seen.insert($0).inserted }.map { RedisReply.data($0).displayText }
            let room = cap - rows.count
            isCut = fresh.count > room
            if try await keepKeySummaries(of: fresh.prefix(room), into: &rows, budget: &budget, connection: conn) {
                isCut = true
            }
        } while !isCut && cursor != RedisClusterCursor.start

        return PluginQueryResult(
            columns: Self.keyBrowseColumns,
            columnTypeNames: Self.keyBrowseColumnTypeNames,
            rows: rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: isCut || missedKeys
        )
    }

    // MARK: - Pieces

    // A first piece the server refuses gives nil, so the user's own command runs and answers for itself.
    private func sendPiece(
        _ args: [Data],
        name: String,
        isFirst: Bool,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisReply? {
        let reply = try await conn.executeCommand(args, scope: .session)
        if isFirst, reply.isError { return nil }
        return try reply.throwIfError(name).throwIfQueued(name)
    }

    private func result(
        _ collector: RedisPieceCollector,
        shapedAs shape: RedisReplyGrid,
        startTime: Date
    ) -> PluginQueryResult {
        PluginQueryResult(
            columns: shape.columns,
            columnTypeNames: shape.columnTypeNames,
            rows: collector.rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(startTime),
            isTruncated: collector.isTruncated
        )
    }
}
