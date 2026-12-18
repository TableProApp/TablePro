import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ResultPinningTests {
    @Test("A new execution replaces unpinned results and keeps pinned ones")
    @MainActor
    func replaceKeepsPinnedResults() {
        var display = TabDisplayState()
        let pinned = Self.makeResultSet(label: "kept", isPinned: true)
        let scratch = Self.makeResultSet(label: "scratch")
        display.resultSets = [pinned, scratch]
        display.activeResultSetId = scratch.id

        let fresh = Self.makeResultSet(label: "fresh")
        display.replaceUnpinnedResults(with: [fresh])

        #expect(display.resultSets.map(\.id) == [pinned.id, fresh.id])
        #expect(display.activeResultSetId == fresh.id)
    }

    @Test("A re-read takes its result's place, label and pin, and leaves the other results alone")
    @MainActor
    func rereadReplacesItsResultInPlace() {
        var display = TabDisplayState()
        let pinned = Self.makeResultSet(label: "users", isPinned: true)
        let middle = Self.makeResultSet(label: "Result 2")
        let last = Self.makeResultSet(label: "Result 3")
        display.resultSets = [pinned, middle, last]
        display.activeResultSetId = middle.id

        let reread = Self.makeResultSet(label: "fresh")
        display.replaceResult(middle.id, with: reread)
        let rereadPinned = Self.makeResultSet(label: "fresh")
        display.replaceResult(pinned.id, with: rereadPinned)

        #expect(display.resultSets.map(\.id) == [rereadPinned.id, reread.id, last.id])
        #expect(display.activeResultSetId == rereadPinned.id)
        #expect(reread.label == "Result 2" && !reread.isPinned)
        #expect(rereadPinned.label == "users" && rereadPinned.isPinned)
    }

    @Test("A re-read keeps the statement as it was run, so clearing a header sort brings back its own")
    @MainActor
    func rereadKeepsTheWrittenStatement() {
        var tab = QueryTab(title: "Query", query: "", tabType: .query)
        let written = "SELECT id FROM t ORDER BY id OFFSET 0 ROWS FETCH NEXT 10 ROWS ONLY"
        let sorted = "SELECT id FROM t ORDER BY [name] ASC OFFSET 0 ROWS FETCH NEXT 10 ROWS ONLY"
        let first = Self.makeResultSet(label: "Result 1")
        first.baseQuery = written
        tab.display.resultSets = [first]
        tab.display.activeResultSetId = first.id

        let bySort = Self.makeResultSet(label: "fresh")
        bySort.baseQuery = sorted
        tab.display.replaceResult(first.id, with: bySort)
        let byReload = Self.makeResultSet(label: "fresh")
        byReload.baseQuery = sorted
        tab.display.replaceResult(bySort.id, with: byReload)

        #expect(tab.resultRerun == .statement(sorted))
        #expect(tab.sortRerun == .statement(written))
    }

    @Test("A new execution never targets a pinned result when every result is pinned")
    @MainActor
    func replaceWhenAllResultsArePinned() {
        var display = TabDisplayState()
        let first = Self.makeResultSet(label: "first", isPinned: true)
        let second = Self.makeResultSet(label: "second", isPinned: true)
        display.resultSets = [first, second]
        display.activeResultSetId = second.id

        let fresh = Self.makeResultSet(label: "fresh")
        display.replaceUnpinnedResults(with: [fresh])

        #expect(display.resultSets.map(\.id) == [first.id, second.id, fresh.id])
        #expect(display.activeResultSetId == fresh.id)
        #expect(first.isPinned)
        #expect(second.isPinned)
    }

    @Test("A multi-statement execution appends every statement result after the pinned ones")
    @MainActor
    func replaceWithMultipleStatementResults() {
        var display = TabDisplayState()
        let pinned = Self.makeResultSet(label: "kept", isPinned: true)
        display.resultSets = [pinned, Self.makeResultSet(label: "scratch")]

        let first = Self.makeResultSet(label: "Result 1")
        let second = Self.makeResultSet(label: "Result 2")
        display.replaceUnpinnedResults(with: [first, second])

        #expect(display.resultSets.map(\.id) == [pinned.id, first.id, second.id])
        #expect(display.activeResultSetId == second.id)
    }

    @Test("Removing unpinned results keeps the pinned ones and reactivates the last")
    @MainActor
    func removeUnpinnedKeepsPinned() {
        var display = TabDisplayState()
        let pinned = Self.makeResultSet(label: "kept", isPinned: true)
        let scratch = Self.makeResultSet(label: "scratch")
        display.resultSets = [pinned, scratch]
        display.activeResultSetId = scratch.id

        display.removeUnpinnedResults()

        #expect(display.resultSets.map(\.id) == [pinned.id])
        #expect(display.activeResultSetId == pinned.id)
    }

    @Test("Clearing results keeps a pinned result and its rows")
    @MainActor
    func clearKeepsPinnedResultAndRows() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        let tabId = try #require(coordinator.tabManager.selectedTab?.id)
        let index = try #require(coordinator.tabManager.selectedTabIndex)

        let pinnedRows = TestFixtures.makeTableRows(rowCount: 3)
        let pinned = ResultSet(label: "kept", tableRows: pinnedRows)
        pinned.isPinned = true
        let scratch = ResultSet(label: "scratch", tableRows: TestFixtures.makeTableRows(rowCount: 7))

        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [pinned, scratch]
            tab.display.activeResultSetId = scratch.id
            tab.execution.lastExecutedAt = Date()
        }
        coordinator.setActiveTableRows(scratch.tableRows, for: tabId)

        coordinator.clearActiveQueryResults()

        let tab = try #require(coordinator.tabManager.selectedTab)
        #expect(tab.display.resultSets.map(\.id) == [pinned.id])
        #expect(tab.display.activeResultSetId == pinned.id)
        #expect(pinned.tableRows.rows.count == 3)
        #expect(coordinator.tabSessionRegistry.tableRows(for: tabId).rows.count == 3)
        #expect(tab.display.isResultsCollapsed == false)
    }

    @Test("Closing a pinned result is refused")
    @MainActor
    func closeRefusesPinnedResult() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let pinned = Self.makeResultSet(label: "kept", isPinned: true)
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [pinned]
            tab.display.activeResultSetId = pinned.id
        }

        coordinator.closeResultSet(id: pinned.id)

        #expect(coordinator.tabManager.selectedTab?.display.resultSets.map(\.id) == [pinned.id])
    }

    @Test("Closing the active result selects the one that takes its place")
    @MainActor
    func closeSelectsTheNeighbour() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        let results = try Self.seed(coordinator, labels: ["a", "b", "c", "d"], activeIndex: 1)

        coordinator.closeResultSet(id: results[1].id)

        let display = try #require(coordinator.tabManager.selectedTab?.display)
        #expect(display.resultSets.map(\.id) == [results[0].id, results[2].id, results[3].id])
        #expect(display.activeResultSet?.id == results[2].id)
    }

    @Test("Closing the last result selects the one before it")
    @MainActor
    func closeLastSelectsThePrevious() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        let results = try Self.seed(coordinator, labels: ["a", "b", "c"], activeIndex: 2)

        coordinator.closeResultSet(id: results[2].id)

        #expect(coordinator.tabManager.selectedTab?.display.activeResultSet?.id == results[1].id)
    }

    @Test("Closing a result that is not shown keeps the one that is")
    @MainActor
    func closeBackgroundResultKeepsActive() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        let results = try Self.seed(coordinator, labels: ["a", "b", "c"], activeIndex: 0)

        coordinator.closeResultSet(id: results[2].id)

        let display = try #require(coordinator.tabManager.selectedTab?.display)
        #expect(display.resultSets.map(\.id) == [results[0].id, results[1].id])
        #expect(display.activeResultSet?.id == results[0].id)
    }

    @Test("Close Others keeps the pinned results and shows the one it kept")
    @MainActor
    func closeOthersShowsTheKeptResult() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        let results = try Self.seed(coordinator, labels: ["a", "b", "c", "d"], activeIndex: 3, pinnedIndices: [0])

        coordinator.closeOtherResultSets(keeping: results[1].id)

        let display = try #require(coordinator.tabManager.selectedTab?.display)
        #expect(display.resultSets.map(\.id) == [results[0].id, results[1].id])
        #expect(display.activeResultSet?.id == results[1].id)
    }

    @Test("Closing the active result waits for the answer about its unsaved edits")
    @MainActor
    func closeAsksBeforeDroppingEdits() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        let results = try Self.seed(coordinator, labels: ["a", "b"], activeIndex: 1)
        Self.stageEdit(on: coordinator)
        coordinator.isShowingConfirmAlert = true

        coordinator.closeResultSet(id: results[1].id)
        coordinator.closeOtherResultSets(keeping: results[0].id)

        let display = try #require(coordinator.tabManager.selectedTab?.display)
        #expect(display.resultSets.map(\.id) == [results[0].id, results[1].id])
        #expect(coordinator.changeManager.hasChanges)
    }

    @Test("A table tab's rows cannot be closed as a result")
    @MainActor
    func tableTabRefusesClose() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        try coordinator.tabManager.addTableTab(tableName: "users")
        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let rows = Self.makeResultSet(label: "users")
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [rows]
            tab.display.activeResultSetId = rows.id
        }

        #expect(coordinator.canCloseActiveResultSet == false)
        #expect(coordinator.canStepActiveResultSet(by: 1) == false)
        coordinator.closeResultSet(id: rows.id)

        #expect(coordinator.tabManager.selectedTab?.display.resultSets.map(\.id) == [rows.id])
    }

    @Test("The View menu offers only the result steps and close that would do something")
    @MainActor
    func resultCommandsMatchWhatTheyWouldDo() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }
        _ = try Self.seed(coordinator, labels: ["a", "b", "c"], activeIndex: 0, pinnedIndices: [0])

        #expect(coordinator.canStepActiveResultSet(by: -1) == false)
        #expect(coordinator.canStepActiveResultSet(by: 1))
        #expect(coordinator.canCloseActiveResultSet == false)

        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let last = try #require(coordinator.tabManager.selectedTab?.display.resultSets.last)
        coordinator.tabManager.mutate(at: index) { $0.display.activeResultSetId = last.id }

        #expect(coordinator.canStepActiveResultSet(by: -1))
        #expect(coordinator.canStepActiveResultSet(by: 1) == false)
        #expect(coordinator.canCloseActiveResultSet)
    }

    @MainActor
    private static func seed(
        _ coordinator: MainContentCoordinator,
        labels: [String],
        activeIndex: Int,
        pinnedIndices: Set<Int> = []
    ) throws -> [ResultSet] {
        coordinator.tabManager.addTab(databaseName: "db")
        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let results = labels.enumerated().map { offset, label in
            makeResultSet(label: label, isPinned: pinnedIndices.contains(offset))
        }
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = results
            tab.display.activeResultSetId = results[activeIndex].id
        }
        return results
    }

    @MainActor
    private static func stageEdit(on coordinator: MainContentCoordinator) {
        coordinator.changeManager.configureForTable(
            tableName: "users",
            columns: ["id", "name"],
            primaryKeyColumns: ["id"],
            databaseType: .mysql,
            generatedColumns: [],
            triggerReload: false
        )
        coordinator.changeManager.recordCellChange(
            rowID: .existing(0),
            columnIndex: 1,
            columnName: "name",
            oldValue: "Alice",
            newValue: "Bob",
            originalRow: ["1", "Alice"]
        )
    }

    @Test("Toggling pin flips the flag on the addressed result")
    @MainActor
    func togglePinFlipsFlag() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let result = Self.makeResultSet(label: "Result")
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [result]
            tab.display.activeResultSetId = result.id
        }

        #expect(coordinator.isActiveResultSetPinned == false)
        coordinator.togglePinResultSet(id: result.id)
        #expect(result.isPinned)
        #expect(coordinator.isActiveResultSetPinned)

        coordinator.togglePinResultSet(id: result.id)
        #expect(result.isPinned == false)
    }

    @Test("Pinning moves the result in front of the unpinned ones")
    @MainActor
    func pinningMovesResultToTheFront() {
        var display = TabDisplayState()
        let first = Self.makeResultSet(label: "first")
        let second = Self.makeResultSet(label: "second")
        let third = Self.makeResultSet(label: "third")
        display.resultSets = [first, second, third]
        display.activeResultSetId = second.id

        display.togglePin(resultSetId: third.id)

        #expect(display.resultSets.map(\.id) == [third.id, first.id, second.id])
        #expect(third.isPinned)
        #expect(display.activeResultSetId == second.id)
    }

    @Test("Unpinning moves the result back behind the pinned ones")
    @MainActor
    func unpinningMovesResultBehindPinned() {
        var display = TabDisplayState()
        let kept = Self.makeResultSet(label: "kept", isPinned: true)
        let released = Self.makeResultSet(label: "released", isPinned: true)
        let scratch = Self.makeResultSet(label: "scratch")
        display.resultSets = [kept, released, scratch]

        display.togglePin(resultSetId: released.id)

        #expect(display.resultSets.map(\.id) == [kept.id, released.id, scratch.id])
        #expect(released.isPinned == false)
    }

    @Test("Toggling pin on an unknown result changes nothing")
    @MainActor
    func togglePinIgnoresUnknownResult() {
        var display = TabDisplayState()
        let result = Self.makeResultSet(label: "Result")
        display.resultSets = [result]
        display.activeResultSetId = result.id

        display.togglePin(resultSetId: UUID())

        #expect(display.resultSets.map(\.id) == [result.id])
        #expect(result.isPinned == false)
    }

    @Test("Pinning does not switch which result is active")
    @MainActor
    func pinningKeepsActiveResult() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        let tabId = try #require(coordinator.tabManager.selectedTab?.id)
        let index = try #require(coordinator.tabManager.selectedTabIndex)

        let first = ResultSet(label: "first", tableRows: TestFixtures.makeTableRows(rowCount: 3))
        let second = ResultSet(label: "second", tableRows: TestFixtures.makeTableRows(rowCount: 7))
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [first, second]
            tab.display.activeResultSetId = second.id
        }
        coordinator.setActiveTableRows(second.tableRows, for: tabId)

        coordinator.togglePinResultSet(id: first.id)

        let tab = try #require(coordinator.tabManager.selectedTab)
        #expect(tab.display.activeResultSetId == second.id)
        #expect(coordinator.tabSessionRegistry.tableRows(for: tabId).rows.count == 7)
    }

    @Test("The View menu and the result strip agree on when a result can be pinned")
    @MainActor
    func pinGatingMatchesTheStrip() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let result = Self.makeResultSet(label: "Result")

        for mode in [ResultsViewMode.data, .json, .chart, .structure] {
            coordinator.tabManager.mutate(at: index) { tab in
                tab.display.resultSets = [result]
                tab.display.activeResultSetId = result.id
                tab.display.resultsViewMode = mode
            }
            let tab = try #require(coordinator.tabManager.selectedTab)
            #expect(
                coordinator.canPinActiveResultSet
                    == ResultSetPolicy.canPin(tabType: tab.tabType, display: tab.display)
            )
        }
    }

    @Test("A single result can be pinned; a table tab result cannot")
    @MainActor
    func pinGating() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        #expect(coordinator.canPinActiveResultSet == false)

        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let result = Self.makeResultSet(label: "Result")
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [result]
            tab.display.activeResultSetId = result.id
        }
        #expect(coordinator.canPinActiveResultSet)

        try coordinator.tabManager.addTableTab(tableName: "users", databaseType: .mysql, databaseName: "db")
        let tableIndex = try #require(coordinator.tabManager.selectedTabIndex)
        let browsed = Self.makeResultSet(label: "users")
        coordinator.tabManager.mutate(at: tableIndex) { tab in
            tab.display.resultSets = [browsed]
            tab.display.activeResultSetId = browsed.id
        }
        #expect(coordinator.canPinActiveResultSet == false)
    }

    @Test("A tab holding a pinned result is not reusable")
    @MainActor
    func pinnedResultBlocksTabReuse() throws {
        let coordinator = Self.makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.tabManager.addTab(databaseName: "db")
        #expect(coordinator.isActiveTabReusable)

        let index = try #require(coordinator.tabManager.selectedTabIndex)
        let pinned = Self.makeResultSet(label: "kept", isPinned: true)
        coordinator.tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [pinned]
            tab.display.activeResultSetId = pinned.id
        }

        #expect(coordinator.isActiveTabReusable == false)
    }

    @Test("Reusing a tab for another table drops its result sets")
    @MainActor
    func replacingTabContentDropsResultSets() throws {
        let tabManager = QueryTabManager()
        tabManager.addTab(databaseName: "db")
        let index = try #require(tabManager.selectedTabIndex)
        let pinned = Self.makeResultSet(label: "orders", isPinned: true)
        tabManager.mutate(at: index) { tab in
            tab.display.resultSets = [pinned]
            tab.display.activeResultSetId = pinned.id
        }

        let replaced = try tabManager.replaceTabContent(
            tableName: "users", databaseType: .mysql, databaseName: "db"
        )

        #expect(replaced)
        let tab = try #require(tabManager.selectedTab)
        #expect(tab.display.resultSets.isEmpty)
        #expect(tab.display.activeResultSetId == nil)
    }

    @MainActor
    private static func makeResultSet(label: String, isPinned: Bool = false) -> ResultSet {
        let resultSet = ResultSet(label: label)
        resultSet.isPinned = isPinned
        return resultSet
    }

    @MainActor
    private static func makeCoordinator() -> MainContentCoordinator {
        MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "db"),
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState()
        )
    }
}
