//
//  QueryCommandAvailabilityTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct QueryCommandAvailabilityTests {
    // Redis has no planner. It used to answer Explain with `DEBUG OBJECT`, which Redis 7 refuses by default.
    @Test("Redis declares no plan, so Explain is not offered")
    func redisOffersNoExplain() {
        #expect(DatabaseType.redis.explainVariants.isEmpty)
        #expect(!QueryCommandAvailability.canExplain(
            isConnected: true,
            hasQueryText: true,
            isExecuting: false,
            supportsExplain: !DatabaseType.redis.explainVariants.isEmpty
        ))
    }

    @Test("Explain needs a session, a statement, an idle tab and a declared variant")
    func canExplainTruthTable() {
        for isConnected in [true, false] {
            for hasQueryText in [true, false] {
                for isExecuting in [true, false] {
                    for supportsExplain in [true, false] {
                        let expected = isConnected && hasQueryText && !isExecuting && supportsExplain
                        #expect(
                            QueryCommandAvailability.canExplain(
                                isConnected: isConnected,
                                hasQueryText: hasQueryText,
                                isExecuting: isExecuting,
                                supportsExplain: supportsExplain
                            ) == expected
                        )
                    }
                }
            }
        }
    }

    struct RunHintCase: Sendable, CustomTestStringConvertible {
        let isConnected: Bool
        let hasQueryText: Bool
        let isExecuting: Bool
        let expected: String
        var testDescription: String { expected }
    }

    // A running query outranks an empty editor, and an empty editor outranks a dropped connection.
    @Test("Run's tooltip says why it is dim, one reason at a time", arguments: [
        RunHintCase(isConnected: true, hasQueryText: true, isExecuting: false, expected: "Run Query"),
        RunHintCase(
            isConnected: true, hasQueryText: true, isExecuting: true,
            expected: "Run Query\nA query is already running."
        ),
        RunHintCase(
            isConnected: false, hasQueryText: false, isExecuting: true,
            expected: "Run Query\nA query is already running."
        ),
        RunHintCase(
            isConnected: true, hasQueryText: false, isExecuting: false,
            expected: "Run Query\nThere is nothing to run yet."
        ),
        RunHintCase(
            isConnected: false, hasQueryText: false, isExecuting: false,
            expected: "Run Query\nThere is nothing to run yet."
        ),
        RunHintCase(
            isConnected: false, hasQueryText: true, isExecuting: false,
            expected: "Run Query\nThis connection is not available."
        ),
    ])
    func runHint(_ hintCase: RunHintCase) {
        let hint = QueryCommandAvailability.runHint(
            base: "Run Query",
            isConnected: hintCase.isConnected,
            hasQueryText: hintCase.hasQueryText,
            isExecuting: hintCase.isExecuting
        )
        #expect(hint == hintCase.expected)
    }

    // A batch whose COMMIT is on the wire cannot be stopped, so Stop dims and says why; idle or stoppable, it does not.
    @Test("Stop's tooltip names the committing batch and nothing else")
    func stopHint() {
        let committing = QueryCommandAvailability.stopHint(base: "Stop Query", isExecuting: true, isStoppable: false)
        let running = QueryCommandAvailability.stopHint(base: "Stop Query", isExecuting: true, isStoppable: true)
        let idle = QueryCommandAvailability.stopHint(base: "Stop Query", isExecuting: false, isStoppable: false)

        #expect(committing == "Stop Query\nThe batch is committing and cannot be stopped.")
        #expect(running == "Stop Query")
        #expect(idle == "Stop Query")
    }
}
