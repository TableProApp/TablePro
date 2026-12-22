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
        case fields
        case values
    }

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
            let collector = try await readIndexRange(
                start: start, stop: stop, name: "LRANGE", lengthCommand: ["LLEN", key],
                piece: { ["LRANGE", key, String($0), String($1)] },
                elementsPerRow: 1,
                rows: { reply, firstIndex in RedisReplyGrid.list(reply, startOffset: firstIndex).rows },
                within: bounds, connection: conn
            )
            return collector.map { result($0, shapedAs: RedisReplyGrid.list(.null, startOffset: 0), startTime: startTime) }

        case .zrange(let key, let start, let stop, let flags):
            let withScores = flags.contains("WITHSCORES")
            let collector = try await readSortedSetRange(
                key: key, start: start, stop: stop, flags: flags, withScores: withScores,
                within: bounds, connection: conn
            )
            let shape = RedisReplyGrid.sortedSet(.null, withScores: withScores)
            return collector.map { result($0, shapedAs: shape, startTime: startTime) }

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
        case "HKEYS" where args.count == 2:
            collector = try await readHash(args[1].bytes, part: .fields, name: name, within: bounds, connection: conn)
        case "HVALS" where args.count == 2:
            collector = try await readHash(args[1].bytes, part: .values, name: name, within: bounds, connection: conn)
        case "MGET" where args.count > 1:
            collector = try await readValues(of: args.dropFirst(), name: name, within: bounds, connection: conn)
        default:
            return nil
        }
        return collector.map { result($0, shapedAs: shape, startTime: startTime) }
    }

    // MARK: - Index ranges

    // Negative indices are made absolute with the length first, so a short piece marks the end.
    private func readIndexRange(
        start: Int,
        stop: Int,
        name: String,
        lengthCommand: [String],
        piece: (_ first: Int, _ last: Int) -> [String],
        elementsPerRow: Int,
        rows: (_ reply: RedisReply, _ firstIndex: Int) -> [PluginRow],
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        let positions: ClosedRange<Int>
        if start >= 0, stop >= 0 {
            guard start <= stop else { return nil }
            positions = start ... stop
        } else {
            let reply = try await sendPiece(lengthCommand.asRedisArguments, name: name, isFirst: true, connection: conn)
            guard let length = reply?.intValue,
                  let covered = RedisRangePieces.positions(start: start, stop: stop, length: length)
            else { return nil }
            positions = covered
        }

        var collector = RedisPieceCollector(bounds)
        var next = positions.lowerBound
        var isFirst = true
        while true {
            try Task.checkCancellation()
            let size = collector.nextPieceSize(ceiling: Self.maxPieceRows)
            let (end, overflowed) = next.addingReportingOverflow(size - 1)
            let last = overflowed ? positions.upperBound : min(end, positions.upperBound)
            guard let reply = try await sendPiece(
                piece(next, last).asRedisArguments, name: name, isFirst: isFirst, connection: conn
            ) else { return nil }
            isFirst = false
            let elements = (reply.arrayValue?.count ?? 0) / elementsPerRow
            let firstIndex = start + (next - positions.lowerBound)
            let wantsMore = collector.keep(rows(reply, firstIndex))
            guard wantsMore, elements == last - next + 1, last < positions.upperBound else { break }
            next = last + 1
        }
        return collector
    }

    private func readSortedSetRange(
        key: String,
        start: String,
        stop: String,
        flags: [String],
        withScores: Bool,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        let orders = flags.filter { $0 == "BYSCORE" || $0 == "BYLEX" }
        let direction: [String] = flags.contains("REV") ? ["REV"] : []
        let trailing: [String] = withScores ? ["WITHSCORES"] : []
        guard let order = orders.first else {
            guard !flags.contains("LIMIT"), let first = Int(start), let last = Int(stop) else { return nil }
            let options = direction + trailing
            return try await readIndexRange(
                start: first, stop: last, name: "ZRANGE", lengthCommand: ["ZCARD", key],
                piece: { ["ZRANGE", key, String($0), String($1)] + options },
                elementsPerRow: withScores ? 2 : 1,
                rows: { reply, _ in RedisReplyGrid.sortedSet(reply, withScores: withScores).rows },
                within: bounds, connection: conn
            )
        }
        guard orders.count == 1 else { return nil }

        var offset = 0
        var remaining: Int?
        if let limit = flags.firstIndex(of: "LIMIT") {
            guard limit + 2 < flags.count, let from = Int(flags[limit + 1]), let count = Int(flags[limit + 2]),
                  from >= 0, count != 0
            else { return nil }
            offset = from
            remaining = count < 0 ? nil : count
        }

        var collector = RedisPieceCollector(bounds)
        var isFirst = true
        while remaining != 0 {
            try Task.checkCancellation()
            let size = min(collector.nextPieceSize(ceiling: Self.maxPieceRows), remaining ?? Int.max)
            let window: [String] = ["LIMIT", String(offset), String(size)]
            let args = ["ZRANGE", key, start, stop, order] + direction + window + trailing
            guard let reply = try await sendPiece(args.asRedisArguments, name: "ZRANGE", isFirst: isFirst, connection: conn)
            else { return nil }
            isFirst = false
            let elements = (reply.arrayValue?.count ?? 0) / (withScores ? 2 : 1)
            let wantsMore = collector.keep(RedisReplyGrid.sortedSet(reply, withScores: withScores).rows)
            guard wantsMore, elements == size else { break }
            let (moved, overflowed) = offset.addingReportingOverflow(elements)
            guard !overflowed else { break }
            offset = moved
            remaining = remaining.map { $0 - elements }
        }
        return collector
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
            case .fields:
                return RedisReplyGrid.generic(.array(stride(from: 0, to: entries.count, by: 2).map { entries[$0] })).rows
            case .values:
                return RedisReplyGrid.generic(.array(stride(from: 1, to: entries.count, by: 2).map { entries[$0] })).rows
            }
        }, within: bounds, connection: conn)
    }

    // HSCAN and SSCAN may return an element twice while the collection rehashes, so each is kept once, the first time.
    private func readByCursor(
        _ command: String,
        key: Data,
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
            let args = [command.redisArgument, key] + [cursor, "COUNT", String(count)].asRedisArguments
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

    private func readValues(
        of keys: ArraySlice<RedisArgument>,
        name: String,
        within bounds: RedisReadBounds,
        connection conn: any RedisCommandChannel
    ) async throws -> RedisPieceCollector? {
        var collector = RedisPieceCollector(bounds)
        var rest = keys
        var isFirst = true
        while !rest.isEmpty {
            try Task.checkCancellation()
            let batch = rest.prefix(collector.nextPieceSize(ceiling: Self.maxPieceRows))
            rest = rest.dropFirst(batch.count)
            let args = ["MGET".redisArgument] + batch.map(\.bytes)
            guard let reply = try await sendPiece(args, name: name, isFirst: isFirst, connection: conn) else { return nil }
            isFirst = false
            guard collector.keep(RedisReplyGrid.generic(reply).rows) else { break }
        }
        return collector
    }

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
        var seen = Set<String>()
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
            let fresh = page.keys.filter { seen.insert($0).inserted }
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
