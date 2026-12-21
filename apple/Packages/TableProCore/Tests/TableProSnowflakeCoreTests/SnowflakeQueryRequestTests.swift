import Foundation
import TableProSnowflakeCore
import Testing

struct SnowflakeQueryRequestTests {
    private func statementCount(_ body: [String: Any]) -> Int? {
        (body["parameters"] as? [String: Int])?["MULTI_STATEMENT_COUNT"]
    }

    @Test("A single statement is held to one, whether or not values are bound to it")
    func singleStatementSendsOne() throws {
        let plain = SnowflakeQueryRequest.body(
            sql: "SELECT 1; DROP TABLE t", sequence: 1, submittedAt: Date(), statements: .one
        )
        let bound = SnowflakeQueryRequest.body(
            sql: "SELECT ?",
            sequence: 2,
            submittedAt: Date(),
            bindings: ["1": ["type": "TEXT", "value": "a"]],
            statements: .one
        )

        #expect(statementCount(plain) == 1)
        #expect(statementCount(bound) == 1)
        let bindings = try #require(bound["bindings"] as? [String: [String: String]])
        #expect(bindings == ["1": ["type": "TEXT", "value": "a"]])
    }

    @Test("A text of several statements sends 0, and any other leaves the count to the account")
    func otherCounts() {
        let several = SnowflakeQueryRequest.body(
            sql: "SELECT 1; SELECT 2", sequence: 1, submittedAt: Date(), statements: .any
        )
        let unstated = SnowflakeQueryRequest.body(
            sql: "SELECT 1", sequence: 1, submittedAt: Date(), statements: .accountDefault
        )

        #expect(statementCount(several) == 0)
        #expect(unstated["parameters"] == nil)
        #expect(unstated["bindings"] == nil)
    }

    @Test("The text, the sequence and the submission time in milliseconds are sent as given")
    func textAndSequence() {
        let body = SnowflakeQueryRequest.body(
            sql: "SELECT 1;", sequence: 7, submittedAt: Date(timeIntervalSince1970: 1.5), statements: .one
        )

        #expect(body["sqlText"] as? String == "SELECT 1;")
        #expect(body["sequenceId"] as? Int == 7)
        #expect(body["querySubmissionTime"] as? Int == 1_500)
        #expect(body["asyncExec"] as? Bool == false)
    }
}
