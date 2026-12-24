import Foundation
@testable import TablePro
import Testing

@MainActor
struct TableHealthFindingsPaneTests {
    private func content(
        _ listState: TableHealthListState,
        tryAgain: @escaping @MainActor () -> Void = {},
        showIgnored: @escaping @MainActor () -> Void = {}
    ) throws -> StatePaneContent {
        StatePaneContent(try #require(
            TableHealthFindingsPane.state(for: listState, tryAgain: tryAgain, showIgnored: showIgnored)
        ))
    }

    @Test("A check that could not run says why and offers Try Again")
    func failedCheck() throws {
        var attempts = 0
        let pane = try content(.failed("permission denied"), tryAgain: { attempts += 1 })

        #expect(pane.title == String(localized: "Couldn't Run the Check"))
        #expect(pane.message == "permission denied")
        #expect(pane.primary?.title == String(localized: "Try Again"))
        pane.primary?.perform()
        #expect(attempts == 1)
    }

    @Test("Failed checks offer Try Again first, and Show Ignored only when findings are hidden")
    func someChecksFailed() throws {
        let plain = try content(.someChecksFailed(failed: 2, hiddenIgnored: 0))
        #expect(plain.primary?.title == String(localized: "Try Again"))
        #expect(plain.secondary.isEmpty)

        var shown = 0
        let hidden = try content(.someChecksFailed(failed: 2, hiddenIgnored: 3), showIgnored: { shown += 1 })
        #expect(hidden.actions.map(\.title) == [String(localized: "Try Again"), String(localized: "Show Ignored")])
        #expect(hidden.message?.contains("3") == true)
        hidden.secondary.first?.perform()
        #expect(shown == 1)
    }

    @Test("Rows and a search with no match have no state of their own")
    func noState() {
        #expect(TableHealthFindingsPane.state(for: .rows, tryAgain: {}, showIgnored: {}) == nil)
        #expect(TableHealthFindingsPane.state(for: .noResults, tryAgain: {}, showIgnored: {}) == nil)
    }
}
