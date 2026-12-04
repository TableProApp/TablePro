import Foundation
import Testing

@testable import TablePro

extension GlobalStateSuites {
    // Query parameters are on for every case, so the run paths answer to the shipped default, not the machine's.
    @Suite(.appSettings { $0.editor.queryParametersEnabled = true })
    @MainActor
    struct QueryParameterDetectionTests {
        @Test(
            "Only SQL reads :name as a bind parameter",
            arguments: [
                (DatabaseType.mysql, true), (.postgresql, true), (.sqlite, true),
                (.elasticsearch, false), (.typesense, false), (.weaviate, false), (.qdrant, false), (.mongodb, false),
                (.redis, false), (.etcd, false), (.memcached, false), (.surrealdb, false), (.kafka, false)
            ]
        )
        func onlySQLBindsNamedParameters(type: DatabaseType, binds: Bool) {
            let harness = QueryTabHarness(type: type, query: "")
            defer { harness.tearDown() }
            #expect(harness.coordinator.bindsNamedParameters == binds)
        }

        @Test("A field query in an Elasticsearch URL runs instead of asking for a parameter")
        func elasticsearchFieldQueryRuns() throws {
            let query = "GET /products/_search?q=name:lamp"
            let harness = QueryTabHarness(type: .elasticsearch, query: query)
            defer { harness.tearDown() }

            #expect(harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))

            let tab = try #require(harness.tabManager.tabs.first)
            #expect(tab.content.queryParameters.isEmpty)
            #expect(!tab.content.isParameterPanelVisible)
        }

        @Test("A SQL :name still opens the parameter panel before anything runs")
        func sqlParameterOpensPanel() throws {
            let query = "SELECT * FROM products WHERE name = :name"
            let harness = QueryTabHarness(type: .mysql, query: query)
            defer { harness.tearDown() }

            #expect(!harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))

            let tab = try #require(harness.tabManager.tabs.first)
            #expect(tab.content.queryParameters.map(\.name) == ["name"])
            #expect(tab.content.isParameterPanelVisible)
        }

        @Test("A tab restored with its parameter panel open runs on the first press")
        func restoredOpenPanelRunsAtOnce() throws {
            let query = "SELECT * FROM products WHERE id > :min"
            var saved = QueryTab(title: "Query", query: query, tabType: .query)
            saved.content.queryParameters = [QueryParameter(name: "min", value: "0")]
            saved.content.isParameterPanelVisible = true
            let encoded = try JSONEncoder().encode(saved.toPersistedTab())
            let restored = QueryTab(from: try JSONDecoder().decode(PersistedTab.self, from: encoded), defaultPageSize: 1_000)
            let harness = QueryTabHarness(type: .mysql, tab: restored)
            defer { harness.tearDown() }

            #expect(harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))
        }

        @Test("A restored tab whose panel is closed but whose parameters have values runs on the first press")
        func restoredClosedPanelWithValuesRunsAtOnce() throws {
            let query = "SELECT * FROM products WHERE id > :min"
            var saved = QueryTab(title: "Query", query: query, tabType: .query)
            saved.content.queryParameters = [QueryParameter(name: "min", value: "0")]
            saved.content.isParameterPanelVisible = false
            let encoded = try JSONEncoder().encode(saved.toPersistedTab())
            let restored = QueryTab(from: try JSONDecoder().decode(PersistedTab.self, from: encoded), defaultPageSize: 1_000)
            let harness = QueryTabHarness(type: .mysql, tab: restored)
            defer { harness.tearDown() }

            #expect(harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))
            let tab = try #require(harness.tabManager.tabs.first)
            #expect(!tab.content.isParameterPanelVisible)
        }

        @Test("A restored tab whose only parameter is explicitly NULL runs on the first press")
        func restoredClosedPanelNullParameterRunsAtOnce() throws {
            let query = "SELECT * FROM products WHERE note = :note"
            var saved = QueryTab(title: "Query", query: query, tabType: .query)
            saved.content.queryParameters = [QueryParameter(name: "note", value: "", type: .string, isNull: true)]
            saved.content.isParameterPanelVisible = false
            let encoded = try JSONEncoder().encode(saved.toPersistedTab())
            let restored = QueryTab(from: try JSONDecoder().decode(PersistedTab.self, from: encoded), defaultPageSize: 1_000)
            let harness = QueryTabHarness(type: .mysql, tab: restored)
            defer { harness.tearDown() }

            #expect(harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))
        }

        @Test("A restored tab with a missing parameter value still opens the panel first")
        func restoredClosedPanelMissingValueOpensPanel() throws {
            let query = "SELECT * FROM products WHERE id > :min"
            var saved = QueryTab(title: "Query", query: query, tabType: .query)
            saved.content.queryParameters = [QueryParameter(name: "min", value: "")]
            saved.content.isParameterPanelVisible = false
            let encoded = try JSONEncoder().encode(saved.toPersistedTab())
            let restored = QueryTab(from: try JSONDecoder().decode(PersistedTab.self, from: encoded), defaultPageSize: 1_000)
            let harness = QueryTabHarness(type: .mysql, tab: restored)
            defer { harness.tearDown() }

            #expect(!harness.coordinator.runStatement(query, sourceOffset: 0, onTab: harness.coordinator.commandTabId))
            let tab = try #require(harness.tabManager.tabs.first)
            #expect(tab.content.isParameterPanelVisible)
        }
    }
}

// A coordinator with one query tab selected and no session behind it.
@MainActor
private struct QueryTabHarness {
    let coordinator: MainContentCoordinator
    let tabManager: QueryTabManager

    init(type: DatabaseType, query: String) {
        self.init(type: type, tab: QueryTab(title: "Query", query: query, tabType: .query))
    }

    init(type: DatabaseType, tab: QueryTab) {
        tabManager = QueryTabManager()
        coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(type: type),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id
    }

    func tearDown() {
        coordinator.cancelAllQueryTasks()
        coordinator.teardown()
    }
}
