//
//  FavoritesOutlineSelectionTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct FavoritesOutlineSelectionTests {
    private func table(_ name: String, schema: String? = "public") -> FavoriteTableRow {
        FavoriteTableRow(
            entry: FavoriteTablesStorage.FavoriteEntry(connectionId: UUID(), database: "app", schema: schema, name: name),
            listedTable: TableInfo(name: name, type: .table, rowCount: nil, schema: schema),
            isVerified: true,
            otherSchema: nil
        )
    }

    private func favorite(_ name: String) -> SQLFavorite {
        SQLFavorite(name: name, query: "SELECT 1")
    }

    private func database(_ name: String) -> FavoriteDatabaseEntry {
        FavoriteDatabaseEntry(connectionId: UUID(), database: name, environment: .development)
    }

    @Test("Section titles refuse selection, objects accept it")
    func headersRefuseSelection() {
        #expect(FavoritesOutlineSelection.isSelectable(.header("Tables")) == false)
        #expect(FavoritesOutlineSelection.isSelectable(.database(database("app"))))
        #expect(FavoritesOutlineSelection.isSelectable(.databaseEnvironment(FavoriteDatabaseGroup(
            environment: .development,
            entries: [database("app")]
        ))))
        #expect(FavoritesOutlineSelection.isSelectable(.table(table("users"))))
        #expect(FavoritesOutlineSelection.isSelectable(.query(.favorite(favorite("daily")))))
        #expect(FavoritesOutlineSelection.isSelectable(.team(QueryMoveFixture.query("t1"))))
    }

    @Test("A table row maps to the table selection the app persists")
    func tableMapsToSelection() {
        let selection = FavoritesOutlineSelection.selection(for: .table(table("users")))
        #expect(selection == .table(database: "app", schema: "public", name: "users"))
    }

    @Test("A table row outside the browsed schema persists and restores to its own row")
    func otherSchemaRowRoundTrips() {
        let row = table("orders", schema: "sales")
        let selection = FavoritesOutlineSelection.selection(for: .table(row))

        #expect(selection == .table(database: "app", schema: "sales", name: "orders"))
        #expect(selection.map(FavoritesOutlineSelection.nodeId(for:)) == row.id)
    }

    @Test("A saved query maps to its node id")
    func queryMapsToNodeId() {
        let node = FavoriteNode.favorite(favorite("daily"))
        #expect(FavoritesOutlineSelection.selection(for: .query(node)) == .node(id: node.id))
    }

    @Test("A database row maps to its stable node id")
    func databaseMapsToNodeId() {
        let entry = database("analytics")
        let selection = FavoritesOutlineSelection.selection(for: .database(entry))

        #expect(selection == .node(id: FavoritesOutlineNode.databaseId(entry)))
    }

    @Test("Database environment expansion is independent per connection")
    @MainActor
    func databaseEnvironmentExpansionIsConnectionScoped() {
        let firstConnection = UUID()
        let secondConnection = UUID()
        defer {
            FavoritesExpansionState.shared.removeConnection(firstConnection)
            FavoritesExpansionState.shared.removeConnection(secondConnection)
        }

        #expect(FavoritesExpansion.isDatabaseEnvironmentExpanded(.testing, connectionId: firstConnection))
        #expect(FavoritesExpansion.isDatabaseEnvironmentExpanded(.testing, connectionId: secondConnection))

        FavoritesExpansion.setDatabaseEnvironmentExpanded(
            .testing,
            expanded: false,
            connectionId: firstConnection
        )

        #expect(!FavoritesExpansion.isDatabaseEnvironmentExpanded(.testing, connectionId: firstConnection))
        #expect(FavoritesExpansion.isDatabaseEnvironmentExpanded(.testing, connectionId: secondConnection))
    }

    /// Team Library rows carried no tag at all before, so the keyboard could never reach them.
    @Test("A Team Library row maps to a selection of its own")
    func teamQueryMapsToSelection() {
        let selection = FavoritesOutlineSelection.selection(
            for: .team(QueryMoveFixture.query("abc", team: "team_acme"))
        )
        #expect(selection == .node(id: FavoritesOutlineNode.teamQueryId("team_acme/abc")))
    }

    @Test("A header maps to no selection")
    func headerMapsToNothing() {
        #expect(FavoritesOutlineSelection.selection(for: .header("Queries")) == nil)
    }

    /// Restoring a persisted selection must find the same row again without a live row.
    @Test("A persisted selection round-trips to the row id")
    func selectionRoundTripsToNodeId() {
        let selection = FavoriteSelection.table(database: "app", schema: "public", name: "users")
        let expected = FavoritesOutlineNode.tableId(database: "app", schema: "public", name: "users")
        #expect(FavoritesOutlineSelection.nodeId(for: selection) == expected)
        #expect(FavoritesOutlineSelection.nodeId(for: .node(id: "fav-1")) == "fav-1")
    }

    @Test("Type-select uses the name a user would type, never a section title")
    func typeSelectSkipsHeaders() {
        #expect(FavoritesOutlineSelection.matchString(for: .header("Tables")) == nil)
        #expect(FavoritesOutlineSelection.matchString(for: .database(database("analytics"))) == "analytics")
        #expect(FavoritesOutlineSelection.matchString(for: .table(table("orders"))) == "orders")
        #expect(FavoritesOutlineSelection.matchString(for: .query(.favorite(favorite("daily")))) == "daily")
        #expect(
            FavoritesOutlineSelection.matchString(
                for: .team(QueryMoveFixture.query("t", name: "Shared"))
            ) == "Shared"
        )
    }

    @Test("Only folders are expandable")
    func onlyFoldersExpand() {
        let leaf = FavoritesOutlineNode(id: "a", kind: .query(.favorite(favorite("daily"))))
        let branch = FavoritesOutlineNode(
            id: "b",
            kind: .query(.folder(SQLFavoriteFolder(name: "Reports"), children: []))
        )
        let header = FavoritesOutlineNode(id: "c", kind: .header("Queries"))
        let databaseGroup = FavoritesOutlineNode(
            id: "d",
            kind: .databaseEnvironment(FavoriteDatabaseGroup(
                environment: .development,
                entries: [database("app")]
            ))
        )
        #expect(leaf.isExpandable == false)
        #expect(branch.isExpandable)
        #expect(header.isExpandable == false)
        #expect(databaseGroup.isExpandable)
        #expect(FavoritesOutlineNode(id: "e", kind: .team(QueryMoveFixture.folder("f1"))).isExpandable)
        #expect(!FavoritesOutlineNode(id: "f", kind: .team(QueryMoveFixture.query("q1"))).isExpandable)
    }

    @Test("Filtering queries opens the folder of a match without saving that, and Return picks the query, then runs it")
    func filterReachesAQueryInAClosedFolder() throws {
        let connectionId = UUID()
        let state = SharedSidebarState.forConnection(connectionId)
        let folder = SQLFavoriteFolder(name: "Reports")
        FavoritesExpansionState.shared.setFolderExpanded(folder.id, expanded: false, for: connectionId)
        defer {
            SharedSidebarState.removeConnection(connectionId)
            FavoritesExpansionState.shared.removeConnection(connectionId)
        }
        let query = FavoriteNode.favorite(SQLFavorite(name: "Daily", query: "SELECT 1", folderId: folder.id))
        var selected: FavoriteSelection?
        var opened: [String] = []
        func list(isFiltering: Bool) -> FavoritesOutlineView<Text> {
            FavoritesOutlineView(
                input: FavoritesOutlineInput(
                    connectionId: connectionId,
                    activeDatabase: nil,
                    databaseGroups: [],
                    databaseEntityName: "",
                    databaseEntityNamePlural: "",
                    isFiltering: isFiltering,
                    tables: [],
                    queryNodes: [.folder(folder, children: [query])],
                    teamSections: [],
                    renamingFolderId: nil,
                    allFolders: [folder],
                    teamLibraryTeams: [],
                    hasTeamLibraryConflicts: false
                ),
                selection: Binding(get: { selected }, set: { selected = $0 }),
                rowSizePreference: .matchSystem,
                actions: FavoritesOutlineActions(
                    primaryAction: { kind in
                        if case .query(let node) = kind { opened.append(node.id) }
                    },
                    deleteSelection: { _ in },
                    commitRename: { _, _ in },
                    cancelRename: { _ in },
                    performMenuCommand: { _ in }
                ),
                row: { Text($0.id) }
            )
        }
        let coordinator = list(isFiltering: false).makeCoordinator()
        let outlineView = FavoritesNSOutlineView()
        let pane = NSViewController()
        pane.view = SidebarOutlineScaffold.makeScrollView(
            outlineView: outlineView,
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "FavoritesColumn", allowsMultipleSelection: true, rowSizePreference: .medium
            )
        )
        outlineView.dataSource = coordinator
        outlineView.delegate = coordinator
        outlineView.favoritesCoordinator = coordinator
        coordinator.attach(outlineView: outlineView)
        #expect(!coordinator.visibleNodeIds().contains(query.id))

        state.selectedNavigator = .queries
        state.queriesSearchText = "daily"
        let container = SidebarContainerViewController()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 280, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = container.view
        container.updateSidebarState(state)
        container.show(pane)
        defer {
            container.updateSidebarState(nil)
            window.contentView = nil
        }
        coordinator.update(owner: list(isFiltering: true))
        #expect(coordinator.visibleNodeIds().contains(query.id))

        let field = try #require(container.view.firstDescendant(of: NSSearchField.self))
        #expect(container.control(field, textView: NSTextView(), doCommandBy: #selector(NSResponder.insertNewline(_:))))
        #expect(window.firstResponder === outlineView)
        #expect(selected == .node(id: query.id))
        #expect(opened.isEmpty)

        outlineView.insertNewline(nil)
        #expect(opened == [query.id])

        coordinator.update(owner: list(isFiltering: false))
        #expect(!coordinator.visibleNodeIds().contains(query.id))
    }
}
