import Foundation

public enum SnowflakeQueryRequest {
    public enum StatementCount: Sendable, Equatable {
        // Explicit, so an account or user default of 0 cannot let a second statement run.
        case one
        case any
        case accountDefault
    }

    public static func body(
        sql: String,
        sequence: Int,
        submittedAt: Date,
        bindings: [String: [String: Any]] = [:],
        statements: StatementCount
    ) -> [String: Any] {
        var body: [String: Any] = [
            "sqlText": sql,
            "asyncExec": false,
            "sequenceId": sequence,
            "querySubmissionTime": Int(submittedAt.timeIntervalSince1970 * 1_000)
        ]
        if !bindings.isEmpty {
            body["bindings"] = bindings
        }
        switch statements {
        case .one: body["parameters"] = ["MULTI_STATEMENT_COUNT": 1]
        case .any: body["parameters"] = ["MULTI_STATEMENT_COUNT": 0]
        case .accountDefault: break
        }
        return body
    }
}
