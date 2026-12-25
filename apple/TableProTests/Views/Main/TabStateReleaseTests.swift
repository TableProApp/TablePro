//
//  TabStateReleaseTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Every path that ends a tab's state releases the same stores, so a tab given the id later starts with none of it.
@MainActor
struct TabStateReleaseTests {
    private let fixture = CoordinatorFixture()

    private var coordinator: MainContentCoordinator { fixture.coordinator }

    private func addFilledTab(_ name: String) throws -> UUID {
        var tab = QueryTab(title: name, query: "SELECT * FROM \(name)", tabType: .table, tableName: name)
        tab.execution.lastExecutedAt = Date()
        fixture.addTab(tab)
        let id = tab.id
        let ref = DatabaseObjectRef(
            userType: UserDefinedTypeInfo(name: "mood", kind: .enumeration, schema: "app"),
            database: "shop"
        )
        let table = try #require(coordinator.tableInfoIdentity(of: tab))
        coordinator.tabsWithStagedPrincipals.insert(id)
        coordinator.structureSessions[id] = TestFixtures.makeStructureSession()
        coordinator.structureKindRechecks[id] = AnyCancellable {}
        coordinator.createTableDrafts[id] = CreateTableDraft(connection: fixture.connection, scope: nil)
        coordinator.erDiagramModels[id] = ERDiagramViewModel(
            connectionId: fixture.connection.id,
            databaseName: "shop",
            schemaKey: "shop.public",
            connection: fixture.connection
        )
        coordinator.tableHealthModel(for: id)
        coordinator.tableMetadataCache[id] = TableMetadataCacheEntry(
            table: table,
            lastExecutedAt: nil,
            generation: 0,
            metadata: TableMetadata(
                tableName: name, dataSize: nil, indexSize: nil, totalSize: nil, avgRowLength: nil, rowCount: 1,
                comment: nil, engine: nil, collation: nil, createTime: nil, updateTime: nil
            )
        )
        coordinator.catalogPageReloads[id] = (UUID(), Task {})
        coordinator.userTypeEditors[id] = coordinator.makeUserTypeEditor(for: ref, tabId: id)
        _ = coordinator.objectInspector(forTab: id, ref: ref)
        coordinator.displayFormatsCache[id] = DisplayFormatsCacheEntry(
            schemaVersion: 0, resultSetId: nil, smartDetectionEnabled: false, overridesVersion: 0, formats: []
        )
        _ = coordinator.chartOptionsModel(forTab: id)
        coordinator.navigationHistories[id] = TabNavigationHistory()
        _ = coordinator.gridModel(forTab: id)
        _ = coordinator.changeManager(forTab: id)
        #expect(objectStores(holding: id).count == 9)
        #expect(tabStores(holding: id).count == 7)
        return id
    }

    // What describes the object the tab names.
    private func objectStores(holding id: UUID) -> [String] {
        names([
            "principals": coordinator.tabsWithStagedPrincipals.contains(id),
            "structure": coordinator.structureSessions[id] != nil,
            "recheck": coordinator.structureKindRechecks[id] != nil,
            "draft": coordinator.createTableDrafts[id] != nil,
            "diagram": coordinator.erDiagramModels[id] != nil,
            "health": coordinator.tableHealthModels[id] != nil,
            "metadata": coordinator.tableMetadataCache[id] != nil,
            "metadata failure": coordinator.tableMetadataFailures[id] != nil,
            "catalog page": coordinator.catalogPageReloads[id] != nil,
            "type editor": coordinator.userTypeEditors[id] != nil
        ])
    }

    // What belongs to the tab itself.
    private func tabStores(holding id: UUID) -> [String] {
        names([
            "inspector": coordinator.objectInspectors[id] != nil,
            "formats": coordinator.displayFormatsCache[id] != nil,
            "chart": coordinator.chartOptions[id] != nil,
            "history": coordinator.navigationHistories[id] != nil,
            "grid": coordinator.dataGridEntries[id] != nil,
            "edits": coordinator.tabEdits[id] != nil,
            "tab": coordinator.tabManager.tabs.contains { $0.id == id }
        ])
    }

    private func names(_ stores: [String: Bool]) -> [String] {
        stores.filter(\.value).keys.sorted()
    }

    @Test("Closing a tab releases every store and leaves the other tab's alone")
    func closeReleasesEverything() throws {
        let kept = try addFilledTab("kept")
        let closed = try addFilledTab("closed")

        coordinator.closeTabsByUser(ids: [closed])

        #expect(objectStores(holding: closed).isEmpty)
        #expect(tabStores(holding: closed).isEmpty)
        #expect(objectStores(holding: kept).count == 9)
        #expect(tabStores(holding: kept).count == 7)
    }

    @Test("The cleanup after a tab change releases what a closed tab's view wrote again")
    func cleanupReleasesEverything() throws {
        let kept = try addFilledTab("kept")
        let gone = try addFilledTab("gone")
        coordinator.tabManager.closeTab(id: gone)

        coordinator.cleanupTabCaches(openTabIds: [kept])

        #expect(objectStores(holding: gone).isEmpty)
        #expect(tabStores(holding: gone).isEmpty)
        #expect(objectStores(holding: kept).count == 9)
        #expect(tabStores(holding: kept).count == 7)
    }

    @Test("A retarget releases what described the old object and keeps what belongs to the tab")
    func retargetKeepsTheTabsOwn() throws {
        let id = try addFilledTab("orders")

        coordinator.releaseRetargetedTabState(for: id)

        #expect(objectStores(holding: id) == ["type editor"])
        #expect(tabStores(holding: id).count == 7)
    }

    @Test("Teardown releases every tab's stores")
    func teardownReleasesEverything() throws {
        let ids = [try addFilledTab("a"), try addFilledTab("b")]

        coordinator.teardown()

        for id in ids {
            #expect(objectStores(holding: id).isEmpty)
            #expect(tabStores(holding: id).isEmpty)
        }
    }

    // Each write to a published store redraws the window.
    @Test("A cleanup with nothing to release writes to no published store")
    func cleanupWithNothingToReleaseIsSilent() throws {
        let id = try addFilledTab("orders")
        var changes = 0
        let subscription = coordinator.objectWillChange.sink { _ in changes += 1 }
        defer { subscription.cancel() }

        coordinator.cleanupTabCaches(openTabIds: [id])

        #expect(changes == 0)
    }
}
