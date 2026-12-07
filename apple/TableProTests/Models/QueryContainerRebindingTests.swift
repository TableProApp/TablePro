//
//  QueryContainerRebindingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct QueryContainerRebindingTests {
    private func context(database: String, schema: String?) -> TabTableContext {
        var context = TabTableContext()
        context.databaseName = database
        context.schemaName = schema
        return context
    }

    @Test("Another database drops the schema that belonged to the old one")
    func databaseRebindDropsTheSchema() {
        var bound = context(database: "db1", schema: "sales")

        QueryContainerRebinding.rebind(&bound, to: "db2", target: .database)

        #expect(bound.databaseName == "db2")
        #expect(bound.schemaName == nil)
    }

    @Test("Another schema keeps the database")
    func schemaRebindKeepsTheDatabase() {
        var bound = context(database: "ORCL", schema: "HR")

        QueryContainerRebinding.rebind(&bound, to: "SCOTT", target: .schema)

        #expect(bound.databaseName == "ORCL")
        #expect(bound.schemaName == "SCOTT")
    }

    private static let tab = UUID()

    private func route(
        _ target: ContainerSwitchTarget,
        type: TabType = .query,
        anchor: ContainerSwitchTarget? = .database,
        reconnects: Bool = false
    ) -> QueryContainerRebinding.Route {
        QueryContainerRebinding.route(
            picking: target,
            selectedTab: (Self.tab, type),
            anchorTarget: anchor,
            reconnectsOnDatabaseSwitch: reconnects
        )
    }

    @Test("A pick in the dimension a query tab is anchored to moves the tab")
    func queryTabMovesWithThePick() {
        #expect(route(.database) == .rebindTab(Self.tab))
        #expect(route(.schema, anchor: .schema) == .rebindTab(Self.tab))
    }

    @Test("Any other tab, or the other dimension, moves the window instead")
    func otherPicksBrowse() {
        #expect(route(.database, type: .table) == .browse)
        #expect(route(.schema) == .browse)
        #expect(route(.database, anchor: nil) == .browse)
        #expect(QueryContainerRebinding.route(
            picking: .database,
            selectedTab: nil,
            anchorTarget: .database,
            reconnectsOnDatabaseSwitch: false
        ) == .browse)
    }

    // The editor's picker was read-only on these engines; the switch reconnects the session, so the window moves.
    @Test("A database switch that reconnects the session never moves the tab")
    func reconnectingSwitchBrowses() {
        #expect(route(.database, reconnects: true) == .browse)
        #expect(route(.schema, anchor: .schema, reconnects: true) == .rebindTab(Self.tab))
    }
}
