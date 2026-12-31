//
//  DatabaseTreeClickActionTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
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

    // Return and Down in the window's filter field, on the real outline.
    @MainActor
    struct SidebarFilterFirstMatchTests {
        @MainActor
        private final class Fixture {
            let connection: DatabaseConnection
            let driver: MockDatabaseDriver
            let main: MainContentCoordinator
            let tree = DatabaseTreeOutlineCoordinator()
            let outlineView = DatabaseTreeNSOutlineView()
            let windowState: WindowSidebarState
            let sidebarState: SharedSidebarState
            let container = SidebarContainerViewController()
            let window: NSWindow
            let field: NSSearchField
            private let suite: EphemeralDefaults

            init(type: DatabaseType = .sqlite, database: String = "app.db") throws {
                suite = try EphemeralDefaults()
                connection = TestFixtures.makeConnection(database: database, type: type)
                driver = MockDatabaseDriver(connection: connection)
                var session = ConnectionSession(connection: connection, driver: driver)
                session.status = .connected
                session.browseDatabase = database
                DatabaseManager.shared.injectSession(session, for: connection.id)
                main = MainContentCoordinator(
                    connection: connection,
                    tabManager: QueryTabManager(),
                    toolbarState: ConnectionToolbarState()
                )
                windowState = WindowSidebarState(connectionId: connection.id, defaults: suite.defaults)
                sidebarState = SharedSidebarState.forConnection(connection.id)

                let pane = NSViewController()
                pane.view = SidebarOutlineScaffold.makeScrollView(
                    outlineView: outlineView,
                    configuration: SidebarOutlineScaffold.Configuration(
                        columnIdentifier: "DatabaseTreeColumn",
                        allowsMultipleSelection: true,
                        rowSizePreference: .medium
                    )
                )
                tree.connectionId = connection.id
                tree.databaseType = type
                tree.windowState = windowState
                tree.sidebarState = sidebarState
                tree.mainCoordinator = main
                tree.activeDatabase = database
                outlineView.dataSource = tree
                outlineView.delegate = tree
                outlineView.primaryActionTarget = tree
                tree.attach(outlineView: outlineView)

                window = NSWindow(
                    contentRect: NSRect(x: 0, y: 0, width: 280, height: 600),
                    styleMask: [.titled],
                    backing: .buffered,
                    defer: false
                )
                window.isReleasedWhenClosed = false
                window.contentView = container.view
                container.updateSidebarState(sidebarState)
                container.show(pane)
                field = try #require(container.view.firstDescendant(of: NSSearchField.self))
            }

            func tearDown() {
                _ = window.makeFirstResponder(nil)
                container.updateSidebarState(nil)
                outlineView.dataSource = nil
                outlineView.delegate = nil
                window.contentView = nil
                main.teardown()
                SharedSidebarState.removeConnection(connection.id)
                DatabaseManager.shared.removeSession(for: connection.id)
            }

            func show(_ nodes: [DatabaseTreeNode], children: [CatalogName: [DatabaseTreeNode]] = [:]) {
                tree.childrenCache = children.merging(["": nodes]) { _, roots in roots }
                for node in tree.childrenCache.values.joined() { tree.nodeCache[node.id] = node }
                outlineView.reloadData()
            }

            func table(_ name: String, schema: String? = nil) -> DatabaseTreeNode {
                let table = TestFixtures.makeTableInfo(name: name, schema: schema)
                let ref = DatabaseTreeTableRef(database: connection.database, schema: schema, table: table)
                return DatabaseTreeNode(id: name, kind: .table(ref))
            }

            func type(_ text: String) {
                container.focusSearchField()
                field.stringValue = text
                container.controlTextDidChange(
                    Notification(name: NSControl.textDidChangeNotification, object: field)
                )
            }

            // What the list shows for `text`, as after its last redraw.
            func filter(_ text: String) {
                type(text)
                tree.searchText = text
            }

            @discardableResult
            func press(_ selector: Selector, in editor: NSTextView = NSTextView()) -> Bool {
                container.control(field, textView: editor, doCommandBy: selector)
            }

            var isListFocused: Bool { window.firstResponder === outlineView }
            var isFieldFocused: Bool { field.currentEditor().map { window.firstResponder === $0 } ?? false }
            var openTables: [String?] { main.tabManager.tabs.map(\.tableContext.tableName) }
            var selectedNames: Set<String> { Set(windowState.selectedTables.map(\.table.name)) }
        }

        private static let returnKey = #selector(NSResponder.insertNewline(_:))
        private static let downArrow = #selector(NSResponder.moveDown(_:))

        @Test("Return opens the first match in a preview tab, and a second Return keeps it",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func previewThenKeep() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.table("users"), fixture.table("user_roles")])
            fixture.filter("user")

            #expect(fixture.press(Self.returnKey))
            #expect(fixture.isListFocused)
            #expect(fixture.selectedNames == ["users"])
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == true)

            fixture.outlineView.insertNewline(nil)
            try await waitUntil { fixture.main.tabManager.selectedTab?.isPreview == false }
            #expect(fixture.openTables == ["users"])
        }

        @Test("Under Select Only, Down selects the first match and Return opens it",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func selectOnlyWaitsForReturn() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.table("users")])
            fixture.filter("user")

            #expect(fixture.press(Self.downArrow))
            #expect(fixture.isListFocused)
            #expect(fixture.selectedNames == ["users"])
            #expect(fixture.openTables.isEmpty)

            fixture.outlineView.insertNewline(nil)
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == false)
        }

        // AppKit posts no selection change for a row that is selected already.
        @Test("Return opens a match that was already selected",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func opensTheSelectedRow() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.table("users")])
            fixture.outlineView.selectRowIndexes([0], byExtendingSelection: false)
            try await waitUntil { fixture.openTables == ["users"] }
            fixture.main.tabManager.tabs.removeAll()
            fixture.main.tabManager.selectedTabId = nil
            fixture.filter("user")

            fixture.press(Self.returnKey)

            try await waitUntil { fixture.openTables == ["users"] }
        }

        @Test("Return without a filter moves to the list and picks nothing",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func emptyFilterOnlyMovesFocus() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.table("users")])
            fixture.filter(" ")

            #expect(fixture.press(Self.returnKey))
            #expect(fixture.isListFocused)
            #expect(fixture.outlineView.selectedRowIndexes.isEmpty)
        }

        @Test("Keys that belong to an unfinished composition stay with the input method",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func compositionKeepsItsKeys() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.table("users")])
            fixture.filter("user")
            let editor = NSTextView()
            editor.setMarkedText(
                "user", selectedRange: NSRange(location: 4, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: 0)
            )

            #expect(!fixture.press(Self.returnKey, in: editor))
            #expect(!fixture.press(Self.downArrow, in: editor))
            #expect(fixture.isFieldFocused)
            #expect(fixture.selectedNames.isEmpty)
        }

        @Test("Return right after a keystroke picks from what was typed, not from the rows still on screen",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func waitingKeystrokesCount() async throws {
            let fixture = try Fixture(type: .mysql, database: "shop")
            defer { fixture.tearDown() }
            fixture.driver.tablesToReturn = [
                TestFixtures.makeTableInfo(name: "alpha"), TestFixtures.makeTableInfo(name: "beta"),
            ]
            await SchemaService.shared.load(
                connectionId: fixture.connection.id, driver: fixture.driver, connection: fixture.connection
            )
            fixture.sidebarState.sidebarLayout = .flat
            let viewModel = SidebarViewModel(
                pendingTruncates: .constant([]),
                pendingDeletes: .constant([]),
                tableOperationOptions: .constant([:]),
                databaseType: .mysql,
                connectionId: fixture.connection.id
            )
            fixture.tree.viewModel = viewModel
            viewModel.searchText = "a"
            fixture.tree.searchText = "a"
            fixture.tree.refresh()

            fixture.type("beta")
            #expect(viewModel.filterQuery == "a")
            fixture.press(Self.returnKey)

            #expect(viewModel.filterQuery == "beta")
            #expect(fixture.selectedNames == ["beta"])
            await SchemaService.shared.invalidate(connectionId: fixture.connection.id)
        }

        @Test("Return opens a schema closed by hand and picks the table in it",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func opensAClosedSchema() throws {
            let fixture = try Fixture(type: .mysql, database: "shop")
            defer { fixture.tearDown() }
            let schema = DatabaseTreeNode(id: "public", kind: .schema(database: "shop", schema: "public"))
            fixture.show([schema], children: ["public": [fixture.table("users", schema: "public")]])
            fixture.filter("user")
            fixture.outlineView.collapseItem(schema)

            fixture.press(Self.returnKey)

            #expect(fixture.outlineView.isItemExpanded(schema))
            #expect(fixture.selectedNames == ["users"])
        }

        @Test("With no object to pick, Return picks the schema that matches, not the database above it")
        func picksTheMatchingSchema() async throws {
            let fixture = try Fixture(type: .pglite, database: "production")
            defer { fixture.tearDown() }
            let id = fixture.connection.id
            fixture.driver.databasesToReturn = ["production"]
            fixture.driver.schemasToReturn = ["billing"]
            fixture.sidebarState.sidebarLayout = .tree
            let service = fixture.tree.service
            await service.loadDatabases(connectionId: id, databaseType: .pglite)
            await service.loadSchemas(connectionId: id, database: "production")
            fixture.filter("billing")
            fixture.tree.refresh()

            fixture.press(Self.returnKey)

            #expect(fixture.tree.selectedNodes().map(\.id) == [
                DatabaseTreeNode.schemaId(database: "production", schema: "billing"),
            ])
            await service.handleDisconnect(connectionId: id)
            ExternalSchemaTracker.shared.reset(connectionId: id)
        }

        @Test("A schema nobody has read yet is no match: Return stays in the field, Down still moves to the list")
        func unreadSchemaIsNoMatch() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([DatabaseTreeNode(id: "hr", kind: .hierarchicalSchemaSection(schema: "HR"))])
            fixture.filter("invoice")
            #expect(fixture.tree.hierarchicalSchemaVerdict("HR") == .unknown)

            #expect(fixture.press(Self.returnKey))
            #expect(fixture.isFieldFocused)

            #expect(fixture.press(Self.downArrow))
            #expect(fixture.isListFocused)
            #expect(fixture.tree.selectedNodes().isEmpty)
        }

        @Test("Return opens the namespaces down to the first matching Redis key, and no others",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func opensThePathToARedisKey() async throws {
            let fixture = try Fixture(type: .redis, database: "0")
            defer { fixture.tearDown() }
            fixture.driver.executeResultToReturn = QueryResult(
                columns: ["Key", "Type"], columnTypes: [],
                rows: ["user:profile:42", "user:profile:67", "visit:42"].map { [.text($0), .text("string")] },
                rowsAffected: 0, executionTime: 0, error: nil
            )
            let keys = RedisKeyTreeViewModel()
            await keys.loadKeys(connectionId: fixture.connection.id, databaseIndex: 0, separator: ":").value
            fixture.sidebarState.redisKeyTreeViewModel = keys
            fixture.filter("42")
            fixture.tree.refresh()
            let section = try #require(fixture.tree.resolvedChildren(of: nil).first)
            let namespaces = fixture.tree.resolvedChildren(of: section)
            try #require(namespaces.count == 2)

            fixture.press(Self.returnKey)

            guard case .redisNode(.key(_, let key, _)) = fixture.tree.selectedNodes().first?.kind else {
                Issue.record("Return must select a key")
                return
            }
            #expect(key == "user:profile:42")
            #expect(!fixture.outlineView.isItemExpanded(namespaces[1]))
        }
    }
}
