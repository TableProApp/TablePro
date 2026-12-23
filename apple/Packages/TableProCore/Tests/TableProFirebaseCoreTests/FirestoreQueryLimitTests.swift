import Foundation
@testable import TableProFirebaseClient
@testable import TableProFirebaseCore
import TableProGoogleCloud
import TableProWireIO
import Testing

struct FirestoreQueryLimitTests {
    // Answers what a limited read of the body keeps, as the URLSession transport does.
    private struct CannedTransport: GoogleRESTTransport {
        let status: Int
        let body: String

        func send(_ request: GoogleRESTRequest, limit: JSONReplyLimit?) async throws -> GoogleRESTResponse {
            guard let limit, (200 ..< 300).contains(status) else {
                return GoogleRESTResponse(statusCode: status, body: Data(body.utf8))
            }
            var reader = JSONReplyReader(limit)
            reader.read(Data(body.utf8))
            let reply = reader.reply()
            return GoogleRESTResponse(statusCode: status, body: reply.body, isCut: reply.isCut)
        }

        func cancelAll() {}
    }

    private static func result(_ id: String, _ name: String) -> String {
        """
        {"document":{"name":"projects/p/databases/(default)/documents/users/\(id)",\
        "fields":{"name":{"stringValue":"\(name)"}}},"readTime":"2026-12-23T00:00:00Z"}
        """
    }

    private static func client(status: Int = 200, body: String) throws -> FirestoreClient {
        FirestoreClient(
            projectId: "p", database: "(default)", baseURL: try #require(URL(string: "https://firestore.invalid/v1/")),
            transport: CannedTransport(status: status, body: body), credential: .firebaseEmulator, timeout: { 5 }
        )
    }

    @Test("A filtered or sorted query keeps the document that crosses the byte limit")
    func keepsTheCrossingDocument() async throws {
        let results = [
            #"{"skippedResults":2,"readTime":"2026-12-23T00:00:00Z"}"#,
            Self.result("a", "Ann"), Self.result("b", "Bob"), Self.result("c", "Cid")
        ]
        let client = try Self.client(body: "[" + results.joined(separator: ",\n") + "]")
        // An id of one byte and a name of three.
        let limit = client.queryLimit(rowCap: nil, byteLimit: 5, target: try FirestoreCollectionTarget(table: "users"))
        let read = try await client.runQuery(parent: "", body: .object([:]), operation: "read", limit: limit)
        #expect(read.documents.map(\.path) == ["users/a", "users/b"])
        #expect(read.isCut)

        let capped = client.queryLimit(rowCap: 3, byteLimit: 1_000, target: try FirestoreCollectionTarget(table: "users"))
        let whole = try await client.runQuery(parent: "", body: .object([:]), operation: "read", limit: capped)
        #expect(whole.documents.count == 3)
        #expect(!whole.isCut)
    }

    @Test("A query that fails partway throws instead of answering with what came before", arguments: [nil, 1_000])
    func failsPartway(byteLimit: Int?) async throws {
        let failure = #"{"error":{"code":503,"message":"The service is busy.","status":"UNAVAILABLE"}}"#
        let client = try Self.client(body: "[\(Self.result("a", "Ann")),\(failure)]")
        let target = try FirestoreCollectionTarget(table: "users")
        let limit = byteLimit.map { client.queryLimit(rowCap: nil, byteLimit: $0, target: target) }
        await #expect(throws: FirebaseError.api(status: 503, message: "The service is busy.")) {
            _ = try await client.runQuery(parent: "", body: .object([:]), operation: "read", limit: limit)
        }
    }

    @Test("A refused query keeps its message")
    func refusedQuery() async throws {
        let client = try Self.client(status: 400, body: #"[{"error":{"code":400,"message":"The query requires an index."}}]"#)
        let limit = client.queryLimit(rowCap: nil, byteLimit: 1, target: try FirestoreCollectionTarget(table: "users"))
        let error = await #expect(throws: FirebaseError.self) {
            _ = try await client.runQuery(parent: "", body: .object([:]), operation: "read", limit: limit)
        }
        #expect(error?.localizedDescription.contains("requires an index") == true)
    }
}
