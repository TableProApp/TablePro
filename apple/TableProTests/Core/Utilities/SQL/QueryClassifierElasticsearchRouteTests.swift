//
//  QueryClassifierElasticsearchRouteTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProSQLGrammar
import Testing

struct QueryClassifierElasticsearchRouteTests {
    private func refusal(_ request: String, externalAccess: ExternalAccessLevel = .readOnly) -> ExternalStatementGateError? {
        let statement = ExternalStatementGate.Statement(
            sql: request,
            connectionId: UUID(),
            databaseType: .elasticsearch,
            externalAccess: externalAccess,
            loadsExtensions: false,
            allowsDestructive: false
        )
        do {
            _ = try ExternalStatementGate.classify(statement)
            return nil
        } catch let error as ExternalStatementGateError {
            return error
        } catch {
            return nil
        }
    }

    private func tier(_ request: String) -> QueryTier {
        QueryClassifier.classifyTier(request, databaseType: .elasticsearch)
    }

    @Test("An enrollment request is refused from outside however its path is spelled", arguments: [
        "GET /_security/enroll/kibana",
        "GET _security/enroll/kibana",
        "GET /_security/enroll/node",
        "HEAD /_security/enroll/kibana",
        "GET /_security/enroll/kibana?pretty",
        "GET /_security/enroll/kibana\n{}",
        "GET /orders/../_security/enroll/kibana",
        "GET /./_security/enroll/node",
        "GET /_security/%65nroll/kibana",
        "GET /%5Fsecurity/enroll/kibana",
        "GET /_security%2Fenroll/kibana",
        "GET /_security/role/%2e%2e/enroll/kibana",
        "GET /_security/enroll/kibana/",
        "GET //localhost:9200/_security/enroll/kibana"
    ])
    func enrollmentIsRefused(request: String) {
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(request, databaseType: .elasticsearch))
        #expect(refusal(request) != nil)
        #expect(refusal(request, externalAccess: .readWrite) != nil)
    }

    @Test("An ordinary read is not taken for enrollment", arguments: [
        "GET /_cat/indices?v",
        "GET /_security/_authenticate",
        "GET /_security/user",
        "GET /%3Clogs-%7Bnow%2Fd%7D%3E/_search",
        "GET /orders/_doc/a%20b",
        "GET /orders/_doc/_security",
        "GET /orders/_search?q=path:_security/enroll",
        "GET /orders/_search\n{\"query\": {\"match\": {\"path\": \"/_security/enroll/kibana\"}}}"
    ])
    func ordinaryReadPasses(request: String) {
        #expect(!QueryClassifier.reachesFilesystemOrExecutesCode(request, databaseType: .elasticsearch))
        #expect(tier(request) == .safe)
        #expect(refusal(request) == nil)
    }

    @Test("An aliases request that can remove an index is destructive", arguments: [
        #"POST /_aliases\#n{"actions": [{"remove_index": {"index": "orders"}}]}"#,
        #"GET /_aliases\#n{"actions": [{"remove_index": {"index": "orders"}}]}"#,
        #"POST _aliases?master_timeout=30s\#n{"actions": [{"remove_index": {"indices": ["orders", "archive"]}}]}"#,
        #"POST /_aliases\#n{"actions": [{"add": {"index": "a", "alias": "b"}}, {"remove_index": {"index": "orders"}}]}"#,
        #"POST /_aliases\#n{"actions": [{"add": {"index": "a", "alias": "b"}, "remove_index": {"index": "orders"}}]}"#,
        #"POST /_aliases\#n{"actions": {"remove_index": {"index": "orders"}}}"#,
        #"POST /_aliases\#n{"actions": [/* */ {"remove_index": {"index": "orders"}}]}"#,
        #"POST /_aliases\#n{"actions": [{"remove_index": {"index": "orders"}}]}\#n{"actions": []}"#,
        #"POST /orders/../_aliases\#n{"actions": [{"remove_index": {"index": "orders"}}]}"#,
        #"POST /%5Faliases\#n{"actions": [{"remove_index": {"index": "orders"}}]}"#
    ])
    func aliasesRemovingAnIndex(request: String) {
        #expect(tier(request) == .destructive)
        #expect(refusal(request, externalAccess: .readWrite) == .denied(ExternalStatementGate.destructiveRefusal))
    }

    @Test("A request that only changes aliases or documents stays a write", arguments: [
        #"POST /_aliases\#n{"actions": [{"add": {"index": "orders", "alias": "current"}}]}"#,
        #"POST /_aliases\#n{"actions": [{"remove": {"index": "old", "alias": "current"}}, {"add": {"index": "orders", "alias": "current"}}]}"#,
        #"POST /orders/_aliases/current\#n{"filter": {"term": {"status": "open"}}}"#,
        "POST /orders/_alias/current",
        #"POST /orders/_doc\#n{"actions": [{"remove_index": {"index": "orders"}}]}"#,
        #"POST /orders/_bulk\#n{"index": {"_id": "1"}}\#n{"actions": "remove_index"}"#,
        #"POST /orders/../orders/_doc\#n{"note": "remove_index"}"#
    ])
    func aliasAndDocumentWrites(request: String) {
        #expect(tier(request) == .write)
    }

    @Test("A combining mark after a path delimiter still cuts the path where the driver's URL does", arguments: [
        "POST /_search/../\u{301},*/_update_by_query?ignore_unavailable=true\n{\"script\": {\"source\": \"ctx.op = 'delete'\"}}",
        "POST /_search/..?\u{301}\n{}",
        "POST /_query/async#\u{301}\n{}",
        "POST /*,*\u{600}/_update_by_query#\u{301}/_search\n{}",
        "POST /audit/doc#\u{301}/_search\n{}"
    ])
    func markedPathIsNotARead(request: String) {
        #expect(tier(request) != .safe)
        #expect(refusal(request) != nil)
    }

    @Test("A marked path that deletes an index is not one document", arguments: [
        "DELETE /orders#\u{301}/_doc/1",
        "DELETE /orders?\u{301}/_doc/1",
        "DELETE /orders#\u{200D}/_doc/1",
        "DELETE /orders/_doc/..#\u{301}",
        "DELETE /orders/_doc/..?\u{301}",
        "DELETE /orders*\u{301}/_doc/1"
    ])
    func markedPathDeleteIsDestructive(request: String) {
        #expect(tier(request) == .destructive)
        #expect(refusal(request, externalAccess: .readWrite) != nil)
    }

    @Test("A name that holds a combining mark is read as a name")
    func accentedIndexName() {
        #expect(tier("GET /cafe\u{301}/_search") == .safe)
        #expect(tier("POST /cafe\u{301}/_search\n{}") == .safe)
        #expect(tier("DELETE /cafe\u{301}/_doc/1") == .write)
    }
}
