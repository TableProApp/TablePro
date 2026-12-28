//
//  FavoritesOutlineSelectionTests.swift
//  TableProTests
//

import Foundation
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
        #expect(FavoritesOutlineSelection.isSelectable(.teamQuery(id: "t1", name: "Shared", detail: nil)))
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
            for: .teamQuery(id: "abc", name: "Shared", detail: "sam")
        )
        #expect(selection == .node(id: FavoritesOutlineNode.teamQueryId("abc")))
    }

    @Test("A Team Library row names the query's last writer, and its folder when the pull names no one")
    func teamQueryRowNamesItsWriter() {
        let named = TeamLibraryQuery(
            id: "q1", name: "Orders", query: "select 1", keyword: nil, folderName: "Reports", lastWriter: "Grace Hopper",
            teamID: "team_acme", canWrite: true
        )
        let nameless = TeamLibraryQuery(
            id: "q2", name: "Users", query: "select 1", keyword: nil, folderName: "Reports", lastWriter: nil,
            teamID: "team_acme", canWrite: false
        )

        #expect(FavoritesOutlineTeamQuery(named).detail == "Grace Hopper")
        #expect(FavoritesOutlineTeamQuery(nameless).detail == "Reports")
        #expect(FavoritesOutlineTeamQuery(named).id == "q1")
        #expect(FavoritesOutlineTeamQuery(named).name == "Orders")
        #expect(FavoritesOutlineTeamQuery(named).canWrite)
        #expect(!FavoritesOutlineTeamQuery(nameless).canWrite)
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
                for: .teamQuery(id: "t", name: "Shared", detail: nil)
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
    }
}
