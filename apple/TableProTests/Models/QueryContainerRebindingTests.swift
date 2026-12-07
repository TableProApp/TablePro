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
        switchable: [ContainerSwitchTarget] = [.database, .schema]
    ) -> QueryContainerRebinding.Route {
        QueryContainerRebinding.route(picking: target, selectedTab: (Self.tab, type), switchable: switchable)
    }

    // The schema pick moved the window while a moved tab kept running in its own schema.
    @Test("A pick in any dimension the engine switches moves a focused query tab")
    func queryTabMovesWithEveryPick() {
        #expect(route(.database) == .rebindTab(Self.tab))
        #expect(route(.schema) == .rebindTab(Self.tab))
        #expect(route(.schema, switchable: [.schema]) == .rebindTab(Self.tab))
    }

    @Test("Any other tab, no tab, or a dimension the engine does not switch moves the window instead")
    func otherPicksBrowse() {
        #expect(route(.database, type: .table) == .browse)
        #expect(route(.database, switchable: [.schema]) == .browse)
        #expect(route(.database, switchable: []) == .browse)
        #expect(QueryContainerRebinding.route(picking: .database, selectedTab: nil, switchable: [.database]) == .browse)
    }
}
