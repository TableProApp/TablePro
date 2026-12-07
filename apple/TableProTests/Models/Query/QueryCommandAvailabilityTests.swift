//
//  QueryCommandAvailabilityTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct QueryCommandAvailabilityTests {
    @Test("A connected tab with text can explain, format and favorite")
    func liveTab() {
        let commands = Self.make()

        #expect(commands.canExplain)
        #expect(commands.canFormat)
        #expect(commands.canSaveAsFavorite)
    }

    @Test("An empty editor offers nothing to explain, format or favorite")
    func emptyEditor() {
        let commands = Self.make(hasQueryText: false)

        #expect(commands.canExplain == false)
        #expect(commands.canFormat == false)
        #expect(commands.canSaveAsFavorite == false)
    }

    /// Formatting rewrites text the reader already has. Gating it on the session made the one
    /// command that needs no server unavailable exactly when the server was the problem.
    @Test("Format and Favorite do not wait for a session")
    func formatIgnoresTheSession() {
        let commands = Self.make(isConnected: false)

        #expect(commands.canFormat)
        #expect(commands.canSaveAsFavorite)
        #expect(commands.canExplain == false)
    }

    @Test("An engine that cannot explain does not offer Explain")
    func noExplainVariants() {
        let commands = Self.make(explainVariants: [])

        #expect(commands.canExplain == false)
        #expect(commands.explainHint.contains("does not explain"))
    }

    @Test("A language with no formatter does not offer Format, and says why")
    func noFormatter() {
        let commands = Self.make(supportsFormatting: false)

        #expect(commands.canFormat == false)
        #expect(commands.formatHint.contains("no formatter"))
        #expect(commands.canExplain)
    }

    /// Redis has no planner. It used to answer Explain with `DEBUG OBJECT`, which describes a stored
    /// value rather than a statement and which Redis 7 refuses by default.
    @Test("Redis declares no plan, so its bar does not offer Explain")
    func redisOffersNoExplain() {
        #expect(DatabaseType.redis.explainVariants.isEmpty)
        #expect(Self.make(explainVariants: DatabaseType.redis.explainVariants).canExplain == false)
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

    /// The bar and the Query menu read the same rule, so the bar's own answer has to be that rule.
    @Test("The bar's Explain is the shared rule, with a declared variant standing for support")
    func barExplainIsTheSharedRule() {
        let variant = ExplainVariant(id: "plain", label: "Explain", sqlPrefix: "EXPLAIN")
        for isConnected in [true, false] {
            for hasQueryText in [true, false] {
                for isExecuting in [true, false] {
                    for variants in [[variant], []] {
                        let commands = Self.make(
                            isConnected: isConnected,
                            hasQueryText: hasQueryText,
                            isExecuting: isExecuting,
                            explainVariants: variants
                        )
                        let shared = QueryCommandAvailability.canExplain(
                            isConnected: isConnected,
                            hasQueryText: hasQueryText,
                            isExecuting: isExecuting,
                            supportsExplain: !variants.isEmpty
                        )
                        #expect(commands.canExplain == shared)
                    }
                }
            }
        }
    }

    /// A dimmed control that does not say why is the one thing a reader cannot act on.
    @Test("A blocked command says why in its hint")
    func hintsExplainWhyBlocked() {
        #expect(Self.make(hasQueryText: false).explainHint.contains("nothing to run"))
        #expect(Self.make(isExecuting: true).explainHint.contains("already running"))
        #expect(Self.make(isConnected: false).explainHint.contains("not available"))
        #expect(Self.make(hasQueryText: false).formatHint.contains("nothing to format"))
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

    private static func make(
        isConnected: Bool = true,
        hasQueryText: Bool = true,
        isExecuting: Bool = false,
        explainVariants: [ExplainVariant] = [ExplainVariant(id: "plain", label: "Explain", sqlPrefix: "EXPLAIN")],
        supportsFormatting: Bool = true
    ) -> QueryCommandAvailability {
        QueryCommandAvailability(
            isConnected: isConnected,
            hasQueryText: hasQueryText,
            isExecuting: isExecuting,
            explainVariants: explainVariants,
            supportsFormatting: supportsFormatting,
            shortcutHint: { label, _ in label }
        )
    }
}
