import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
private final class StaticSearchReader: DatabaseSearchReading {
    func tables() async throws -> [DatabaseSearchTarget] { [] }

    func search(
        _ target: DatabaseSearchTarget,
        options: DatabaseSearchOptions
    ) async throws -> DatabaseSearchTableResult.Outcome {
        .noMatch
    }
}

@MainActor
struct DatabaseSearchResultOpeningTests {
    private func makeCoordinator() -> MainContentCoordinator {
        MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "shop"),
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState()
        )
    }

    @Test("Opening a result opens the table in a tab of its own, filtered to the matched columns, and keeps the search")
    func openingAResultOpensAFilteredTab() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: [EditorTabPayload] = []
        coordinator.openTabInNewWindow = { opened.append($0) }

        let email = TableFilter(columnName: "email", filterOperator: .contains, value: "ada")
        let name = TableFilter(columnName: "name", filterOperator: .contains, value: "ada")
        let result = DatabaseSearchTableResult(
            target: DatabaseSearchTarget(name: "customers", schema: "sales"),
            outcome: .matched(DatabaseSearchMatch(
                searchedFilters: [email, name], matchedFilters: [email], rowCount: 3, isCapped: false
            ))
        )
        let session = DatabaseSearchSession(
            launch: DatabaseSearchLaunchRequest(database: "archive", schema: nil),
            scopeDescription: "",
            caseMatching: .engine(.caseFoldFunction),
            reader: StaticSearchReader()
        )
        coordinator.databaseSearchSession = session

        coordinator.openDatabaseSearchResult(result, in: session)

        #expect(coordinator.databaseSearchSession === session)
        #expect(opened.count == 1)
        let payload = opened.first
        #expect(payload?.tabType == .table)
        #expect(payload?.tableName == "customers")
        #expect(payload?.schemaName == "sales")
        #expect(payload?.databaseName == "archive")
        #expect(payload?.forcesNewTab == true)
        #expect(payload?.initialFilterState?.applied?.filters == [email])
        #expect(payload?.initialFilterState?.filterLogicMode == .or)
    }

    @Test("A result without a match opens nothing")
    func failedResultOpensNothing() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: [EditorTabPayload] = []
        coordinator.openTabInNewWindow = { opened.append($0) }
        let session = DatabaseSearchSession(
            launch: DatabaseSearchLaunchRequest(database: "shop", schema: nil),
            scopeDescription: "",
            caseMatching: .engine(.caseFoldFunction),
            reader: StaticSearchReader()
        )

        coordinator.openDatabaseSearchResult(
            DatabaseSearchTableResult(target: DatabaseSearchTarget(name: "t", schema: nil), outcome: .failed("x")),
            in: session
        )

        #expect(opened.isEmpty)
    }

    @Test("Reopening the search on the same database keeps its session, another scope starts a new one")
    func sessionIsKeptPerScope() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let first = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "shop", schema: nil), followsBrowsedDatabase: false)
        let again = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "shop", schema: nil), followsBrowsedDatabase: false)
        let other = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "shop", schema: "sales"), followsBrowsedDatabase: false)

        #expect(first === again)
        #expect(first !== other)
        #expect(coordinator.databaseSearchSession === other)
    }

    @Test("A scoped launch from the sidebar keeps the value and options already typed")
    func scopedLaunchKeepsTheTypedValue() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let first = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "shop", schema: nil), followsBrowsedDatabase: false)
        first.options.term = "ada"
        first.options.matchMode = .exact
        let scoped = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "shop", schema: "sales"), followsBrowsedDatabase: false)

        #expect(scoped.options.term == "ada")
        #expect(scoped.options.matchMode == .exact)
    }

    @Test("An idle search follows the window's database, one with a value stays where it was")
    func navigatorSessionFollowsTheDatabaseOnlyWhileIdle() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }
        let browsed = coordinator.browseDatabaseName

        // A navigator search made while the window browsed archive.
        let idle = coordinator.databaseSearchSession(
            for: DatabaseSearchLaunchRequest(database: "archive", schema: nil),
            followsBrowsedDatabase: true
        )
        let followed = coordinator.searchNavigatorSession()
        #expect(followed !== idle)
        #expect(followed.launch.database == browsed)

        let typed = coordinator.databaseSearchSession(for: DatabaseSearchLaunchRequest(database: "archive", schema: nil), followsBrowsedDatabase: false)
        typed.options.term = "ada"
        #expect(coordinator.searchNavigatorSession() === typed)
    }

    @Test("Search on another database's sidebar row stays on that database while the field is still empty")
    func scopedLaunchStaysOnItsDatabase() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.openDatabaseSearch(database: "archive", schema: nil)
        let shown = coordinator.searchNavigatorSession()

        #expect(shown.launch.database == "archive")
        #expect(shown === coordinator.databaseSearchSession)
    }
}
