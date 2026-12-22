//
//  RedisPagedReadTests.swift
//  RedisDriverTests
//

import Foundation
import TableProPluginKit
import TableProRedisCore
import Testing

struct RedisPagedReadTests {
    private static func read(
        _ command: String,
        on channel: StubRedisChannel,
        rowCap: Int? = nil,
        byteLimit: Int = 10_000
    ) async throws -> PluginQueryResult {
        let operation = try RedisCommandParser.parse(command)
        return try await RedisReadBounds.$current.withValue(RedisReadBounds(rowCap: rowCap, byteLimit: byteLimit)) {
            try await RedisPluginDriver(config: DriverConnectionConfig(
                host: "127.0.0.1", port: 6_379, username: "", password: "", database: "0"
            )).executeOperation(operation, connection: channel, startTime: Date())
        }
    }

    private static func strings(_ values: [String]) -> RedisReply {
        .array(values.map(RedisReply.string))
    }

    private static func cursorReply(_ cursor: String, _ items: [String]) -> RedisReply {
        .array([.string(cursor), strings(items)])
    }

    private static func entries(_ ids: ClosedRange<Int>) -> RedisReply {
        .array(ids.map { RedisReply.array([.string("1-\($0)"), strings(["f", "v"])]) })
    }

    private static func pairs(_ members: [String]) -> RedisReply {
        strings(members.flatMap { [$0, "1"] })
    }

    @Test("LRANGE to the end reruns from the first element and keeps the run that spends the limit")
    func listStopsAtTheLimit() async throws {
        let value = String(repeating: "x", count: 10)
        let channel = StubRedisChannel([
            Self.strings(Array(repeating: value, count: 16)),
            Self.strings(Array(repeating: value, count: 32)),
        ])
        let result = try await Self.read("LRANGE k 0 -1", on: channel, byteLimit: 200)
        #expect(channel.sentCommands == [["LRANGE", "k", "0", "15"], ["LRANGE", "k", "0", "31"]])
        #expect(result.rows.count == 18)
        #expect(result.rows.last?[0] == .text("17"))
        #expect(result.columns == ["Index", "Value"])
        #expect(result.isTruncated)
    }

    @Test("A list that changed between runs shows the last run only, with nothing repeated or missed")
    func listRerunKeepsOneRun() async throws {
        let first = (0 ..< 16).map { "a\($0)" }
        let shifted = ["new"] + (0 ..< 17).map { "a\($0)" }
        let channel = StubRedisChannel([Self.strings(first), Self.strings(shifted)])
        let result = try await Self.read("LRANGE k 0 -1", on: channel, rowCap: 20)
        #expect(channel.sentCommands == [["LRANGE", "k", "0", "15"], ["LRANGE", "k", "0", "20"]])
        #expect(result.rows == shifted.enumerated().map { [PluginCellValue.text(String($0.offset)), .text($0.element)] })
        #expect(!result.isTruncated)
    }

    @Test("LRANGE whose range a run covers is sent as typed, once, even when it fills the run")
    func listCoveredRangeSendsTheCommand() async throws {
        let values = (0 ..< 16).map { "v\($0)" }
        let channel = StubRedisChannel([Self.strings(values)])
        let result = try await Self.read("LRANGE k 2 17", on: channel)
        #expect(channel.sentCommands == [["LRANGE", "k", "2", "17"]])
        #expect(result.rows.first == [.text("2"), .text("v0")])
        #expect(result.rows.count == 16)
        #expect(!result.isTruncated)
    }

    @Test("An index range with a negative start, or a negative stop other than -1, is sent whole", arguments: [
        ["LRANGE", "k", "-5", "-1"],
        ["LRANGE", "k", "0", "-2"],
        ["ZRANGE", "z", "-3", "-1"],
    ])
    func rangeWithoutLeadingRunIsWhole(_ words: [String]) async throws {
        let channel = StubRedisChannel([Self.strings(["a", "b"])])
        let result = try await Self.read(words.joined(separator: " "), on: channel)
        #expect(channel.sentCommands == [words])
        #expect(result.rows.count == 2)
    }

    @Test("ZRANGE by index keeps REV and WITHSCORES and moves only the stop")
    func sortedSetByIndexReruns() async throws {
        let channel = StubRedisChannel([Self.pairs(["c", "b", "a"])])
        let result = try await Self.read("ZRANGE z 0 -1 REV WITHSCORES", on: channel, rowCap: 2)
        #expect(channel.sentCommands == [["ZRANGE", "z", "0", "2", "REV", "WITHSCORES"]])
        #expect(result.columns == ["Member", "Score"])
        #expect(result.rows == [[.text("c"), .text("1")], [.text("b"), .text("1")]])
        #expect(result.isTruncated)
    }

    @Test("HGETALL walks HSCAN and keeps a field the cursor returns twice once")
    func hashReadByCursor() async throws {
        let channel = StubRedisChannel([
            Self.cursorReply("7", ["a", "1", "b", "2"]),
            Self.cursorReply("0", ["b", "2", "c", "3"]),
        ])
        let result = try await Self.read("HGETALL h", on: channel)
        #expect(channel.sentCommands == [["HSCAN", "h", "0", "COUNT", "16"], ["HSCAN", "h", "7", "COUNT", "1000"]])
        #expect(result.columns == ["Field", "Value"])
        #expect(result.rows == [[.text("a"), .text("1")], [.text("b"), .text("2")], [.text("c"), .text("3")]])
        #expect(!result.isTruncated)
    }

    @Test("HVALS is sent whole: a scan would hold every field name to drop the ones it returns twice")
    func hashValuesReadWhole() async throws {
        let channel = StubRedisChannel([Self.strings(["1", "2"])])
        let result = try await Self.read("HVALS h", on: channel)
        #expect(channel.sentCommands == [["HVALS", "h"]])
        #expect(result.columns == ["result"])
        #expect(result.rows == [[.text("1")], [.text("2")]])
    }

    @Test("A first piece the server refuses runs the user's command as typed")
    func refusedPieceFallsBack() async throws {
        let channel = StubRedisChannel([
            .error("NOPERM User has no permissions to run the 'hscan' command"),
            Self.strings(["a", "1"]),
        ])
        let result = try await Self.read("HGETALL h", on: channel)
        #expect(channel.sentCommands == [["HSCAN", "h", "0", "COUNT", "16"], ["HGETALL", "h"]])
        #expect(result.rows == [[.text("a"), .text("1")]])
    }

    @Test("With the user's MULTI block open the command is sent whole and queued")
    func openBlockSendsTheCommandWhole() async throws {
        let channel = StubRedisChannel([.status("QUEUED")])
        channel.observeOpenBlock()
        let result = try await Self.read("HGETALL h", on: channel)
        #expect(channel.sentCommands == [["HGETALL", "h"]])
        #expect(result.rows.first?.first?.asText == "QUEUED")
    }

    @Test("XRANGE starts each piece after the last ID and keeps the user's COUNT")
    func streamReadInPieces() async throws {
        let channel = StubRedisChannel([Self.entries(1 ... 16), Self.entries(17 ... 20)])
        let result = try await Self.read("XRANGE s - + COUNT 20", on: channel)
        #expect(channel.sentCommands == [
            ["XRANGE", "s", "-", "+", "COUNT", "16"],
            ["XRANGE", "s", "1-17", "+", "COUNT", "4"],
        ])
        #expect(result.rows.count == 20)
        #expect(result.rows.last?[0] == .text("1-20"))
        #expect(!result.isTruncated)
    }

    @Test("ZRANGE BYSCORE reruns from the user's LIMIT offset, then sends their command once a run covers its count")
    func sortedSetByScoreReruns() async throws {
        let first = (0 ..< 16).map { "m\($0)" }
        let shifted = ["new"] + (0 ..< 19).map { "m\($0)" }
        let channel = StubRedisChannel([Self.pairs(first), Self.pairs(shifted)])
        let result = try await Self.read("ZRANGE z 0 +inf BYSCORE LIMIT 5 20 WITHSCORES", on: channel)
        #expect(channel.sentCommands == [
            ["ZRANGE", "z", "0", "+inf", "BYSCORE", "WITHSCORES", "LIMIT", "5", "16"],
            ["ZRANGE", "z", "0", "+inf", "BYSCORE", "LIMIT", "5", "20", "WITHSCORES"],
        ])
        #expect(result.columns == ["Member", "Score"])
        #expect(result.rows == shifted.map { [PluginCellValue.text($0), .text("1")] })
        #expect(!result.isTruncated)
    }

    @Test("ZRANGEBYSCORE WITHSCORES asks for half as many members as rows, since each shows as two")
    func scoreRangeCommandCountsTwoRowsPerMember() async throws {
        let channel = StubRedisChannel([Self.pairs(["a", "b", "c"])])
        let result = try await Self.read("ZRANGEBYSCORE z -inf +inf WITHSCORES", on: channel, rowCap: 5)
        #expect(channel.sentCommands == [["ZRANGEBYSCORE", "z", "-inf", "+inf", "WITHSCORES", "LIMIT", "0", "3"]])
        #expect(result.columns == ["result"])
        #expect(result.rows == ["a", "1", "b", "1", "c"].map { [PluginCellValue.text($0)] })
        #expect(result.isTruncated)
    }

    @Test("HKEYS walks HSCAN with NOVALUES and keeps a field the cursor returns twice once")
    func hashFieldsReadByCursorWithoutValues() async throws {
        let channel = StubRedisChannel([
            Self.cursorReply("7", ["a", "b"]),
            Self.cursorReply("0", ["b", "c"]),
        ])
        let result = try await Self.read("HKEYS h", on: channel)
        #expect(channel.sentCommands == [
            ["HSCAN", "h", "0", "COUNT", "16", "NOVALUES"],
            ["HSCAN", "h", "7", "COUNT", "1000", "NOVALUES"],
        ])
        #expect(result.columns == ["result"])
        #expect(result.rows == [[.text("a")], [.text("b")], [.text("c")]])
        #expect(!result.isTruncated)
    }

    @Test("A server older than Redis 7.4 refuses NOVALUES, so HKEYS runs as typed")
    func refusedNoValuesFallsBack() async throws {
        let channel = StubRedisChannel([.error("ERR syntax error"), Self.strings(["a", "b"])])
        let result = try await Self.read("HKEYS h", on: channel)
        #expect(channel.sentCommands == [["HSCAN", "h", "0", "COUNT", "16", "NOVALUES"], ["HKEYS", "h"]])
        #expect(result.rows == [[.text("a")], [.text("b")]])
    }

    @Test("MGET is sent whole, so its keys are read at one point in time")
    func valuesReadWhole() async throws {
        let keys = (0 ..< 20).map { "k\($0)" }
        let channel = StubRedisChannel([Self.strings(Array(repeating: "v", count: 20))])
        let result = try await Self.read("MGET " + keys.joined(separator: " "), on: channel)
        #expect(channel.sentCommands == [["MGET"] + keys])
        #expect(result.rows.count == 20)
    }

    @Test("KEYS walks SCAN, summarizes each key once and stops at the row cap")
    func keysReadByScan() async throws {
        let channel = StubRedisChannel([
            Self.cursorReply("5", ["a", "b"]),
            .null, .null, .null, .null,
            Self.cursorReply("0", ["b", "c", "d"]),
        ])
        let result = try await Self.read("KEYS *", on: channel, rowCap: 3)
        #expect(channel.sentCommands.filter { $0.first == "SCAN" } == [
            ["SCAN", "0", "MATCH", "*", "COUNT", "1000"],
            ["SCAN", "5", "MATCH", "*", "COUNT", "1000"],
        ])
        #expect(!channel.sentCommands.contains { $0.first == "KEYS" })
        #expect(channel.pipelineSizes == [4, 2])
        #expect(result.rows.map { $0[0] } == [.text("a"), .text("b"), .text("c")])
        #expect(result.isTruncated)
    }

    @Test("KEYS keeps a composed and a decomposed spelling as two keys")
    func keysDedupeByBytes() async throws {
        let composed = "caf\u{E9}"
        let decomposed = "cafe\u{301}"
        let channel = StubRedisChannel([Self.cursorReply("0", [composed, decomposed])])
        let result = try await Self.read("KEYS caf*", on: channel)
        #expect(channel.pipelineSizes == [4])
        let names = result.rows.compactMap { $0.first?.asText.map { Array($0.utf8) } }
        #expect(names == [Array(composed.utf8), Array(decomposed.utf8)])
        #expect(!result.isTruncated)
    }

    @Test("KEYS read by SCAN shows a key that is not UTF-8 as the whole KEYS reply does")
    func keysKeepAKeyThatIsNotUTF8() async throws {
        let binary = Data([0xFF, 0xFE])
        let scanned = StubRedisChannel([.array([.string("0"), .array([.data(binary), .string("a")])])])
        let bounded = try await Self.read("KEYS *", on: scanned)
        let whole = StubRedisChannel([.array([.data(binary), .string("a")])])
        let unbounded = try await RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: 6_379, username: "", password: "", database: "0"
        )).executeOperation(try RedisCommandParser.parse("KEYS *"), connection: whole, startTime: Date())
        #expect(bounded.rows.map { $0[0] } == [.text(binary.base64EncodedString()), .text("a")])
        #expect(bounded.rows == unbounded.rows)
        #expect(!bounded.isTruncated)
    }

    @Test("KEYS runs as typed when the server refuses SCAN")
    func refusedScanFallsBackToKeys() async throws {
        let channel = StubRedisChannel([
            .error("NOPERM User has no permissions to run the 'scan' command"),
            Self.strings(["a"]),
        ])
        let result = try await Self.read("KEYS *", on: channel)
        #expect(channel.sentCommands.first?.first == "SCAN")
        #expect(channel.sentCommands.dropFirst().first == ["KEYS", "*"])
        #expect(result.rows.map { $0[0] } == [.text("a")])
    }

    @Test("A command with no paged form is sent whole")
    func unpagedCommandIsWhole() async throws {
        let channel = StubRedisChannel([Self.strings(["a", "b"])])
        let result = try await Self.read("SUNION s1 s2", on: channel)
        #expect(channel.sentCommands == [["SUNION", "s1", "s2"]])
        #expect(result.rows.count == 2)
    }
}
