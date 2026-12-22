//
//  DatabaseTreeClickActionTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

extension GlobalStateSuites {
    // #5301: selecting a row and opening it are two things, on the real outline.
    @MainActor
    struct DatabaseTreeClickActionTests {
        @MainActor
        private final class Fixture {
            let main: MainContentCoordinator
            let tree = DatabaseTreeOutlineCoordinator()
            let outlineView = NSOutlineView()
            let windowState: WindowSidebarState
            let users = Fixture.node("users")
            let orders = Fixture.node("orders")
            private let suite: EphemeralDefaults

            init() throws {
                suite = try EphemeralDefaults()
                let connection = TestFixtures.makeConnection(database: "app.db", type: .sqlite)
                // Connected, so opening a row in the browsed database switches nothing.
                let driver = MockDatabaseDriver(connection: connection)
                var session = ConnectionSession(connection: connection, driver: driver)
                session.status = .connected
                session.browseDatabase = "app.db"
                DatabaseManager.shared.injectSession(session, for: connection.id)
                main = MainContentCoordinator(
                    connection: connection,
                    tabManager: QueryTabManager(),
                    toolbarState: ConnectionToolbarState()
                )
                windowState = WindowSidebarState(connectionId: connection.id, defaults: suite.defaults)
                outlineView.addTableColumn(NSTableColumn(identifier: NSUserInterfaceItemIdentifier("Objects")))
                outlineView.allowsMultipleSelection = true
                tree.connectionId = connection.id
                tree.databaseType = connection.type
                tree.windowState = windowState
                tree.mainCoordinator = main
                tree.childrenCache = ["": [users, orders]]
                tree.nodeCache = [users.id: users, orders.id: orders]
                outlineView.dataSource = tree
                outlineView.delegate = tree
                tree.attach(outlineView: outlineView)
                outlineView.reloadData()
            }

            func tearDown() {
                main.teardown()
                DatabaseManager.shared.removeSession(for: main.connectionId)
            }

            static func node(_ name: String) -> DatabaseTreeNode {
                let table = TestFixtures.makeTableInfo(name: name)
                let ref = DatabaseTreeTableRef(database: "app.db", schema: nil, table: table)
                return DatabaseTreeNode(id: name, kind: .table(ref))
            }

            func show(_ nodes: [DatabaseTreeNode]) {
                tree.childrenCache = ["": nodes]
                for node in nodes { tree.nodeCache[node.id] = node }
                outlineView.reloadData()
            }

            func select(_ node: DatabaseTreeNode, extending: Bool = false) {
                outlineView.selectRowIndexes(
                    IndexSet(integer: outlineView.row(forItem: node)), byExtendingSelection: extending
                )
            }

            var openTables: [String?] { main.tabManager.tabs.map(\.tableContext.tableName) }
            var selectedNames: Set<String> { Set(windowState.selectedTables.map(\.table.name)) }
        }

        @Test("Select Only publishes the row and opens nothing until the primary action",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func selectOnlyWaitsForThePrimaryAction() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }

            fixture.select(fixture.users)
            #expect(fixture.selectedNames == ["users"], "Commands need the selection at once")
            fixture.select(fixture.orders)
            #expect(fixture.selectedNames == ["orders"])

            // The first open to land is Return's, so an open either click had queued would be ahead of it.
            fixture.tree.performPrimaryAction()
            try await waitUntil { !fixture.openTables.isEmpty }
            #expect(fixture.openTables == ["orders"])
            #expect(fixture.main.tabManager.selectedTab?.isPreview == false)
        }

        @Test("Open in Preview Tab opens the row in a tab the next click reuses",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func previewReusesTheTab() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }

            fixture.select(fixture.users)
            #expect(fixture.selectedNames == ["users"], "The selection does not wait for the open")
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == true)

            fixture.select(fixture.orders)
            try await waitUntil { fixture.openTables == ["orders"] }
        }

        @Test("Open in New Tab opens the row in a tab that stays",
              .appSettings { $0.tabs.tableClickAction = .openInNewTab })
        func newTabStays() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }

            fixture.select(fixture.users)
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == false)
        }

        @Test("Extending the selection publishes the batch and opens nothing more",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func extendingOpensNothing() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }

            fixture.select(fixture.users)
            try await waitUntil { fixture.openTables == ["users"] }
            fixture.select(fixture.orders, extending: true)

            #expect(fixture.selectedNames == ["users", "orders"])
            #expect(fixture.windowState.selectedRowCount == 2)
            #expect(fixture.openTables == ["users"])
        }

        @Test("A pick outside the browsed database keeps its own row when the list is drawn again",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func pickKeepsItsDatabase() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let table = TestFixtures.makeTableInfo(name: "orders")
            let browsed = DatabaseTreeNode(
                id: "browsed", kind: .table(DatabaseTreeTableRef(database: "app.db", schema: nil, table: table))
            )
            let other = DatabaseTreeNode(
                id: "other", kind: .table(DatabaseTreeTableRef(database: "archive", schema: nil, table: table))
            )
            fixture.show([browsed, other])

            fixture.select(other)
            fixture.tree.noteShapeChange()
            fixture.tree.syncSelectionToModel()

            #expect(fixture.outlineView.item(atRow: fixture.outlineView.selectedRow) as? DatabaseTreeNode === other)
        }

        @Test("Return on a row highlighted for the tab in front picks that row, not the last one clicked",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func returnPicksTheHighlightedRow() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.select(fixture.users)
            let orders = try #require(fixture.orders.tableRef)
            fixture.windowState.selectTables([orders])
            fixture.tree.noteShapeChange()
            fixture.tree.syncSelectionToModel()
            #expect(fixture.outlineView.selectedRow == fixture.outlineView.row(forItem: fixture.orders))

            fixture.tree.performPrimaryAction()
            #expect(fixture.selectedNames == ["orders"])
            try await waitUntil { !fixture.openTables.isEmpty }
            #expect(fixture.selectedNames == ["orders"])
        }

        @Test("A pick in one schema never spreads to the same name in another",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func pickKeepsItsSchema() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let table = TestFixtures.makeTableInfo(name: "orders")
            let sales = DatabaseTreeNode(
                id: "sales", kind: .table(DatabaseTreeTableRef(database: "app.db", schema: "sales", table: table))
            )
            let audit = DatabaseTreeNode(
                id: "audit", kind: .table(DatabaseTreeTableRef(database: "app.db", schema: "audit", table: table))
            )
            fixture.show([sales, audit])

            fixture.select(audit)
            fixture.tree.noteShapeChange()
            fixture.tree.syncSelectionToModel()

            #expect(fixture.outlineView.selectedRowIndexes == [fixture.outlineView.row(forItem: audit)])
        }

        @Test("Open in New Tab keeps a table's tab that was left as a preview",
              .appSettings { $0.tabs.tableClickAction = .openInNewTab })
        func newTabKeepsAnExistingPreview() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            try fixture.main.tabManager.addTableTab(
                tableName: "users", databaseType: .sqlite, databaseName: "app.db", isPreview: true
            )

            fixture.select(fixture.users)

            try await waitUntil { fixture.main.tabManager.selectedTab?.isPreview == false }
            #expect(fixture.openTables == ["users"])
        }

        @Test("A picked table whose row loads later is highlighted when it arrives",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func pickWaitsForItsRow() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let table = TestFixtures.makeTableInfo(name: "orders")
            let nodes = ["app.db", "archive"].map { database in
                DatabaseTreeNode(
                    id: database, kind: .table(DatabaseTreeTableRef(database: database, schema: nil, table: table))
                )
            }
            fixture.windowState.pick(tables: Set(nodes.compactMap(\.tableRef)), rowCount: 2)
            fixture.tree.nodeCache = [:]
            fixture.show([nodes[0]])
            fixture.tree.syncSelectionToModel()

            fixture.show(nodes)
            fixture.tree.syncSelectionToModel()

            #expect(fixture.outlineView.selectedRowIndexes == [0, 1])
        }

        @Test("A picked Redis database keeps its highlight once the session moves there",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func redisPickSurvivesTheSwitch() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.tree.databaseType = .redis
            let table = TestFixtures.makeTableInfo(name: "db3")
            func row(browsing database: String) -> DatabaseTreeNode {
                let ref = DatabaseTreeTableRef(database: database, schema: nil, table: table)
                return DatabaseTreeNode(id: "db3-\(database)", kind: .table(ref))
            }
            let picked = row(browsing: "0")
            fixture.show([picked])
            fixture.select(picked)

            fixture.tree.nodeCache = [:]
            fixture.show([row(browsing: "3")])
            fixture.tree.noteShapeChange()
            fixture.tree.syncSelectionToModel()

            #expect(fixture.outlineView.selectedRowIndexes == [0])
        }

        @Test("Open in New Tab gives each Redis database its own tab",
              .appSettings { $0.tabs.tableClickAction = .openInNewTab })
        func redisDatabasesKeepTheirTabs() {
            let main = MainContentCoordinator(
                connection: TestFixtures.makeConnection(database: "0", type: .redis),
                tabManager: QueryTabManager(),
                toolbarState: ConnectionToolbarState()
            )
            defer { main.teardown() }

            main.openTableTab("db0")
            main.openTableTab("db1")

            #expect(main.tabManager.tabs.map(\.tableContext.tableName) == ["db0", "db1"])
        }

        // Changing navigator and back builds the list again, while the window keeps its selection.
        @Test("A pick outside the browsed database keeps its own row in a list built again",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func pickSurvivesANewList() throws {
            let first = try Fixture()
            defer { first.tearDown() }
            let table = TestFixtures.makeTableInfo(name: "orders")
            let archived = DatabaseTreeTableRef(database: "archive", schema: nil, table: table)
            let nodes = [
                DatabaseTreeNode(
                    id: "browsed", kind: .table(DatabaseTreeTableRef(database: "app.db", schema: nil, table: table))
                ),
                DatabaseTreeNode(id: "other", kind: .table(archived)),
            ]
            first.show(nodes)
            first.select(nodes[1])

            let second = try Fixture()
            defer { second.tearDown() }
            second.tree.windowState = first.windowState
            second.show(nodes)
            second.tree.syncSelectionToModel()

            #expect(first.windowState.selectedTables == [archived])
            #expect(second.outlineView.selectedRowIndexes == [1])
        }
    }
}
