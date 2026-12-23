import Foundation
import TableProElasticsearchCore
import Testing

struct ElasticsearchBulkFailureTests {
    private func failure(_ json: String) throws -> ElasticsearchBulkFailure? {
        ElasticsearchBulkFailure(reply: try JSONSerialization.jsonObject(with: Data(json.utf8)))
    }

    @Test("A reply with failed operations counts them and says which documents failed and why")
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
        #expect(failure.reasons == [
            "orders/2: document_parsing_exception: failed to parse field [total]: For input string: \"many\"",
            "orders/3: version_conflict_engine_exception: document already exists"
        ])
    }

    @Test("Many failures are all counted and only the first few are spelled out")
    func limitsTheReasons() throws {
        let item = #"{"index": {"_index": "orders", "_id": "1", "error": {"type": "t", "reason": "r"}}}"#
        let items = Array(repeating: item, count: 40).joined(separator: ",")
        let failure = try #require(try failure(#"{"errors": true, "items": [\#(items)]}"#))

        #expect(failure.failedCount == 40)
        #expect(failure.reasons.count == 5)
    }

    @Test("A reply with no failed operation is not a failure", arguments: [
        #"{"errors": false, "items": [{"delete": {"_index": "orders", "_id": "9", "status": 404, "result": "not_found"}}]}"#,
        #"{"hits": {"hits": []}}"#,
        #"[{"errors": true}]"#,
        #"{"errors": true}"#
    ])
    func acceptsOtherReplies(json: String) throws {
        #expect(try failure(json) == nil)
    }
}
