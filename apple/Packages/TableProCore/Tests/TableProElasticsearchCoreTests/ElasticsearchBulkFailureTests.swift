import Foundation
import TableProElasticsearchCore
import Testing

struct ElasticsearchBulkFailureTests {
    private func failure(_ json: String, path: String = "/orders/_bulk") throws -> ElasticsearchBulkFailure? {
        ElasticsearchBulkFailure(path: path, reply: try JSONSerialization.jsonObject(with: Data(json.utf8)))
    }

    @Test("A reply with failed operations says which ones failed and why")
    func namesTheFailedDocuments() throws {
        let failure = try #require(try failure("""
        {"took": 3, "errors": true, "items": [
          {"index": {"_index": "orders", "_id": "1", "status": 201, "result": "created"}},
          {"index": {"_index": "orders", "_id": "2", "status": 400, "error": {
            "type": "document_parsing_exception", "reason": "failed to parse field [total]",
            "caused_by": {"type": "number_format_exception", "reason": "For input string: \\"many\\""}}}},
          {"create": {"_index": "orders", "_id": "3", "status": 409, "error": {
            "type": "version_conflict_engine_exception", "reason": "document already exists"}}}
        ]}
        """))

        #expect(failure.failedCount == 2)
        #expect(failure.operationCount == 3)
        #expect(failure.positions == "2-3")
        #expect(failure.reasons == [
            "2. orders/2: document_parsing_exception: failed to parse field [total]: For input string: \"many\"",
            "3. orders/3: version_conflict_engine_exception: document already exists"
        ])
    }

    @Test("Every failed position is given, and only the first few reasons")
    func limitsTheReasons() throws {
        let refused = #"{"index": {"_index": "orders", "_id": "1", "status": 400, "error": {"type": "t", "reason": "r"}}}"#
        let saved = #"{"index": {"_index": "orders", "_id": "1", "status": 201}}"#
        let items = ([refused, saved] + Array(repeating: refused, count: 40) + [saved, refused]).joined(separator: ",")
        let failure = try #require(try failure(#"{"errors": true, "items": [\#(items)]}"#))

        #expect(failure.failedCount == 42)
        #expect(failure.operationCount == 44)
        #expect(failure.positions == "1, 3-42, 44")
        #expect(failure.reasons.count == 5)
    }

    @Test("A reply cut down by filter_path is still a failure, without a total or positions")
    func readsFilteredReplies() throws {
        let flagOnly = try #require(try failure(#"{"errors": true}"#, path: "/_bulk?filter_path=errors"))
        #expect(flagOnly.operationCount == nil)
        #expect(flagOnly.reasons.isEmpty)

        let errorsOnly = try #require(try failure(
            #"{"items": [{"index": {"error": {"type": "t", "reason": "r"}}}]}"#,
            path: "/_bulk?filter_path=items.*.error"
        ))
        #expect(errorsOnly.operationCount == nil)
        #expect(errorsOnly.positions.isEmpty)
        #expect(errorsOnly.reasons == ["t: r"])

        let statusOnly = try #require(try failure(
            #"{"items": [{"index": {"status": 201}}, {"index": {"status": 400}}]}"#,
            path: "/_bulk?filter_path=items.*.status"
        ))
        #expect(statusOnly.failedCount == 1)
        #expect(statusOnly.reasons.isEmpty)

        // The filter dropped an update that came first, so this was not operation 1.
        let oneAction = try #require(try failure(
            #"{"items": [{"index": {"_index": "a", "_id": "2", "status": 400, "error": {"type": "t", "reason": "r"}}}]}"#,
            path: "/_bulk?filter_path=items.index"
        ))
        #expect(oneAction.operationCount == nil)
        #expect(oneAction.positions.isEmpty)
        #expect(oneAction.reasons == ["a/2: t: r"])
    }

    @Test("A bulk reply with no failed operation is not a failure", arguments: [
        #"{"errors": false, "items": [{"delete": {"_index": "orders", "_id": "9", "status": 404, "result": "not_found"}}]}"#,
        #"{"errors": false}"#,
        "{}"
    ])
    func acceptsSuccess(json: String) throws {
        #expect(try failure(json) == nil)
    }

    @Test("Only the bulk endpoint is read this way", arguments: [
        ("/_bulk", true), ("orders/_bulk", true), ("/orders/_bulk/?refresh=true", true),
        ("/orders/_search", false), ("/_bulk/_search", false), ("/orders/_search?q=_bulk", false)
    ])
    func recognisesTheEndpoint(path: String, isBulk: Bool) throws {
        #expect(ElasticsearchBulkFailure.isBulk(path: path) == isBulk)
        #expect(try (failure(#"{"errors": true}"#, path: path) != nil) == isBulk)
    }
}
