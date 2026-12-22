import Foundation
@testable import TableProBigtableCore
import TableProGoogleCloud
import Testing

struct BigtableRowPagerTests {
    private static let table = ["a", "b", "c", "d", "e"]

    private func client(_ transport: RecordingTransport) -> BigtableClient {
        BigtableClient(
            projectId: "proj", instanceId: "inst", transport: transport,
            credential: GoogleRESTCredential(token: { "token" }), timeout: { 30 }
        )
    }

    private func makePager(_ body: [String: Any]) throws -> BigtableRowPager {
        try #require(BigtableRowPager(client: client(RecordingTransport { _ in Self.reply([]) }), table: "t", body: body))
    }

    private static func reply(_ keys: [String]) -> GoogleRESTResponse {
        let chunks = keys.map { key in
            #"{"rowKey": "\#(b64(key))", "familyName": "cf", "qualifier": "\#(b64("q"))", "timestampMicros": "1", "value": "\#(b64(key + key))", "commitRow": true}"#
        }
        return GoogleRESTResponse(statusCode: 200, body: Data("[{\"chunks\": [\(chunks.joined(separator: ","))]}]".utf8))
    }

    // Answers from `table` as the server would for a whole-table body and the continuations of it.
    private static func serve(_ request: GoogleRESTRequest) -> GoogleRESTResponse {
        let body = request.jsonBody
        let limit = (body["rowsLimit"] as? String).flatMap(Int.init) ?? table.count
        let ranges = (body["rows"] as? [String: Any])?["rowRanges"] as? [[String: Any]]
        let after = (ranges?.first?["startKeyOpen"] as? String)
            .flatMap { Data(base64Encoded: $0) }
            .flatMap { String(bytes: $0, encoding: .utf8) }
        return reply(Array(table.filter { key in after.map { key > $0 } ?? true }.prefix(limit)))
    }

    private static func keys(_ rows: [BigtableRow]?) -> [String]? {
        rows?.map { String(bytes: $0.key, encoding: .utf8) ?? "" }
    }

    @Test("Each page continues past the last key, and a page short of its limit ends the read")
    func pagesContinuePastTheLastKey() async throws {
        let transport = RecordingTransport { Self.serve($0) }
        var pager = try #require(BigtableRowPager(client: client(transport), table: "t", body: [:]))

        let first = try await pager.next(limit: 2)
        let second = try await pager.next(limit: 2)
        let third = try await pager.next(limit: 2)
        let after = try await pager.next(limit: 2)

        #expect(Self.keys(first) == ["a", "b"])
        #expect(Self.keys(second) == ["c", "d"])
        #expect(Self.keys(third) == ["e"])
        #expect(after == nil)
        #expect(transport.requests.count == 3)
        #expect(transport.requests.map { $0.jsonBody["rowsLimit"] as? String } == ["2", "2", "2"])
    }

    @Test("A page asks for the rows past the key in every key and range the body names")
    func continuationNarrowsTheRowSet() throws {
        let pager = try makePager([
            "filter": ["cellsPerColumnLimitFilter": 1],
            "rows": [
                "rowKeys": [b64("a"), b64("m"), b64("z")],
                "rowRanges": [["startKeyClosed": b64("b"), "endKeyOpen": b64("d")], ["startKeyClosed": b64("x")]],
            ] as [String: Any],
        ])

        let first = try #require(pager.body(after: nil, limit: 16))
        #expect(first["rowsLimit"] as? String == "16")
        #expect(jsonText(first["filter"] ?? [:]) == #"{"cellsPerColumnLimitFilter":1}"#)

        let afterC = try #require(pager.body(after: Data("c".utf8), limit: 4))
        #expect(jsonText(afterC["rows"] ?? [:])
            == #"{"rowKeys":["\#(b64("m"))","\#(b64("z"))"],"rowRanges":[{"endKeyOpen":"\#(b64("d"))","startKeyOpen":"\#(b64("c"))"},{"startKeyClosed":"\#(b64("x"))"}]}"#)
        #expect(afterC["rowsLimit"] as? String == "4")

        let afterY = try #require(pager.body(after: Data("y".utf8), limit: 4))
        #expect(jsonText(afterY["rows"] ?? [:]) == #"{"rowKeys":["\#(b64("z"))"],"rowRanges":[{"startKeyOpen":"\#(b64("y"))"}]}"#)

        let exactOnly = try makePager(["rows": ["rowKeys": [b64("a"), b64("b")]]])
        #expect(exactOnly.body(after: Data("b".utf8), limit: 4) == nil)
    }

    @Test("A reversed read continues below the last key")
    func reversedReadLowersTheEnd() throws {
        let pager = try makePager(["reversed": true, "rows": ["rowKeys": [b64("a"), b64("q")]]])
        let next = try #require(pager.body(after: Data("k".utf8), limit: 4))
        #expect(jsonText(next["rows"] ?? [:]) == #"{"rowKeys":["\#(b64("a"))"]}"#)

        let whole = try makePager(["reversed": true])
        #expect(jsonText(try #require(whole.body(after: Data("k".utf8), limit: 4))["rows"] ?? [:])
            == #"{"rowRanges":[{"endKeyOpen":"\#(b64("k"))"}]}"#)
    }

    @Test("Keys read as the server reads them, and a row set the pager cannot continue is refused")
    func rowSetParsing() throws {
        let urlSafe = try makePager(["rows": ["rowKeys": ["_w", "AAE"]]])
        let next = try #require(urlSafe.body(after: Data([0x00]), limit: 1))
        #expect(jsonText(next["rows"] ?? [:]) == #"{"rowKeys":["/w==","AAE="]}"#)

        let transport = RecordingTransport { _ in Self.reply([]) }
        #expect(BigtableRowPager(client: client(transport), table: "t", body: ["rows": ["rowKeys": ["not base64!"]]]) == nil)
        #expect(BigtableRowPager(client: client(transport), table: "t", body: ["rows": ["rowSamples": [b64("a")]]]) == nil)
        #expect(BigtableRowPager(client: client(transport), table: "t", body: ["rows": "a"]) == nil)
    }

    @Test("A row weighs its key's text and its values' bytes")
    func rowByteCount() {
        let column = BigtableColumn(family: "cf", qualifier: Data("q".utf8))
        let other = BigtableColumn(family: "cf", qualifier: Data("r".utf8))
        let row = BigtableRow(key: Data([0x00]), cells: [
            column: BigtableCell(value: Data("héllo".utf8), timestampMicros: 1),
            other: BigtableCell(value: Data([0xFF, 0xFE]), timestampMicros: 1),
        ])
        #expect(BigtableRowSet.byteCount(of: row) == "b64:AA==".utf8.count + 6 + 2)
    }
}
