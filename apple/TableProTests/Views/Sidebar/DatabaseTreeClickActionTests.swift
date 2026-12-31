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

    @MainActor
    struct SidebarFilterSubmitTests {
        @MainActor
        private final class Fixture {
            let connection: DatabaseConnection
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
                let driver = MockDatabaseDriver(connection: connection)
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

                let scrollView = SidebarOutlineScaffold.makeScrollView(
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
                outlineView.selectionClearing = tree
                tree.attach(outlineView: outlineView)

                container.view.frame = NSRect(x: 0, y: 0, width: 280, height: 600)
                container.updateSidebarState(sidebarState)
                let pane = NSViewController()
                pane.view = scrollView
                container.show(pane)

                window = NSWindow(
                    contentRect: NSRect(x: 0, y: 0, width: 280, height: 600),
                    styleMask: [.titled],
                    backing: .buffered,
                    defer: false
                )
                window.isReleasedWhenClosed = false
                window.contentView = container.view
                window.makeKeyAndOrderFront(nil)
                field = try #require(container.view.firstDescendant(of: NSSearchField.self))
            }

            func tearDown() {
                _ = window.makeFirstResponder(nil)
                container.updateSidebarState(nil)
                outlineView.dataSource = nil
                outlineView.delegate = nil
                window.contentView = nil
                window.orderOut(nil)
                main.teardown()
                SharedSidebarState.removeConnection(connection.id)
                DatabaseManager.shared.removeSession(for: connection.id)
            }

            func show(_ nodes: [DatabaseTreeNode], children: [CatalogName: [DatabaseTreeNode]] = [:]) {
                var cache = children
                cache[""] = nodes
                tree.childrenCache = cache
                for list in cache.values {
                    for node in list { tree.nodeCache[node.id] = node }
                }
                outlineView.reloadData()
            }

            func tableNode(_ name: String, database: String = "app.db", schema: String? = nil) -> DatabaseTreeNode {
                let table = TestFixtures.makeTableInfo(name: name, schema: schema)
                let ref = DatabaseTreeTableRef(database: database, schema: schema, table: table)
                return DatabaseTreeNode(id: name, kind: .table(ref))
            }

            @discardableResult
            func pressReturnInFilter() -> Bool {
                container.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.insertNewline(_:)))
            }

            @discardableResult
            func pressDownInFilter() -> Bool {
                container.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.moveDown(_:)))
            }

            var openTables: [String?] { main.tabManager.tabs.map(\.tableContext.tableName) }
            var selectedNames: Set<String> { Set(windowState.selectedTables.map(\.table.name)) }
        }

        @Test("First Return focuses the list and opens a Preview Tab; second Return promotes it",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func previewThenPromote() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let users = fixture.tableNode("users")
            let orders = fixture.tableNode("orders")
            fixture.show([users, orders])
            fixture.tree.searchText = "u"
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.window.firstResponder === fixture.outlineView)
            #expect(fixture.selectedNames == ["users"])
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == true)

            fixture.outlineView.insertNewline(nil)
            try await waitUntil { fixture.main.tabManager.selectedTab?.isPreview == false }
            #expect(fixture.openTables == ["users"])
        }

        @Test("Under Select Only, first Return selects without opening and second Return opens a permanent tab",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func selectOnlyThenOpenPermanent() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.tableNode("users")])
            fixture.tree.searchText = "user"
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.window.firstResponder === fixture.outlineView)
            #expect(fixture.selectedNames == ["users"])
            #expect(fixture.openTables.isEmpty)

            fixture.outlineView.insertNewline(nil)
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == false)
        }

        @Test("First Return expands a collapsed container and selects the matching table, not the container",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func expandsContainerAndSelectsTable() throws {
            let fixture = try Fixture(type: .mysql, database: "shop")
            defer { fixture.tearDown() }
            let schema = DatabaseTreeNode(id: "schema-public", kind: .schema(database: "shop", schema: "public"))
            let target = fixture.tableNode("keycloak_group", database: "shop", schema: "public")
            let other = fixture.tableNode("other_table", database: "shop", schema: "public")
            fixture.show(
                [schema, other],
                children: [
                    CatalogName(schema.id): [target],
                ]
            )
            fixture.outlineView.selectRowIndexes(IndexSet(integer: fixture.outlineView.row(forItem: other)), byExtendingSelection: false)
            fixture.tree.searchText = "keycloak"
            fixture.outlineView.collapseItem(schema)

            fixture.container.focusSearchField()
            #expect(fixture.pressReturnInFilter())
            #expect(fixture.outlineView.isItemExpanded(schema))
            #expect(fixture.selectedNames == ["keycloak_group"])
            #expect(fixture.window.firstResponder === fixture.outlineView)
        }

        @Test("First Return opens a Preview Tab even when the first matching table was already selected",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func reopensAlreadySelectedTable() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let users = fixture.tableNode("users")
            fixture.show([users])
            fixture.outlineView.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
            try await waitUntil { fixture.openTables == ["users"] }
            fixture.main.tabManager.tabs.removeAll()
            fixture.main.tabManager.selectedTabId = nil
            fixture.tree.searchText = "user"
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == true)
        }

        @Test("First Return flushes a debounced query before picking the first match",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func flushesPendingDebounce() async throws {
            let fixture = try Fixture(type: .mysql, database: "shop")
            defer { fixture.tearDown() }
            let driver = try #require(DatabaseManager.shared.driver(for: fixture.connection.id) as? MockDatabaseDriver)
            driver.tablesToReturn = [
                TestFixtures.makeTableInfo(name: "alpha"),
                TestFixtures.makeTableInfo(name: "beta"),
            ]
            await SchemaService.shared.load(
                connectionId: fixture.connection.id, driver: driver, connection: fixture.connection
            )
            fixture.sidebarState.sidebarLayout = .flat

            let clock = ManualClock()
            let suite = try EphemeralDefaults()
            var turnEnds: [@MainActor () -> Void] = []
            let viewModel = SidebarViewModel(
                pendingTruncates: .constant([]),
                pendingDeletes: .constant([]),
                tableOperationOptions: .constant([:]),
                databaseType: .mysql,
                connectionId: fixture.connection.id,
                defaults: suite.defaults,
                clock: clock,
                onTurnEnd: { turnEnds.append($0) }
            )
            fixture.tree.viewModel = viewModel
            viewModel.searchText = "a"
            viewModel.noteSearchRebuild(for: "a")
            clock.advance(by: .milliseconds(400))
            turnEnds.forEach { $0() }
            turnEnds.removeAll()
            fixture.tree.searchText = "a"
            fixture.tree.refresh()

            viewModel.searchText = "beta"
            try await waitUntil { clock.pendingSleeperCount > 0 }
            #expect(viewModel.filterQuery == "a")

            fixture.container.focusSearchField()
            #expect(fixture.pressReturnInFilter())
            #expect(viewModel.filterQuery == "beta")
            #expect(fixture.tree.searchText == "beta")
            #expect(fixture.selectedNames == ["beta"])
        }

        enum PendingEdit: CaseIterable {
            case submit, changeText, editInOtherWindow, switchConnection, leaveField
        }

        @Test("A submission from No Results follows only the same edit in the same window",
              .appSettings { $0.tabs.tableClickAction = .selectOnly }, arguments: PendingEdit.allCases)
        func submitWhileListIsUnmounted(_ edit: PendingEdit) async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let pane = try #require(fixture.container.shownPane)
            fixture.container.show(nil)
            let viewModel = SidebarViewModel.shared(
                connectionId: fixture.connection.id, databaseType: .sqlite,
                pendingTruncates: .constant([]), pendingDeletes: .constant([]), tableOperationOptions: .constant([:])
            )
            defer { SidebarViewModel.removeConnection(fixture.connection.id) }
            fixture.tree.viewModel = viewModel
            viewModel.searchText = "usersx"
            fixture.container.focusSearchField()
            func type(_ text: String) {
                fixture.field.stringValue = text
                fixture.container.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification, object: fixture.field))
            }
            type("users")
            #expect(fixture.pressReturnInFilter())
            #expect(viewModel.filterQuery == "users")

            switch edit {
            case .submit: break
            case .changeText:
                type("user")
                type("users")
            case .editInOtherWindow:
                fixture.sidebarState.searchText = "user"
                fixture.sidebarState.searchText = "users"
            case .switchConnection:
                fixture.container.updateSidebarState(SharedSidebarState())
                fixture.container.updateSidebarState(fixture.sidebarState)
                fixture.container.focusSearchField()
            case .leaveField:
                fixture.window.makeFirstResponder(nil)
            }
            fixture.tree.searchText = "users"
            fixture.show([fixture.tableNode("users")])
            fixture.container.show(pane)
            await withCheckedContinuation { continuation in
                DispatchQueue.main.async { continuation.resume() }
            }
            if edit == .submit {
                #expect(fixture.selectedNames == ["users"])
                #expect(fixture.window.firstResponder === fixture.outlineView)
            } else {
                #expect(fixture.tree.selectedNodes().isEmpty)
            }
        }

        @Test("Submitting a Redis search reveals only the first matching key's namespace path",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func submitRevealsNestedRedisKey() async throws {
            let fixture = try Fixture(type: .redis, database: "0")
            defer { fixture.tearDown() }
            let driver = try #require(DatabaseManager.shared.driver(for: fixture.connection.id) as? MockDatabaseDriver)
            driver.executeResultToReturn = QueryResult(
                columns: ["Key", "Type"], columnTypes: [],
                rows: ["user:profile:42", "user:profile:67", "visit:42", "z42"].map { [.text($0), .text("string")] },
                rowsAffected: 0, executionTime: 0, error: nil
            )
            let keys = RedisKeyTreeViewModel()
            await keys.loadKeys(connectionId: fixture.connection.id, databaseIndex: 0, separator: ":").value
            fixture.sidebarState.redisKeyTreeViewModel = keys
            fixture.tree.searchText = "42"
            fixture.tree.refresh()
            let section = try #require(fixture.tree.resolvedChildren(of: nil).first)
            let roots = fixture.tree.resolvedChildren(of: section)
            try #require(roots.count == 3)
            #expect(!fixture.outlineView.isItemExpanded(roots[0]))
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            let selected = try #require(fixture.tree.selectedNodes().first)
            guard case .redisNode(.key(_, let fullKey, _)) = selected.kind else {
                Issue.record("Expected a Redis key")
                return
            }
            #expect(fullKey == "user:profile:42")
            #expect(!fixture.outlineView.isItemExpanded(roots[1]))
        }

        @Test("An unread schema on screen is not a match and cannot take the keyboard")
        func unknownSchemaKeepsFilterFocus() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let schema = DatabaseTreeNode(id: "hr", kind: .hierarchicalSchemaSection(schema: "HR"))
            fixture.show([schema])
            fixture.tree.searchText = "invoice"
            #expect(fixture.tree.hierarchicalSchemaVerdict("HR") == .unknown)
            fixture.container.focusSearchField()
            let editor = fixture.window.firstResponder

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.window.firstResponder === editor)
            #expect(fixture.tree.selectedNodes().isEmpty)
        }

        @Test("An empty matching schema wins over its visible parent database")
        func submitPicksMatchingSchema() async throws {
            let fixture = try Fixture(type: .pglite, database: "production")
            defer { fixture.tearDown() }
            let id = fixture.connection.id
            let driver = try #require(DatabaseManager.shared.driver(for: id) as? MockDatabaseDriver)
            driver.databasesToReturn = ["production"]
            driver.schemasToReturn = ["billing"]
            fixture.sidebarState.sidebarLayout = .tree
            let service = fixture.tree.service
            await service.loadDatabases(connectionId: id, databaseType: .pglite)
            await service.loadSchemas(connectionId: id, database: "production")
            fixture.tree.searchText = "billing"
            fixture.tree.refresh()
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.tree.selectedNodes().map(\.id) == [DatabaseTreeNode.schemaId(database: "production", schema: "billing")])
            await service.handleDisconnect(connectionId: id)
            ExternalSchemaTracker.shared.reset(connectionId: id)
        }

        @Test("When only an empty container matches, first Return selects that container",
              .appSettings { $0.tabs.tableClickAction = .selectOnly })
        func selectsEmptyContainerFallback() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            let folder = DatabaseTreeNode(
                id: "folder-empty",
                kind: .tableFolder(DatabaseTreeFolderRef(
                    folder: TableFolder(
                        scope: DatabaseScope(connectionId: fixture.connection.id, database: "app.db", schema: nil),
                        name: "Empty"
                    ),
                    members: []
                ))
            )
            fixture.show([folder])
            fixture.tree.searchText = "empty"
            fixture.container.focusSearchField()

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.window.firstResponder === fixture.outlineView)
            #expect(fixture.outlineView.item(atRow: fixture.outlineView.selectedRow) as? DatabaseTreeNode === folder)
        }

        @Test("When nothing matches, Return consumes the key and keeps focus in the filter field",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func emptyResultsKeepFocusInFilter() throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([])
            fixture.tree.searchText = "missing"
            fixture.container.focusSearchField()
            let initialResponder = fixture.window.firstResponder

            #expect(fixture.pressReturnInFilter())
            #expect(fixture.window.firstResponder === initialResponder)
            #expect(fixture.openTables.isEmpty)
        }

        @Test("Down Arrow in the filter field focuses the list and selects the first match",
              .appSettings { $0.tabs.tableClickAction = .openInPreviewTab })
        func downArrowSelectsAndPreviews() async throws {
            let fixture = try Fixture()
            defer { fixture.tearDown() }
            fixture.show([fixture.tableNode("users")])
            fixture.tree.searchText = "user"
            fixture.container.focusSearchField()

            #expect(fixture.pressDownInFilter())
            #expect(fixture.window.firstResponder === fixture.outlineView)
            #expect(fixture.selectedNames == ["users"])
            try await waitUntil { fixture.openTables == ["users"] }
            #expect(fixture.main.tabManager.selectedTab?.isPreview == true)
        }
    }
}
