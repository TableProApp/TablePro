//
//  TabObjectKindTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing
@testable import TablePro

/// A tab used to carry one `isView` Bool, derived from `allowsRowEditing`, which was then true for a
/// materialized view. So a matview reached the Structure tab as a table and was offered column, index
/// and constraint edits PostgreSQL always refuses. The kind now travels beside the Bool, and a tab an
/// older build saved with the Bool false still carries the kind that refuses its rows. (#2726)
@MainActor
struct TabObjectKindTests {
    private func tableTab() -> QueryTab {
        QueryTab(id: UUID(), title: "mv_sales", query: "SELECT 1", tabType: .table, tableName: "mv_sales")
    }

    @Test("A materialized view keeps its kind, and the kind refuses its rows even with the Bool false")
    func materializedViewKeepsItsKind() throws {
        let manager = QueryTabManager()
        try manager.addTableTab(
            tableName: "mv_sales",
            databaseType: .postgresql,
            databaseName: "shop",
            isView: false,
            objectType: .materializedView
        )

        let tab = try #require(manager.selectedTab)
        #expect(tab.tableContext.objectType == .materializedView)
        #expect(tab.tableContext.isView == false)
        #expect(tab.tableContext.resolvedObjectKind() == .materializedView)
        #expect(!tab.tableContext.allowsRowEditing)
    }

    @Test("A kind that refuses rows refuses them whatever the Bool says")
    func refusingKindDecidesRowEditing() {
        #expect(!TabTableContext(isView: false, objectType: .materializedView).allowsRowEditing)
        #expect(!TabTableContext(isView: false, objectType: .view).allowsRowEditing)
        #expect(!TabTableContext(isView: false, objectType: .externalTable).allowsRowEditing)
        #expect(!TabTableContext(isView: false, objectType: .sequence).allowsRowEditing)
    }

    @Test("A kind never turns a read-only mark back into a writable tab")
    func readOnlyMarkOutranksTheKind() {
        #expect(!TabTableContext(isView: true, objectType: .table).allowsRowEditing)
        #expect(!TabTableContext(isView: true, objectType: .partitionedTable).allowsRowEditing)
        #expect(!TabTableContext(isView: true, objectType: nil).allowsRowEditing)
    }

    @Test("A view allows row edits only once its driver keyed it on the base table")
    func viewFollowsItsEditingAnswer() {
        let target = TestFixtures.viewTarget(keys: ["id"], operations: [.update, .delete])
        let answer = PluginViewRowEditing.editable(target)
        var view = TabTableContext(isView: true, objectType: .view)
        #expect(!view.allowsRowEditing)
        #expect(view.viewEditRefusal == .view(nil))
        view.viewRowEditing = .readOnly(.notUpdatable)
        #expect(!view.allowsRowEditing)
        #expect(view.viewEditRefusal == .view(.notUpdatable))
        #expect(view.viewWriteTarget == nil)
        view.viewRowEditing = answer
        #expect(!view.allowsRowEditing, "the tab does not key its edits on the driver's columns yet")
        view.primaryKeyColumns = ["id"]
        #expect(view.allowsRowEditing)
        #expect(view.viewEditRefusal == nil)
        #expect(view.viewWriteTarget?.operations == [.update, .delete])
        view.isTemporary = true
        #expect(!view.allowsRowEditing)

        var matview = TabTableContext(isView: true, objectType: .materializedView)
        matview.viewRowEditing = answer
        matview.primaryKeyColumns = ["id"]
        #expect(!matview.allowsRowEditing)
        #expect(matview.viewEditRefusal == nil)
    }

    @Test("A query tab knows a view only from an answer for the same relation")
    func queryTabKnowsViewFromItsAnswer() {
        var query = TabTableContext()
        query.tableName = "v_orders"
        #expect(!query.knowsView(named: "v_orders"))
        query.viewRowEditing = .readOnly(.keyNotExposed)
        #expect(query.knowsView(named: "v_orders"))
        #expect(!query.knowsView(named: "orders"))
        #expect(TabTableContext(isView: true, objectType: .view).knowsView(named: "anything"))
    }

    @Test("A table tab opened without a kind becomes a view once the driver answers for it")
    func tableTabAdoptsTheViewKind() {
        var context = TabTableContext()
        context.adoptViewAnswer(nil, tabType: .table)
        #expect(context.resolvedObjectKind() == .table)
        context.adoptViewAnswer(.readOnly(.notUpdatable), tabType: .table)
        #expect(context.resolvedObjectKind() == .view)
        #expect(context.isView)

        var query = TabTableContext()
        query.adoptViewAnswer(.readOnly(.notUpdatable), tabType: .query)
        #expect(query.resolvedObjectKind() == .table)
        #expect(query.viewRowEditing == .readOnly(.notUpdatable))
    }

    @Test("A table never explains a view refusal")
    func tableOffersEveryOperation() {
        let table = TabTableContext(isView: false, objectType: .table)
        #expect(table.viewEditRefusal == nil)
        #expect(table.viewWriteTarget == nil)
    }

    @Test("A writable kind, or no kind at all, keeps the rows writable")
    func writableKindsKeepRowEditing() {
        #expect(TabTableContext(isView: false, objectType: .table).allowsRowEditing)
        #expect(TabTableContext(isView: false, objectType: .partitionedTable).allowsRowEditing)
        #expect(TabTableContext(isView: false, objectType: .foreignTable).allowsRowEditing)
        #expect(TabTableContext(isView: false, objectType: nil).allowsRowEditing)
    }

    @Test("Retargeting a tab writes the new object's kind over the old one")
    func retargetReplacesTheKind() throws {
        let manager = QueryTabManager()
        try manager.addTableTab(
            tableName: "orders", databaseType: .postgresql, databaseName: "shop", objectType: .table
        )
        try manager.replaceTabContent(
            tableName: "v_orders",
            databaseType: .postgresql,
            isView: true,
            objectType: .view,
            databaseName: "shop"
        )

        let tab = try #require(manager.selectedTab)
        #expect(tab.tableContext.objectType == .view)
        #expect(tab.tableContext.resolvedObjectKind() == .view)
    }

    // MARK: - Persistence

    @Test("The kind round-trips through the persisted tab")
    func kindRoundTrips() {
        var tab = tableTab()
        tab.tableContext.objectType = .materializedView

        let persisted = tab.toPersistedTab()
        #expect(persisted.objectTypeRawValue == "MATERIALIZED VIEW")
        #expect(QueryTab(from: persisted, defaultPageSize: 1_000).tableContext.objectType == .materializedView)
    }

    @Test("A tab on a temporary table stays one through the persisted tab, and an older file reads as not one")
    func temporaryFlagRoundTrips() throws {
        var tab = tableTab()
        tab.tableContext.isTemporary = true

        let persisted = tab.toPersistedTab()
        #expect(persisted.isTemporary)
        #expect(QueryTab(from: persisted, defaultPageSize: 1_000).tableContext.isTemporary)

        var object = try jsonObject(of: persisted)
        object.removeValue(forKey: "isTemporary")
        let older = try JSONDecoder().decode(PersistedTab.self, from: JSONSerialization.data(withJSONObject: object))
        #expect(!older.isTemporary)
    }

    /// A tab saved before this shipped has no key at all. It must still decode, and it must fall back
    /// to what the Bool beside it can still say, because the alternative is a thrown error that takes
    /// every tab in the aggregate with it.
    ///
    /// The JSON is built by dropping the key from a real encode rather than typed out by hand, so the
    /// test cannot pass or fail on a spelling the encoder does not use: `TabType` has no raw value, so
    /// it encodes as `{"table": {}}` rather than `"table"`.
    @Test("A file written before the kind existed decodes, and falls back to the Bool")
    func missingKeyDecodesToTheFallback() throws {
        let persisted = try decodePersisted(droppingKindFrom: tableTab())
        #expect(persisted.objectTypeRawValue == nil)

        let restored = QueryTab(from: persisted, defaultPageSize: 1_000)
        #expect(restored.tableContext.objectType == nil)
        #expect(restored.tableContext.resolvedObjectKind() == .table)
    }

    @Test("A view saved before the kind existed falls back to a view, not a table")
    func missingKeyOnAViewFallsBackToView() throws {
        var tab = tableTab()
        tab.tableContext.isView = true
        tab.tableContext.objectType = .view

        let persisted = try decodePersisted(droppingKindFrom: tab)
        #expect(persisted.objectTypeRawValue == nil)
        #expect(QueryTab(from: persisted, defaultPageSize: 1_000).tableContext.resolvedObjectKind() == .view)
    }

    /// A raw String rather than the enum, so a spelling a newer build invents is dropped instead of
    /// throwing. A tab that comes back gated as a table is a smaller failure than a session that does
    /// not come back.
    @Test("A kind this build does not know decodes to nil rather than throwing")
    func unknownKindDecodesToNil() throws {
        var tab = tableTab()
        tab.tableContext.objectType = .materializedView

        var object = try jsonObject(of: tab.toPersistedTab())
        object["objectTypeRawValue"] = "GRAPH"
        let persisted = try JSONDecoder().decode(
            PersistedTab.self, from: try JSONSerialization.data(withJSONObject: object)
        )

        #expect(persisted.objectTypeRawValue == "GRAPH")
        #expect(QueryTab(from: persisted, defaultPageSize: 1_000).tableContext.objectType == nil)
    }

    private func jsonObject(of persisted: PersistedTab) throws -> [String: Any] {
        let data = try JSONEncoder().encode(persisted)
        return try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func decodePersisted(droppingKindFrom tab: QueryTab) throws -> PersistedTab {
        var object = try jsonObject(of: tab.toPersistedTab())
        object.removeValue(forKey: "objectTypeRawValue")
        return try JSONDecoder().decode(
            PersistedTab.self, from: try JSONSerialization.data(withJSONObject: object)
        )
    }

    // MARK: - Window payload

    @Test("The kind survives a trip through a window-tab payload")
    func payloadCarriesTheKind() throws {
        var tab = tableTab()
        tab.tableContext.objectType = .foreignTable

        let payload = EditorTabPayload(from: tab, connectionId: UUID())
        #expect(payload.objectType == .foreignTable)

        let decoded = try JSONDecoder().decode(
            EditorTabPayload.self, from: try JSONEncoder().encode(payload)
        )
        #expect(decoded.objectType == .foreignTable)
    }

    @Test("A payload with no kind key decodes to nil")
    func payloadWithoutTheKindDecodes() throws {
        var tab = tableTab()
        tab.tableContext.objectType = .materializedView

        let data = try JSONEncoder().encode(EditorTabPayload(from: tab, connectionId: UUID()))
        var object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        object.removeValue(forKey: "objectType")

        let payload = try JSONDecoder().decode(
            EditorTabPayload.self, from: try JSONSerialization.data(withJSONObject: object)
        )
        #expect(payload.objectType == nil)
    }

    // MARK: - The kind a link or a script leaves unknown

    private static let catalog = [
        TestFixtures.makeTableInfo(name: "orders", schema: "public"),
        TestFixtures.makeTableInfo(name: "daily_totals", type: .materializedView, schema: "public"),
        TestFixtures.makeTableInfo(name: "open_orders", type: .view, schema: "public"),
        TestFixtures.makeTableInfo(name: "caf\u{E9}", type: .view, schema: "public"),
    ]

    @Test("A table tab opened by name takes the kind the catalog lists, as a sidebar open hands it")
    func openedByNameTakesTheCatalogKind() {
        var matview = TabTableContext(tableName: "daily_totals")
        let tookMatview = matview.adoptCatalogKind(from: Self.catalog, schema: "public", tabType: .table)
        #expect(tookMatview)
        #expect(matview.objectType == .materializedView)
        #expect(matview.isView)
        #expect(!matview.allowsRowEditing)

        var table = TabTableContext(tableName: "orders")
        let tookTable = table.adoptCatalogKind(from: Self.catalog, schema: nil, tabType: .table)
        #expect(tookTable)
        #expect(table.objectType == .table)
        #expect(!table.isView)
    }

    @Test("A kind the tab already carries stays, and a query tab takes none")
    func knownKindAndQueryTabsStay() {
        var opened = TabTableContext(tableName: "daily_totals", isView: false, objectType: .table)
        let replacedKnown = opened.adoptCatalogKind(from: Self.catalog, schema: "public", tabType: .table)
        #expect(!replacedKnown)
        #expect(opened.objectType == .table)

        var query = TabTableContext(tableName: "daily_totals")
        let tookForQuery = query.adoptCatalogKind(from: Self.catalog, schema: "public", tabType: .query)
        #expect(!tookForQuery)
        #expect(query.objectType == nil)
    }

    @Test("A name the catalog lists in another schema, by other bytes or with two kinds stays unknown")
    func unmatchedNamesStayUnknown() {
        var elsewhere = TabTableContext(tableName: "daily_totals")
        let tookElsewhere = elsewhere.adoptCatalogKind(from: Self.catalog, schema: "archive", tabType: .table)
        #expect(!tookElsewhere)
        #expect(elsewhere.objectType == nil)

        var decomposed = TabTableContext(tableName: "cafe\u{301}")
        let tookOtherBytes = decomposed.adoptCatalogKind(from: Self.catalog, schema: "public", tabType: .table)
        #expect(!tookOtherBytes)

        var ambiguous = TabTableContext(tableName: "events")
        let twoKinds = [
            TestFixtures.makeTableInfo(name: "events", schema: "public"),
            TestFixtures.makeTableInfo(name: "events", type: .view, schema: "audit"),
        ]
        let tookEither = ambiguous.adoptCatalogKind(from: twoKinds, schema: nil, tabType: .table)
        #expect(!tookEither)
        let tookAudit = ambiguous.adoptCatalogKind(from: twoKinds, schema: "audit", tabType: .table)
        #expect(tookAudit)
        #expect(ambiguous.objectType == .view)
    }
}
