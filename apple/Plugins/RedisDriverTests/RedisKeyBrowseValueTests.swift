//
//  RedisKeyBrowseValueTests.swift
//  RedisDriverTests
//

import Foundation
import TableProPluginKit
import TableProRedisCore
import Testing

struct RedisKeyBrowseValueTests {
    private func driver() -> RedisPluginDriver {
        RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: 6_379, username: "", password: "", database: "0"
        ))
    }

    private static func scanReply(_ keys: [String]) -> RedisReply {
        .array([.string("0"), .array(keys.map(RedisReply.string))])
    }

    @Test("The grid reads a long string's start and marks it shortened, with its whole length")
    func gridShowsTheStartOfALongString() async throws {
        let start = String(repeating: "a", count: RedisStringPreview.byteLimit)
        let channel = StubRedisChannel([
            Self.scanReply(["page:1"]),
            .status("string"), .integer(-1),
            .integer(900_000), .string(start),
        ])
        let result = try await driver().executeOperation(
            try RedisCommandParser.parse("KEYBROWSE LIMIT 100 OFFSET 0"), connection: channel, startTime: Date()
        )
        #expect(channel.sentCommands.last == ["GETRANGE", "page:1", "0", String(RedisStringPreview.byteLimit - 1)])
        let row = try #require(result.rows.first)
        #expect(row[3] == .text("900000"))
        #expect(row[4] == .text(start + RedisStringPreview.marker))
    }

    @Test("A short string in the grid shows whole and unmarked")
    func gridShowsAShortStringWhole() async throws {
        let channel = StubRedisChannel([
            Self.scanReply(["k"]),
            .status("string"), .integer(-1),
            .integer(5), .string("hello"),
        ])
        let result = try await driver().executeOperation(
            try RedisCommandParser.parse("KEYBROWSE LIMIT 100 OFFSET 0"), connection: channel, startTime: Date()
        )
        #expect(result.rows.first?[4] == .text("hello"))
    }

    @Test("A long binary string in the grid stays bytes")
    func gridKeepsBinaryAsBytes() async throws {
        let blob = Data([0x1F, 0x8B, 0x08, 0x00, 0xFF, 0xFE])
        let channel = StubRedisChannel([
            Self.scanReply(["bin"]),
            .status("string"), .integer(-1),
            .integer(900_000), .data(blob),
        ])
        let result = try await driver().executeOperation(
            try RedisCommandParser.parse("KEYBROWSE LIMIT 100 OFFSET 0"), connection: channel, startTime: Date()
        )
        #expect(result.rows.first?[4] == .bytes(blob))
    }

    @Test("The export summary reads every string whole")
    func exportSummaryReadsWholeValues() async throws {
        let whole = String(repeating: "b", count: RedisStringPreview.byteLimit + 10)
        let channel = StubRedisChannel([
            .status("string"), .integer(-1),
            .integer(Int64(whole.utf8.count)), .string(whole),
        ])
        let rows = try await driver().buildKeySummaryRows(keys: ["doc"], connection: channel, stringByteLimit: nil)
        #expect(channel.sentCommands.last == ["GET", "doc"])
        #expect(rows.first?[4] == .text(whole))
    }

    @Test("KEYS summarizes its keys in batches, never one pipeline for every key")
    func keysSummarizedInBatches() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let channel = StubRedisChannel([.array(keys.map(RedisReply.string))])
        let result = try await driver().executeOperation(
            try RedisCommandParser.parse("KEYS *"), connection: channel, startTime: Date()
        )
        #expect(result.rows.count == 250)
        #expect(result.rows.map { $0[0] } == keys.map(PluginCellValue.text))
        #expect(channel.pipelineSizes == [RedisPluginDriver.keySummaryBatchSize * 2, 100])
    }

    @Test("A SCAN page summarizes its keys in batches")
    func scanPageSummarizedInBatches() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let channel = StubRedisChannel([Self.scanReply(keys)])
        let result = try await driver().executeOperation(
            try RedisCommandParser.parse("SCAN 0 COUNT 300"), connection: channel, startTime: Date()
        )
        #expect(result.rows.count == 250)
        #expect(channel.pipelineSizes == [RedisPluginDriver.keySummaryBatchSize * 2, 100])
    }

    @Test("A read at its byte limit keeps the key that crossed it and asks for no more keys")
    func byteLimitStopsTheSummaries() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let result = try await Self.summaries(of: keys, rowCap: nil, byteLimit: 10)
        #expect(result.rows.map { $0[0] } == keys.prefix(6).map(PluginCellValue.text))
        #expect(result.isTruncated)
        #expect(result.pipelineSizes == [PluginReadBudget.firstPageRows * 2])
    }

    @Test("A read inside its byte limit starts with a small batch, then takes full ones")
    func byteLimitNotReached() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let result = try await Self.summaries(of: keys, rowCap: nil, byteLimit: 10_000)
        #expect(result.rows.count == 250)
        #expect(!result.isTruncated)
        let first = PluginReadBudget.firstPageRows
        let full = RedisPluginDriver.keySummaryBatchSize
        #expect(result.pipelineSizes == [first * 2, full * 2, (250 - first - full) * 2])
    }

    @Test("A capped read with a byte limit summarizes only the keys it may show")
    func rowCapBoundsTheSummaries() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let result = try await Self.summaries(of: keys, rowCap: 5, byteLimit: 10_000)
        #expect(result.rows.count == 5)
        #expect(result.isTruncated)
        #expect(result.pipelineSizes == [10])
    }

    // The stub answers nil past its script, so a key's name is all its row holds.
    private static func summaries(
        of keys: [String], rowCap: Int?, byteLimit: Int
    ) async throws -> (rows: [[PluginCellValue]], isTruncated: Bool, pipelineSizes: [Int]) {
        let channel = StubRedisChannel([scanReply(keys)])
        let operation = try RedisCommandParser.parse("KEYS *")
        let bounds = RedisReadBounds(rowCap: rowCap, byteLimit: byteLimit)
        let result = try await RedisReadBounds.$current.withValue(bounds) {
            try await RedisPluginDriver(config: DriverConnectionConfig(
                host: "127.0.0.1", port: 6_379, username: "", password: "", database: "0"
            )).executeOperation(operation, connection: channel, startTime: Date())
        }
        return (result.rows, result.isTruncated, channel.pipelineSizes)
    }

    @Test("A key that starts with a byte order mark is deleted by its own name")
    func byteOrderMarkKeyDeletesItself() throws {
        let markedKey = "\u{FEFF}user:1"
        let generator = RedisStatementGenerator(namespaceName: "", columns: ["Key", "Type", "TTL", "Length", "Value"])
        let change = PluginRowChange(
            rowIndex: 0, type: .delete, cellChanges: [], originalRow: [.text(markedKey), "string", "-1", "1", "v"]
        )
        let writes = try generator.generateRowWrites(
            from: [change], insertedRowData: [:], deletedRowIndices: [0], insertedRowIndices: []
        )
        guard case .del(let deleted)? = try? RedisCommandParser.parse(writes[0].statement) else {
            Issue.record("expected a DEL")
            return
        }
        #expect(deleted.map { Data($0.utf8) } == [Data([0xEF, 0xBB, 0xBF] + Array("user:1".utf8))])
    }
}

@Suite(.timeLimit(.minutes(1)))
struct RedisReadLimitTests {
    private static func bulkArray(_ items: [String]) -> String {
        "*\(items.count)\r\n" + items.map { "$\($0.utf8.count)\r\n\($0)\r\n" }.joined()
    }

    private static func context(byteLimit: Int) -> PluginStatementContext {
        PluginStatementContext(resultByteLimit: byteLimit)
    }

    private static func connected(
        answering replies: [String: String]
    ) async throws -> (server: RedisScriptedServer, driver: RedisPluginDriver) {
        let server = try RedisScriptedServer(answer: { _, command in
            command.first.flatMap { replies[$0] }.map(RedisScriptedServer.Answer.send) ?? .reply
        })
        server.start()
        let driver = RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1",
            port: server.port,
            username: "",
            password: "",
            database: "0",
            ssl: SSLConfiguration(mode: .disabled)
        ))
        do {
            try await driver.connect()
        } catch {
            server.close()
            throw error
        }
        return (server, driver)
    }

    @Test("A key listing stopped at its limit asks for one batch and leaves the connection for the next command")
    func stoppedListingLeavesTheConnection() async throws {
        let keys = (0 ..< 250).map { "k\($0)" }
        let (server, driver) = try await Self.connected(answering: [
            "SCAN": "*2\r\n$1\r\n0\r\n" + Self.bulkArray(keys),
            "GET": "$5\r\nafter\r\n"
        ])
        defer {
            driver.disconnect()
            server.close()
        }

        let listing = try await driver.executeUserQuery(
            query: "KEYS *", rowCap: 100, parameters: nil, context: Self.context(byteLimit: 1)
        )
        #expect(listing.rows.count == 1)
        #expect(listing.isTruncated)
        #expect(server.commands.filter { $0.first == "TYPE" }.count == PluginReadBudget.firstPageRows)
        #expect(!server.commands.contains { $0.first == "KEYS" })

        let next = try await driver.executeUserQuery(
            query: "GET key", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        #expect(next.rows == [[.text("key"), .text("after")]])
    }

    @Test("A hash read in pieces stops at the piece that spends the limit and leaves the connection for the next command")
    func piecedHashLeavesTheConnection() async throws {
        let pairs = (0 ..< 16).flatMap { ["f\($0)", "v\($0)"] }
        let (server, driver) = try await Self.connected(answering: [
            "HSCAN": "*2\r\n$1\r\n9\r\n" + Self.bulkArray(pairs),
            "GET": "$5\r\nafter\r\n"
        ])
        defer {
            driver.disconnect()
            server.close()
        }

        let limited = try await driver.executeUserQuery(
            query: "HGETALL h", rowCap: nil, parameters: nil, context: Self.context(byteLimit: 1)
        )
        #expect(limited.rows == [[.text("f0"), .text("v0")]])
        #expect(limited.isTruncated)
        #expect(server.commands.filter { $0.first == "HSCAN" } == [["HSCAN", "h", "0", "COUNT", "16"]])
        #expect(!server.commands.contains { $0.first == "HGETALL" })

        let next = try await driver.executeUserQuery(
            query: "GET key", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        #expect(next.rows == [[.text("key"), .text("after")]])
    }

    @Test("A reply with no paged form arrives whole and is cut at the byte limit")
    func singleReplyIsCut() async throws {
        let (server, driver) = try await Self.connected(answering: [
            "SUNION": Self.bulkArray(["aaaa", "bbbb", "cccc"])
        ])
        defer {
            driver.disconnect()
            server.close()
        }

        let limited = try await driver.executeUserQuery(
            query: "SUNION s1 s2", rowCap: nil, parameters: nil, context: Self.context(byteLimit: 5)
        )
        #expect(limited.rows.map { $0[0] } == [.text("aaaa"), .text("bbbb")])
        #expect(limited.isTruncated)

        let whole = try await driver.executeUserQuery(
            query: "SUNION s1 s2", rowCap: nil, parameters: nil, context: PluginStatementContext()
        )
        #expect(whole.rows.count == 3)
        #expect(!whole.isTruncated)
    }
}
