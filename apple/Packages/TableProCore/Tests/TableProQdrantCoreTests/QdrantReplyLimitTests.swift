import Foundation
@testable import TableProQdrantClient
@testable import TableProQdrantCore
import TableProWireIO
import Testing

struct QdrantReplyLimitTests {
    private static func points(_ ids: ClosedRange<Int>) -> [[String: Any]] {
        ids.map { ["id": $0, "payload": ["n": "xxxxxxxxx", "hidden": String(repeating: "h", count: 500)]] }
    }

    @Test("A grid page under a byte limit keeps the point that crosses it and counts only the columns it shows")
    func pageStopsAtTheLimit() async throws {
        let transport = RecordingTransport { request in
            request.url.path == "/"
                ? jsonResponse(["version": "1.20.0"])
                : jsonResponse(["result": ["points": Self.points(1 ... 9)], "status": "ok"])
        }
        let client = makeClient(transport: transport)
        try await client.connect(requestTimeout: { 5 })
        // An id of one byte and nine of payload.
        let limit = QdrantReplyLimit.points(rowCap: nil, byteLimit: 25, columns: ["id", "n"])
        let page = try await client.pointPage(collection: "docs", filter: nil, offset: 0, limit: 9, replyLimit: limit)
        #expect(page.isCut)
        #expect(page.points.compactMap(\.idText) == ["1", "2", "3"])
        #expect(bodyObject(try #require(transport.recorded.last))["limit"] as? Int == 9)
    }

    @Test("A sorted page spends one limit over its ordered points and the points without a value")
    func sortedPageSharesTheLimit() async throws {
        let transport = RecordingTransport { request in
            let body = bodyObject(request)
            switch request.url.path {
            case "/": return jsonResponse(["version": "1.20.0"])
            case "/collections/docs/points/count":
                return jsonResponse(["result": ["count": canonical(body).contains("values_count") ? 0 : 2]])
            case "/collections/docs/points/query":
                return jsonResponse(["result": ["points": Self.points(body["query"] == nil ? 3 ... 9 : 1 ... 2)]])
            default: return jsonResponse(["result": ["collections": [Any]()]])
            }
        }
        let client = makeClient(transport: transport)
        try await client.connect(requestTimeout: { 5 })
        func page(byteLimit: Int) async throws -> QdrantPointPage {
            try await client.sortedPage(
                collection: "docs", filter: nil, column: "n", key: "n", ascending: true, offset: 0, limit: 9,
                cache: QdrantPagingCache(),
                replyLimit: QdrantReplyLimit.points(rowCap: nil, byteLimit: byteLimit, columns: ["id", "n"])
            )
        }
        #expect(try await page(byteLimit: 35).points.compactMap(\.idText) == ["1", "2", "3", "4"])

        let before = transport.recorded.count
        let first = try await page(byteLimit: 5)
        #expect(first.points.compactMap(\.idText) == ["1"])
        #expect(first.isCut)
        // The sort check, its two counts and the ordered points; nothing for the points without a value.
        #expect(transport.recorded.count - before == 4)
    }

    @Test("A bare list of points is cut too")
    func bareList() throws {
        var reader = JSONReplyReader(QdrantReplyLimit.points(rowCap: 1, byteLimit: 1_000_000))
        reader.read(jsonResponse(["result": Self.points(1 ... 5)]).body)
        let json = try JSONSerialization.jsonObject(with: reader.reply().body)
        #expect(QdrantPoint.list(fromResponse: json)?.compactMap(\.idText) == ["1", "2"])
    }

    @Test("Only a request answered with points is cut", arguments: [
        ("POST", "/collections/docs/points/query", true),
        ("POST", "/collections/docs/points/search?timeout=5", true),
        ("POST", "/collections/docs/points/scroll", true),
        ("POST", "/collections/docs/points", true),
        ("POST", "/collections/docs/points/query/batch", false),
        ("POST", "/collections/docs/points/search/groups", false),
        ("POST", "/collections/docs/points/count", false),
        ("POST", "/collections/docs/points/delete", false),
        ("GET", "/collections/docs/points/7", false),
        ("GET", "/collections/docs/snapshots", false)
    ])
    func answersPoints(method: String, path: String, expected: Bool) {
        let request = QdrantConsoleRequest(method: method, path: path, body: "{}")
        #expect(QdrantReplyLimit.answersPoints(request) == expected)
    }
}
